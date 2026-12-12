//! A loopback-only test page. Compile with the Rust toolchain in the guest.
use std::{
    fs,
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
};

fn main() -> io::Result<()> {
    let page = fs::read("index.html")?;
    for stream in TcpListener::bind("127.0.0.1:18765")?.incoming() {
        let mut stream = stream?;
        let mut request = BufReader::new(&stream);
        let mut line = String::new();
        while request.read_line(&mut line)? > 0 && line != "\r\n" {
            line.clear();
        }
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            page.len()
        )?;
        stream.write_all(&page)?;
    }
    Ok(())
}
