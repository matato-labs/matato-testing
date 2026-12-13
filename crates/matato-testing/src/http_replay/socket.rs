use super::{Captures, Issue};
use crate::{
    contract::http::socket::{Action, Expectation, Message, SocketStep},
    evidence::{Diagnostic, SafeValue, StepPayload, WebSocketAction},
    runtime,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};
use tungstenite::{
    Error, Message as Frame, WebSocket,
    client::IntoClientRequest,
    client_tls_with_config,
    http::{HeaderName, HeaderValue},
    protocol::WebSocketConfig,
    stream::MaybeTlsStream,
};
use url::Url;

const MESSAGE_LIMIT: usize = 1024 * 1024;
type Connection = WebSocket<MaybeTlsStream<DeadlineIo>>;

#[derive(Default)]
pub(super) struct Sessions<'a>(BTreeMap<&'a str, Connection>);

impl<'a> Sessions<'a> {
    pub(super) fn run(
        &mut self,
        step: &'a SocketStep,
        origin: &Url,
        captures: &mut Captures,
    ) -> (Result<(), Issue>, StepPayload) {
        let action = match step.websocket {
            Action::Connect { .. } => WebSocketAction::Connect,
            Action::Send { .. } => WebSocketAction::Send,
            Action::Receive(_) => WebSocketAction::Receive,
            Action::Close => WebSocketAction::Close,
        };
        let checks = match &step.websocket {
            Action::Receive(c) => Some(crate::evidence::Checks {
                text: c.text.is_some(),
                bytes: c.bytes.is_some(),
                json: c.json.len(),
                captured_values: c.json_captures.len(),
                capture: c.capture.is_some(),
                ..Default::default()
            }),
            _ => None,
        };
        let result = self.perform(step, origin, captures);
        let message = result
            .as_ref()
            .ok()
            .copied()
            .flatten()
            .map(|size| SafeValue::bytes(Some(size), false));
        (
            result.map(|_| ()),
            StepPayload::WebSocket {
                action,
                message,
                checks,
            },
        )
    }

    fn perform(
        &mut self,
        step: &'a SocketStep,
        origin: &Url,
        captures: &mut Captures,
    ) -> Result<Option<usize>, Issue> {
        let name = step.connection.as_str();
        let deadline = Instant::now() + Duration::from_millis(step.timeout_ms);
        match &step.websocket {
            Action::Connect { path, headers } => {
                self.0
                    .insert(name, connect(origin, path, headers, deadline)?);
                Ok(None)
            }
            Action::Send { message } => send(self.connection(name, deadline)?, message).map(Some),
            Action::Receive(checks) => {
                receive(self.connection(name, deadline)?, checks, captures, deadline).map(Some)
            }
            Action::Close => {
                self.connection(name, deadline)?
                    .close(None)
                    .map_err(|_| transport())?;
                self.0.remove(name);
                Ok(None)
            }
        }
    }

    fn connection(&mut self, name: &str, deadline: Instant) -> Result<&mut Connection, Issue> {
        let socket = self.0.get_mut(name).ok_or_else(transport)?;
        match socket.get_mut() {
            MaybeTlsStream::Plain(stream) => stream.deadline = deadline,
            MaybeTlsStream::Rustls(stream) => stream.get_mut().deadline = deadline,
            _ => return Err(transport()),
        }
        Ok(socket)
    }
}

fn connect(
    origin: &Url,
    path: &str,
    headers: &[(String, String)],
    deadline: Instant,
) -> Result<Connection, Issue> {
    let mut target = origin.clone();
    target.set_path(path);
    let scheme = match origin.scheme() {
        "http" => "ws",
        "https" => "wss",
        _ => return Err(transport()),
    };
    target.set_scheme(scheme).map_err(|_| transport())?;
    let mut request = target
        .as_str()
        .into_client_request()
        .map_err(|_| transport())?;
    for (name, value) in headers {
        let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| transport())?;
        let value = HeaderValue::from_str(value).map_err(|_| transport())?;
        request.headers_mut().append(name, value);
    }
    let stream = open_stream(&target, deadline).map_err(|_| transport())?;
    let config = WebSocketConfig::default()
        .max_message_size(Some(MESSAGE_LIMIT))
        .max_frame_size(Some(MESSAGE_LIMIT));
    client_tls_with_config(request, stream, Some(config), None)
        .map(|(socket, _)| socket)
        .map_err(|_| transport())
}

