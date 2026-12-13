//! Disposable loopback CRUD service and its managed fixture commands.
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const OWNER: &str = "X-Matato-Run-Id";
const PAUSE: Duration = Duration::from_millis(20);

struct Fixture {
    addr: SocketAddr,
    run: String,
    state: PathBuf,
}

impl Fixture {
    fn audit(&self, event: &str) -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("audit")?;
        writeln!(file, "{event} {}", self.run)
    }

    fn proof(&self, dirty: bool) -> String {
        let state = if dirty { "dirty" } else { "empty" };
        format!(
            r#"{{"run_id":"{}","synthetic":true,"state":"{state}"}}"#,
            self.run
        )
    }

    fn request(&self, method: &str, path: &str) -> io::Result<Message> {
        let mut socket = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100))?;
        socket.set_read_timeout(Some(Duration::from_secs(1)))?;
        write!(
            socket,
            "{method} {path} HTTP/1.0\r\n{OWNER}: {}\r\nContent-Length: 0\r\n\r\n",
            self.run
        )?;
        Message::read(&socket)
    }

    fn ready(&self) -> io::Result<()> {
        for _ in 0..50 {
            if self.request("GET", "/ready").is_ok_and(|r| {
                r.line.contains(" 200 ")
                    && (r.body == self.proof(false) || r.body == self.proof(true))
            }) {
                return Ok(());
            }
            thread::sleep(PAUSE);
        }
        Err(io::Error::other("fixture not ready"))
    }

    fn stop(&self) -> io::Result<()> {
        if !self.request("POST", "/stop")?.line.contains(" 204 ") {
            return Err(io::Error::other("fixture did not accept stop"));
        }
        for _ in 0..50 {
            if self.state.join("stopped").exists() {
                self.audit("STOP")?;
                return fs::remove_dir_all(&self.state);
            }
            thread::sleep(PAUSE);
        }
        Err(io::Error::other("fixture did not stop"))
    }
}

struct Message {
    line: String,
    owner: Option<String>,
    body: String,
}

impl Message {
    fn read(socket: &TcpStream) -> io::Result<Self> {
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let mut owner = None;
        let mut length = 0;
        let mut header = String::new();
        loop {
            header.clear();
            if reader.read_line(&mut header)? == 0 {
                return Err(io::Error::other("incomplete headers"));
            }
            if header == "\r\n" {
                break;
            }
            let (name, value) = header
                .split_once(':')
                .ok_or_else(|| io::Error::other("invalid header"))?;
            if name.eq_ignore_ascii_case(OWNER) {
                owner = Some(value.trim().to_owned());
            } else if name.eq_ignore_ascii_case("Content-Length") {
                length = value.trim().parse().map_err(io::Error::other)?;
            }
        }
        let mut bytes = vec![0; length];
        reader.read_exact(&mut bytes)?;
        Ok(Self {
            line,
            owner,
            body: String::from_utf8(bytes).map_err(io::Error::other)?,
        })
    }
}

struct Server<'a> {
    fixture: &'a Fixture,
    managed: bool,
    row: String,
    stopping: bool,
}

type Reply = (&'static str, &'static str, String);

fn empty(status: &'static str) -> Reply {
    (status, "application/json", String::new())
}

