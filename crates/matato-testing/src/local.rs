//! Host transport for `execute --local`. Project commands run only inside the guest.
mod archive;
mod docker;

use crate::cli_args::ExecuteArgs;
use docker::Docker;
use matato_testing::{contract::Selector, runtime};
use std::{env, io, path::Path};

const ORIGIN: &str = "http://127.0.0.1:18765";
const DEPLOY: &str = ".matato-testing/local.sh";

pub(super) fn execute(id: &str, args: &ExecuteArgs) -> io::Result<u8> {
    runtime::install_shutdown_handlers().map_err(io::Error::other)?;
    // SAFETY: this CLI branch owns the process and sets the mask before starting any work.
    unsafe { libc::umask(0o077) };
    let root = env::current_dir()?;
    let docker = Docker::new(id);
    docker.inspect()?;
    if !root.join(DEPLOY).is_file() {
        return Err(io::Error::other(
            "missing .matato-testing/local.sh; plan and review local deployment first",
        ));
    }
    let inputs = archive::inputs(&root)?;
    docker.reserve()?;
    let result = docker
        .upload(inputs)
        .and_then(|()| replay(&docker, &root, args));
    docker.release_if_safe()?;
    result
}

fn replay(docker: &Docker<'_>, root: &Path, args: &ExecuteArgs) -> io::Result<u8> {
    if runtime::is_cancelled() {
        return Err(io::Error::other("cancelled"));
    }
    let result = match docker.phase("start", 120, &["bash", DEPLOY, "start"]) {
        Ok(Some(0)) => run_suite(docker, root, args),
        Ok(_) => Err(io::Error::other("local.sh start failed")),
        Err(error) => Err(error),
    };
    // Stop even after partial startup. Never release a reservation after unsafe cleanup.
    if !matches!(
        docker.phase("stop", 120, &["bash", DEPLOY, "stop"]),
        Ok(Some(0))
    ) {
        return Err(io::Error::other(
            "app cleanup failed; inspect or recreate the selected DevPod",
        ));
    }
    result
}

fn run_suite(docker: &Docker<'_>, root: &Path, args: &ExecuteArgs) -> io::Result<u8> {
    let mut command = vec!["matato-testing", "execute", "--origin", ORIGIN];
    match &args.selector {
        Selector::All => command.push("--all"),
        Selector::Id(id) => command.extend(["--id", id]),
    }
    if !args.screenshots {
        command.push("--no-screenshots");
    }
    if args.verbose {
        command.push("--verbose");
    }
    let status = docker.phase("run", 600, &command)?;
    if let Some(code) = status
        && !(0..=3).contains(&code)
    {
        return Err(io::Error::other(format!(
            "guest runner failed: exit {code}"
        )));
    }
    // The guest can commit its report just before receiving a signal.
    let verdict = archive::import(root, docker.reports()?)?;
    Ok(status.map_or(verdict, |code| code as u8))
}
