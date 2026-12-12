//! Host transport for local replay. Project commands run only inside `docker exec`.

use matato_testing::runtime::is_cancelled;
use serde::Deserialize;
use std::{
    cell::Cell,
    fs::File,
    io::{self, ErrorKind, Read, Seek, Write},
    os::{
        fd::OwnedFd,
        unix::{
            net::UnixStream,
            process::{CommandExt, ExitStatusExt},
        },
    },
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

const WORK: &str = "/tmp/matato-testing-active";
const REPORT_LIMIT: usize = 24 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(25);

pub(super) struct Docker {
    id: String,
    uncertain: Cell<bool>,
}

impl Docker {
    pub(super) fn inspect(requested: &str) -> io::Result<Self> {
        let mut cmd = docker();
        cmd.args(["container", "inspect", requested]);
        let mut meta = Vec::new();
        capture(cmd, &mut meta, 4 * 1024 * 1024, 15, true)?;
        let id = validate_metadata(&meta, requested)?;
        // Use the full inspected ID so Docker never resolves the user input again.
        Ok(Self {
            id,
            uncertain: Cell::new(false),
        })
    }

    fn guest(&self, argv: &[&str]) -> Command {
        let mut command = docker();
        command
            .args(["exec", "-i", "-w", WORK, &self.id])
            .args(argv);
        command
    }

    pub(super) fn reserve(&self) -> io::Result<()> {
        check_cancel(true)?;
        let mut cmd = docker();
        cmd.args(["exec", &self.id, "mkdir", "-m", "700", WORK]);
        // Once started, obtain the mkdir result even if cancellation arrives. Only a
        // confirmed owner may remove this directory.
        checked(
            finish(cmd, 30)?,
            "cannot reserve guest directory; check for an active or interrupted run",
        )
    }

    pub(super) fn release_if_safe(&self) -> io::Result<()> {
        if self.uncertain.get() {
            // The caller already has an error. Leave the reservation for the operator.
            return Ok(());
        }
        checked(
            finish(self.guest(&["rm", "-rf", WORK]), 30)?,
            "release guest directory",
        )
    }

    pub(super) fn upload(&self, mut bundle: File) -> io::Result<()> {
        bundle.rewind()?;
        let mut cmd = self.guest(&["tar", "--no-same-owner", "-xf", "-"]);
        cmd.stdin(bundle);
        check_cancel(true)?;
        let mut client = Client(cmd.spawn()?);
        let status = client.wait(deadline(120), true).map_err(|error| {
            // Killing docker exec does not confirm that guest tar stopped writing.
            if !matches!(client.0.try_wait(), Ok(Some(_))) {
                self.uncertain.set(true);
                return io::Error::other(format!(
                    "upload interrupted; recreate the DevPod: {error}"
                ));
            }
            error
        })?;
        checked(status, "upload local inputs")
    }

    pub(super) fn reports(&self) -> io::Result<File> {
        let mut bundle = tempfile::tempfile()?;
        let script = format!(
            "tar -C .matato-testing/results -cf - . | head -c {}",
            REPORT_LIMIT + 1
        );
        let cmd = self.guest(&["bash", "-o", "pipefail", "-c", &script]);
        // A cancelled run may have already committed its verdict. Apply the limit
        // on the host as well: neither the guest tar nor its head is trusted.
        capture(cmd, &mut bundle, REPORT_LIMIT, 30, !is_cancelled())?;
        bundle.rewind()?;
        Ok(bundle)
    }

    pub(super) fn phase(&self, name: &str, seconds: u64, argv: &[&str]) -> io::Result<Option<i32>> {
        let stopping = name == "stop";
        check_cancel(!stopping)?;
        let pidfile = format!(".matato-testing/.pid-{name}");
        let launch = r#"echo $$ > "$1" && shift && exec timeout -k 5 "$@""#;
        let mut cmd = docker();
        cmd.args([
            "exec", "-w", WORK, &self.id, "bash", "-c", launch, "--", &pidfile,
        ])
        .arg(seconds.to_string())
        .args(argv);
        let result = self.wait_phase(cmd, name, &pidfile, seconds);
        if stopping && !matches!(result, Ok(Some(0))) {
            self.uncertain.set(true);
        }
        result
    }

    fn wait_phase(
        &self,
        mut cmd: Command,
        name: &str,
        pidfile: &str,
        seconds: u64,
    ) -> io::Result<Option<i32>> {
        let mut client = Client(cmd.spawn()?);
        let result = client.wait(deadline(seconds.saturating_add(15)), name != "stop");
        let error = match result {
            Ok(status) => return Ok(Some(exit_code(status))),
            Err(error) => error,
        };
        let status = self.cancel_phase(&mut client, pidfile).map_err(|cause| {
            self.uncertain.set(true);
            io::Error::other(format!(
                "could not confirm guest cancellation; recreate the DevPod: {cause}"
            ))
        })?;
        if name == "run" && error.kind() == ErrorKind::Interrupted {
            // Preserve a completed runner error (3), not just pass/fail/blocked.
            return Ok(status.code().filter(|&code| code < 128));
        }
        Err(error)
    }

    fn cancel_phase(&self, client: &mut Client, pidfile: &str) -> io::Result<ExitStatus> {
        if let Some(status) = client.0.try_wait()? {
            return Ok(status);
        }
        // Docker does not forward signals. Address the group created by GNU timeout,
        // not an arbitrary container process. ESRCH can mean the guest just exited.
        let cancel = r#"read -r pid < "$1" && [[ $pid =~ ^[1-9][0-9]*$ && $pid != 1 ]] && kill -TERM -- "-$pid""#;
        finish(self.guest(&["bash", "-c", cancel, "--", pidfile]), 5)?;
        client.wait(deadline(10), false)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Metadata {
    id: String,
    state: State,
    host_config: HostConfig,
    mounts: Vec<Mount>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    running: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HostConfig {
    network_mode: String,
    privileged: bool,
}
#[derive(Deserialize)]
struct Mount {
    #[serde(rename = "Type")]
    kind: String,
}

fn validate_metadata(bytes: &[u8], requested: &str) -> io::Result<String> {
    let [meta]: [Metadata; 1] = serde_json::from_slice(bytes)?;
    if meta.id.len() != 64
        || !meta.id.bytes().all(|b| b.is_ascii_hexdigit())
        || !meta.id.starts_with(&requested.to_ascii_lowercase())
    {
        return Err(io::Error::other(
            "Docker inspection did not return a matching full container ID",
        ));
    }
    if !meta.state.running || meta.host_config.network_mode != "none" {
        return Err(io::Error::other(
            "--local needs a running, network-isolated container (--network=none)",
        ));
    }
    if meta.host_config.privileged || meta.mounts.iter().any(|m| m.kind == "bind") {
        return Err(io::Error::other(
            "--local refuses privileged containers and host bind mounts; use the vm/ template",
        ));
    }
    Ok(meta.id)
}

fn docker() -> Command {
    let mut cmd = Command::new("docker");
    // Do not let terminal signals kill the host client before guest cancellation.
    cmd.process_group(0).stdin(Stdio::null());
    cmd
}

fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| -status.signal().unwrap_or(1))
}

fn checked(status: ExitStatus, operation: &str) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("{operation}: {status}")))
    }
}

