use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};

const IO_LIMIT: Duration = Duration::from_millis(350);
const MESSAGE_LIMIT: u64 = 2048;
pub type Response = (u16, String);

pub struct Shop {
    next_id: u64,
    carts: HashMap<u64, bool>,
    corrupt_acceptance: bool,
}

impl Shop {
    pub fn new(corrupt_acceptance: bool) -> Self {
        Self {
            next_id: 0,
            carts: HashMap::new(),
            corrupt_acceptance,
        }
    }

    fn route(&mut self, method: &str, path: &str) -> Response {
        if (method, path) == ("GET", "/ready") {
            return (200, "pilot-ready".into());
        }
        if (method, path) == ("POST", "/carts") {
            self.next_id += 1;
            self.carts.insert(self.next_id, false);
            return (201, self.next_id.to_string());
        }
        let route: Vec<_> = path.split('/').collect();
        match route.as_slice() {
            ["", "carts", id, tail @ ..] => id
                .parse()
                .ok()
                .map_or((404, "cart-not-found".into()), |id| {
                    self.cart(id, method, tail)
                }),
            _ => (404, "route-not-found".into()),
        }
    }

    fn cart(&mut self, id: u64, method: &str, tail: &[&str]) -> Response {
        let Some(ordered) = self.carts.get_mut(&id) else {
            return (404, "cart-not-found".into());
        };
        match (method, tail) {
            ("GET", []) if *ordered => (200, "order-accepted".into()),
            ("GET", []) => (200, "cart-open".into()),
            ("DELETE", []) => {
                self.carts.remove(&id);
                (204, String::new())
            }
            ("POST", ["checkout", _]) if *ordered => (409, "already-ordered".into()),
            ("POST", ["checkout", "decline"]) => (422, "payment-declined".into()),
            ("POST", ["checkout", "approve"]) => {
                *ordered = true;
                let body = if self.corrupt_acceptance {
                    "injected-acceptance-fault"
                } else {
                    "order-accepted"
                };
                (201, body.into())
            }
            _ => (404, "route-not-found".into()),
        }
    }

    pub fn respond(&mut self, mut stream: TcpStream) -> io::Result<()> {
        stream.set_write_timeout(Some(IO_LIMIT))?;
        let mut bytes = Vec::new();
        let deadline = Instant::now() + IO_LIMIT;
        // shortcut: fixture accepts only bodyless requests, use an HTTP server library if adding bodies.
        while !bytes.ends_with(b"\r\n\r\n") && (bytes.len() as u64) < MESSAGE_LIMIT {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(io::Error::other("request deadline expired"));
            }
            stream.set_read_timeout(Some(remaining))?;
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            bytes.push(byte[0]);
        }
        let mut headers = [httparse::EMPTY_HEADER; 16];
        let mut request = httparse::Request::new(&mut headers);
        let (status, body) = match request.parse(&bytes) {
            Ok(httparse::Status::Complete(_)) => self.route(
                request.method.unwrap_or_default(),
                request.path.unwrap_or_default(),
            ),
            _ => (400, "invalid-request".into()),
        };
        let reason = match status {
            200 => "OK",
            201 => "Created",
            204 => "No Content",
            404 => "Not Found",
            409 => "Conflict",
            422 => "Unprocessable Content",
            _ => "Bad Request",
        };
        write!(
            stream,
            "HTTP/1.0 {status} {reason}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }
}

pub fn request(address: SocketAddr, method: &str, path: &str) -> io::Result<Response> {
    if address.ip() != std::net::Ipv4Addr::LOCALHOST {
        return Err(io::Error::other("target must be 127.0.0.1"));
    }
    let mut stream = TcpStream::connect_timeout(&address, IO_LIMIT)?;
    stream.set_write_timeout(Some(IO_LIMIT))?;
    write!(stream, "{method} {path} HTTP/1.0\r\n\r\n")?;
    read_response(&mut stream, Instant::now() + IO_LIMIT)
}

fn read_response(stream: &mut TcpStream, deadline: Instant) -> io::Result<Response> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 512];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "response deadline expired",
            ));
        }
        stream.set_read_timeout(Some(remaining))?;
        let count = stream.read(&mut chunk)?;
        if count == 0 {
            return decode_response(&bytes);
        }
        bytes.extend_from_slice(&chunk[..count]);
        if bytes.len() as u64 > MESSAGE_LIMIT {
            return Err(io::Error::other("HTTP response exceeds fixture limit"));
        }
    }
}

fn decode_response(bytes: &[u8]) -> io::Result<Response> {
    let mut headers = [httparse::EMPTY_HEADER; 16];
    let mut response = httparse::Response::new(&mut headers);
    let Ok(httparse::Status::Complete(offset)) = response.parse(bytes) else {
        return Err(io::Error::other("invalid HTTP response"));
    };
    // shortcut: the fixture supports only fixed-length responses; use an HTTP client if adding streaming.
    let mut length = None;
    for header in response.headers {
        if header.name.eq_ignore_ascii_case("Transfer-Encoding") {
            return Err(io::Error::other("unsupported HTTP transfer encoding"));
        }
        if header.name.eq_ignore_ascii_case("Content-Length") {
            let value = std::str::from_utf8(header.value)
                .map_err(io::Error::other)?
                .trim_matches([' ', '\t']);
            if length.is_some() || value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(io::Error::other("invalid HTTP Content-Length"));
            }
            length = Some(value.parse::<usize>().map_err(io::Error::other)?);
        }
    }
    let body = &bytes[offset..];
    if length != Some(body.len()) {
        return Err(io::Error::other(
            "HTTP body length does not match Content-Length",
        ));
    }
    let body = std::str::from_utf8(body).map_err(io::Error::other)?;
    Ok((response.code.unwrap_or_default(), body.into()))
}

#[cfg(test)]
mod tests {
    use super::{MESSAGE_LIMIT, decode_response, read_response};
    use std::{
        io::{ErrorKind, Write},
        net::{TcpListener, TcpStream},
        time::{Duration, Instant},
    };

    #[test]
    fn checkout_result_requires_a_complete_body() {
        let complete = b"HTTP/1.0 201 Created\r\nContent-Length:\t14 \t\r\n\r\norder-accepted";
        assert_eq!(
            decode_response(complete).unwrap(),
            (201, "order-accepted".into())
        );
        let incomplete = b"HTTP/1.0 201 Created\r\nContent-Length: 15\r\n\r\norder-accepted";
        assert!(decode_response(incomplete).is_err());
        let empty = b"HTTP/1.0 204 No Content\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(decode_response(empty).unwrap(), (204, String::new()));
    }

    #[test]
    fn response_read_honors_one_deadline_and_the_message_limit() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut fixture, _) = listener.accept().unwrap();
        let body = "x".repeat(MESSAGE_LIMIT as usize);
        write!(
            fixture,
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        drop(fixture);

        let expired = read_response(&mut client, Instant::now()).unwrap_err();
        assert_eq!(expired.kind(), ErrorKind::TimedOut);
        let too_long =
            read_response(&mut client, Instant::now() + Duration::from_secs(2)).unwrap_err();
        assert!(too_long.to_string().contains("exceeds fixture limit"));
    }
}