fn open_stream(target: &Url, deadline: Instant) -> io::Result<DeadlineIo> {
    let host = target.host_str().ok_or(io::ErrorKind::InvalidInput)?;
    let port = target
        .port_or_known_default()
        .ok_or(io::ErrorKind::InvalidInput)?;
    let addresses = (host.trim_matches(['[', ']']), port).to_socket_addrs()?;
    let mut error = io::ErrorKind::AddrNotAvailable.into();
    for address in addresses {
        match TcpStream::connect_timeout(&address, remaining(deadline)?) {
            Ok(tcp) => return Ok(DeadlineIo { tcp, deadline }),
            Err(next) => error = next,
        }
    }
    Err(error)
}

fn send(socket: &mut Connection, message: &Message) -> Result<usize, Issue> {
    let frame = match message {
        Message::Text(text) => Frame::text(text.clone()),
        Message::Json(value) => Frame::text(value.to_string()),
        Message::Bytes(bytes) => Frame::binary(bytes.clone()),
    };
    let size = frame.len();
    socket.send(frame).map_err(|_| transport())?;
    Ok(size)
}

fn receive(
    socket: &mut Connection,
    checks: &Expectation,
    captures: &mut Captures,
    deadline: Instant,
) -> Result<usize, Issue> {
    loop {
        remaining(deadline).map_err(receive_timeout)?;
        let frame = socket.read().map_err(receive_error)?;
        if frame.is_close() {
            return Err(transport());
        }
        if (frame.is_text() || frame.is_binary()) && matches_message(&frame, checks, captures) {
            return Ok(frame.len());
        }
    }
}

fn matches_message(frame: &Frame, checks: &Expectation, captures: &mut Captures) -> bool {
    if let Some(expected) = &checks.text {
        return frame.is_text() && frame.to_text().ok() == Some(expected.as_str());
    }
    if let Some(expected) = &checks.bytes {
        return matches!(frame, Frame::Binary(data) if data.as_ref() == expected.as_slice());
    }
    if checks.json.is_empty() && checks.json_captures.is_empty() && checks.capture.is_none() {
        return true;
    }
    let Ok(body) = serde_json::from_slice::<Value>(frame.clone().into_data().as_ref()) else {
        return false;
    };
    if !checks
        .json
        .iter()
        .all(|(path, expected)| body.pointer(path) == Some(expected))
        || !checks.json_captures.iter().all(|(path, name)| {
            captures
                .get(name)
                .is_some_and(|expected| body.pointer(path) == Some(expected))
        })
    {
        return false;
    }
    if let Some(capture) = &checks.capture {
        let Some(value) = body.pointer(&capture.pointer) else {
            return false;
        };
        captures.insert(capture.name.clone(), value.clone());
    }
    true
}

fn receive_error(error: Error) -> Issue {
    match error {
        Error::Io(error) => receive_timeout(error),
        _ => transport(),
    }
}

fn receive_timeout(error: io::Error) -> Issue {
    if timed_out(&error) && !runtime::is_cancelled() {
        return Issue::mismatch(SafeValue::Redacted, SafeValue::Redacted);
    }
    transport()
}

fn transport() -> Issue {
    if runtime::is_cancelled() {
        Issue::blocked(Diagnostic::Cancelled)
    } else {
        Issue::transport()
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    if runtime::is_cancelled() {
        return Err(io::Error::other("run cancelled"));
    }
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(io::ErrorKind::TimedOut.into())
    } else {
        Ok(left)
    }
}

fn timed_out(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

struct DeadlineIo {
    tcp: TcpStream,
    deadline: Instant,
}

impl DeadlineIo {
    fn transfer(
        &mut self,
        mut operation: impl FnMut(&mut TcpStream, Duration) -> io::Result<usize>,
    ) -> io::Result<usize> {
        loop {
            let timeout = remaining(self.deadline)?.min(Duration::from_millis(100));
            match operation(&mut self.tcp, timeout) {
                Err(error) if timed_out(&error) => (),
                result => return result,
            }
        }
    }
}

impl Read for DeadlineIo {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.transfer(|tcp, timeout| {
            tcp.set_read_timeout(Some(timeout))?;
            tcp.read(buffer)
        })
    }
}

impl Write for DeadlineIo {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.transfer(|tcp, timeout| {
            tcp.set_write_timeout(Some(timeout))?;
            tcp.write(buffer)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}