fn deadline(seconds: u64) -> Instant {
    Instant::now() + Duration::from_secs(seconds)
}

fn check_cancel(interruptible: bool) -> io::Result<()> {
    if interruptible && is_cancelled() {
        Err(io::Error::new(
            ErrorKind::Interrupted,
            "local replay cancelled",
        ))
    } else {
        Ok(())
    }
}

fn check_time(end: Instant) -> io::Result<()> {
    if Instant::now() >= end {
        Err(io::Error::new(
            ErrorKind::TimedOut,
            "docker command timed out",
        ))
    } else {
        Ok(())
    }
}

struct Client(Child);

impl Client {
    fn wait(&mut self, end: Instant, interruptible: bool) -> io::Result<ExitStatus> {
        loop {
            check_cancel(interruptible)?;
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            check_time(end)?;
            thread::sleep(POLL);
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn finish(mut cmd: Command, seconds: u64) -> io::Result<ExitStatus> {
    Client(cmd.spawn()?).wait(deadline(seconds), false)
}

fn capture(
    mut cmd: Command,
    output: &mut impl Write,
    limit: usize,
    seconds: u64,
    interruptible: bool,
) -> io::Result<()> {
    check_cancel(interruptible)?;
    let (mut reader, writer) = UnixStream::pair()?;
    reader.set_read_timeout(Some(POLL))?;
    cmd.stdout(Stdio::from(OwnedFd::from(writer)));
    let mut client = Client(cmd.spawn()?);
    drop(cmd); // Close the parent's writer so EOF means Docker closed stdout.
    let end = deadline(seconds);
    let mut remaining = limit;
    let mut buf = [0; 32 * 1024];
    loop {
        check_cancel(interruptible)?;
        check_time(end)?;
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                remaining = remaining.checked_sub(n).ok_or_else(|| {
                    io::Error::new(
                        ErrorKind::InvalidData,
                        format!("docker output exceeds {limit} bytes"),
                    )
                })?;
                output.write_all(&buf[..n])?;
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::Interrupted | ErrorKind::WouldBlock | ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    checked(client.wait(end, interruptible)?, "read docker output")
}
