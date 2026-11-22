mod http;
mod runtime;
mod scenario;

use std::{env, io, process::ExitCode};

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("pilot: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> io::Result<ExitCode> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice() {
        [cmd] if cmd == "serve" => runtime::serve(None)?,
        [cmd, dir] if cmd == "serve-managed" => runtime::serve(Some(dir.as_ref()))?,
        [cmd] if cmd == "start" => runtime::start()?,
        [cmd] if cmd == "stop" => runtime::stop()?,
        [cmd] if cmd == "ready" => runtime::ready()?,
        [cmd, id] if cmd == "replay" => return scenario::replay(id),
        _ => {
            return Err(io::Error::other(
                "expected serve, start, stop, ready or replay <scenario-id>",
            ));
        }
    }
    Ok(ExitCode::SUCCESS)
}
