use std::{
    env, fs, io,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::http::{Shop, request};

const POLL: Duration = Duration::from_millis(20);

fn variable(name: &str) -> io::Result<String> {
    env::var(name).map_err(|error| io::Error::other(format!("{name}: {error}")))
}

fn run_dir() -> io::Result<PathBuf> {
    let root = PathBuf::from(variable("PILOT_STATE_DIR")?);
    let token = variable("MATATO_RUN_ID")?;
    if !root.is_absolute() || token.is_empty() {
        return Err(io::Error::other(
            "need an absolute state directory and a run ID",
        ));
    }
    let name: String = token.bytes().map(|byte| format!("{byte:02x}")).collect();
    Ok(root.join(name))
}

pub fn address() -> io::Result<SocketAddr> {
    let target = match variable("MATATO_TARGET")?.as_str() {
        "pilot-managed" => fs::read_to_string(run_dir()?.join("address"))?,
        "pilot-external" => variable("PILOT_EXTERNAL_ADDR")?,
        target => target.into(),
    };
    target.parse().map_err(io::Error::other)
}

pub fn start() -> io::Result<()> {
    let dir = run_dir()?;
    let executable = env::current_exe()?;
    fs::create_dir(&dir)?;
    // The service deliberately survives start; stop owns it through this run directory.
    let child = Command::new(executable)
        .arg("serve-managed")
        .arg(&dir)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Err(error) = child {
        fs::remove_dir(&dir)?;
        return Err(error);
    }
    Ok(())
}

pub fn serve(dir: Option<&Path>) -> io::Result<()> {
    let result = serve_http(dir);
    if let Some(dir) = dir {
        // The listener has been dropped before stop sees this marker.
        fs::write(dir.join("done"), [])?;
    }
    result
}

fn serve_http(dir: Option<&Path>) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    if let Some(dir) = dir {
        listener.set_nonblocking(true)?;
        fs::write(dir.join("address.tmp"), address.to_string())?;
        fs::rename(dir.join("address.tmp"), dir.join("address"))?;
    } else {
        println!("{address}");
    }

    let mut shop = Shop::default();
    loop {
        if dir.is_some_and(|dir| dir.join("stop").exists()) {
            return Ok(());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Err(error) = shop.respond(stream) {
                    eprintln!("HTTP: {error}");
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(POLL),
            Err(error) => return Err(error),
        }
    }
}

pub fn ready() -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let result = address().and_then(|address| request(address, "GET", "/ready"));
        let error = match result {
            Ok((200, ref body)) if body == "pilot-ready" => return Ok(()),
            Ok(response) => {
                io::Error::other(format!("unexpected readiness response: {response:?}"))
            }
            Err(error) => error,
        };
        if Instant::now() >= deadline {
            return Err(error);
        }
        thread::sleep(POLL);
    }
}

pub fn stop() -> io::Result<()> {
    let dir = run_dir()?;
    match fs::write(dir.join("stop"), []) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    while !dir.join("done").try_exists()? {
        if Instant::now() >= deadline {
            return Err(io::Error::other(format!(
                "service did not stop: {}",
                dir.display()
            )));
        }
        thread::sleep(POLL);
    }
    fs::remove_dir_all(dir)
}
