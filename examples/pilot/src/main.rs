mod http;

use std::{
    env, io,
    net::{Ipv4Addr, TcpListener},
    process::ExitCode,
};

fn main() -> ExitCode {
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("pilot: {error}");
            ExitCode::FAILURE
        }
    }
}

fn serve() -> io::Result<()> {
    let port = env::args()
        .nth(1)
        .map_or(Ok(18765), |port| port.parse())
        .map_err(io::Error::other)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!("{}", listener.local_addr()?);
    let corrupt = env::var("PILOT_ASSERTION_FAILURE").as_deref() == Ok("1");
    let mut shop = http::Shop::new(corrupt);
    for stream in listener.incoming() {
        if let Err(error) = shop.respond(stream?) {
            eprintln!("HTTP: {error}");
        }
    }
    Ok(())
}