impl Server<'_> {
    fn ready(&self, owner: Option<&str>) -> io::Result<Reply> {
        let hold = Path::new("hold-proof");
        if hold.exists() && owner != Some(&self.fixture.run) {
            fs::write("proof-started", "")?;
            let deadline = Instant::now() + Duration::from_secs(2);
            while hold.exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            return Ok(empty("503 Service Unavailable"));
        }
        Ok((
            "200 OK",
            "application/json",
            self.fixture.proof(self.row != "null"),
        ))
    }

    fn get(&self, path: &str) -> io::Result<Reply> {
        Ok(match path {
            "/matato-pi/" | "/matato-pi/docs/?view=all" => {
                ("200 OK", "text/html", "<p>Docs</p>".into())
            }
            "/" => {
                let mut page = include_str!("crud.html").to_owned();
                if let Ok(other) = env::var("OTHER_TEST_ORIGIN") {
                    page.push_str(&format!(r#"<a href="{other}">Other site</a>"#));
                }
                ("200 OK", "text/html", page)
            }
            "/app.js" => (
                "200 OK",
                "application/javascript",
                include_str!("crud.js").into(),
            ),
            "/widget" => ("200 OK", "application/json", self.row.clone()),
            "/entries/row-1?view=saved" => {
                self.fixture.audit("SAVED_VIEW")?;
                ("200 OK", "text/plain", "Saved view loaded".into())
            }
            _ => (
                "404 Not Found",
                "text/html",
                "<!doctype html><title>Page not found</title>".into(),
            ),
        })
    }

    fn mutate(&mut self, method: &str, body: String) -> io::Result<Reply> {
        if (method == "POST") != (self.row == "null") {
            return Ok(empty("409 Conflict"));
        }
        self.row = if method == "DELETE" {
            "null".into()
        } else {
            body
        };
        fs::write(self.fixture.state.join("row.json"), &self.row)?;
        self.fixture.audit(method)?;
        Ok(empty("204 No Content"))
    }

    fn handle(&mut self, message: Message) -> io::Result<Reply> {
        let mut parts = message.line.split_whitespace();
        let method = parts.next().unwrap_or_default();
        let path = parts.next().unwrap_or_default();
        let owner = message.owner.as_deref();
        // Record even unowned requests. These routes must never reach the fixture.
        Ok(match (method, path) {
            ("GET", "/notifications") => {
                self.fixture.audit("SOCKET")?;
                empty("403 Forbidden")
            }
            ("GET", "/entries/row-1?view=other") => {
                self.fixture.audit("OTHER_VIEW")?;
                ("200 OK", "text/plain", "Other view".into())
            }
            ("POST" | "PATCH" | "DELETE", "/forbidden") => {
                self.fixture.audit("FORBIDDEN")?;
                empty("403 Forbidden")
            }
            ("GET", "/ready") => return self.ready(owner),
            _ if owner != self.managed.then_some(self.fixture.run.as_str()) => {
                empty("403 Forbidden")
            }
            ("GET", _) => return self.get(path),
            ("POST", "/stop") => {
                self.stopping = true;
                empty("204 No Content")
            }
            ("POST" | "PATCH" | "DELETE", "/widget") => {
                return self.mutate(method, message.body);
            }
            _ => empty("404 Not Found"),
        })
    }

    fn serve(&mut self) -> io::Result<()> {
        let listener = TcpListener::bind(self.fixture.addr)?;
        self.fixture.audit("START")?;
        while !self.stopping {
            let (mut socket, _) = listener.accept()?;
            socket.set_read_timeout(Some(Duration::from_secs(1)))?;
            let Ok(request) = Message::read(&socket) else {
                continue;
            };
            let (status, mime, body) = self.handle(request)?;
            // A cancelled proof or navigation can disconnect before the reply.
            let _ = write!(
                socket,
                "HTTP/1.0 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
        fs::write(self.fixture.state.join("stopped"), "")
    }
}

fn main() -> io::Result<()> {
    let run = env::var("MATATO_RUN_ID").unwrap();
    let target = env::var("MATATO_TARGET").unwrap();
    let addr: SocketAddr = target
        .strip_prefix("http://")
        .unwrap()
        .trim_end_matches('/')
        .parse()
        .unwrap();
    assert!(addr.ip().is_loopback());
    let fixture = Fixture {
        addr,
        state: PathBuf::from(format!("owned-{run}")),
        run,
    };
    let action = env::args().nth(1).unwrap();
    match action.as_str() {
        "start" => {
            fs::create_dir(&fixture.state)?;
            // The runner reaps the start command's process group. Stop owns this child.
            Command::new(env::current_exe()?)
                .arg("serve")
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            Ok(())
        }
        "ready" => fixture.ready(),
        "stop" => fixture.stop(),
        "unsafe-stop" => {
            fixture.stop()?;
            Err(io::Error::other("simulated unsafe teardown"))
        }
        "serve" | "serve-existing" => {
            let managed = action == "serve";
            if !managed {
                fs::create_dir(&fixture.state)?;
            }
            Server {
                fixture: &fixture,
                managed,
                row: "null".into(),
                stopping: false,
            }
            .serve()
        }
        _ => Err(io::Error::other("unknown fixture command")),
    }
}
