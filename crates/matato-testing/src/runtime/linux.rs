use super::{CANCELLED, CommandOutput, CommandSpec, MAX_STDOUT_BYTES, ProcessPolicy, is_cancelled};
use crate::contract::MAX_TIMEOUT_MS;
use crate::evidence::{CommandEvidence, SafeValue, StdinMode};
use std::{
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::Ordering::Relaxed,
    thread,
    time::{Duration, Instant},
};

const POLL_INTERVAL: Duration = Duration::from_millis(5);
const REAP_GRACE: Duration = Duration::from_millis(250);
const STDERR_LIMIT: usize = 65_536;

type Pid = libc::pid_t;

pub(super) fn install_ctrl_c_handler() -> Result<(), String> {
    extern "C" fn cancel(_: libc::c_int) {
        CANCELLED.store(true, Relaxed);
    }

    // SAFETY: a zeroed sigaction is initialized below; the handler only sets an atomic flag.
    let result = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = cancel as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut())
    };
    cvt(result).map_err(|e| format!("install Ctrl+C handler: {e}"))
}

pub(super) fn execute(
    spec: &CommandSpec,
    target: &str,
    run_id: &str,
    policy: ProcessPolicy,
    observation: Option<&mut Option<CommandEvidence>>,
) -> Result<CommandOutput, String> {
    if !spec.program.is_absolute() || !spec.cwd.is_absolute() {
        return Err("command requires resolved program and cwd paths".into());
    }
    if !(1..=MAX_TIMEOUT_MS).contains(&spec.timeout_ms) {
        return Err(format!("timeout_ms must be in 1..={MAX_TIMEOUT_MS}"));
    }
    let ProcessPolicy {
        cancellable,
        clear_env,
    } = policy;
    if cancellable && is_cancelled() {
        return Err("command cancelled".into());
    }

    let deadline = Deadline::new(spec.timeout_ms);
    let mut command = Command::new(&spec.program);
    if clear_env {
        command.env_clear();
    }
    let mut child = command
        .args(&spec.args)
        .current_dir(&spec.cwd)
        .env("MATATO_TARGET", target)
        .env("MATATO_RUN_ID", run_id)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(if observation.is_some() {
            Stdio::piped()
        } else {
            Stdio::inherit()
        })
        .process_group(0)
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", spec.program.display()))?;
    let pid = child.id() as Pid;
    let mut stdout = child.stdout.take().expect("spawned with piped stdout");
    let mut stderr = child.stderr.take();
    let mut streams = Streams::default();
    let output = nonblocking(&stdout)
        .and_then(|()| stderr.as_ref().map_or(Ok(()), nonblocking))
        .map_err(|e| format!("configure command pipes: {e}"))
        .and_then(|()| {
            streams.collect(
                &mut stdout,
                stderr.as_mut().map(|pipe| pipe as &mut dyn Read),
                pid,
                deadline,
                cancellable,
            )
        });
    let cleanup = terminate(child, pid);
    if let Some(observation) = observation {
        // Do not report the supervisor's own kill as a recipe exit signal.
        let status = cleanup.as_ref().ok().filter(|_| output.is_ok());
        *observation = Some(CommandEvidence {
            argument_count: spec.args.len(),
            stdin: StdinMode::Closed,
            stdout: streams.stdout.summary(MAX_STDOUT_BYTES),
            stderr: streams.stderr.summary(STDERR_LIMIT),
            exit_code: status.and_then(ExitStatus::code),
            signal: status.and_then(ExitStatusExt::signal),
            recipe_assertions_verified: false,
        });
    }
    match (output, cleanup) {
        (Ok(()), Ok(status)) => Ok(CommandOutput {
            exit_code: status.code(),
            stdout: streams.envelope,
        }),
        (Err(cause), Err(cleanup)) => Err(format!("{cause}; {cleanup}")),
        (Err(e), _) | (_, Err(e)) => Err(e),
    }
}

fn nonblocking(stdout: &impl AsRawFd) -> io::Result<()> {
    // SAFETY: stdout owns this open pipe descriptor; neither command needs a pointer.
    unsafe {
        let flags = libc::fcntl(stdout.as_raw_fd(), libc::F_GETFL);
        cvt(flags)?;
        cvt(libc::fcntl(
            stdout.as_raw_fd(),
            libc::F_SETFL,
            flags | libc::O_NONBLOCK,
        ))
    }
}

#[derive(Default)]
struct Stream {
    bytes: usize,
    eof: bool,
}

impl Stream {
    fn drain(&mut self, pipe: &mut dyn Read, chunk: &mut [u8], limit: usize) -> io::Result<usize> {
        if self.eof {
            return Ok(0);
        }
        match pipe.read(chunk) {
            Ok(n) => {
                self.eof = n == 0;
                self.bytes = (self.bytes + n).min(limit + 1);
                Ok(n)
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }

    fn summary(&self, limit: usize) -> SafeValue {
        SafeValue::bytes(self.eof.then_some(self.bytes), self.bytes > limit)
    }
}

struct Deadline {
    end: Instant,
    timeout_ms: u64,
}

impl Deadline {
    fn new(timeout_ms: u64) -> Self {
        Self {
            end: Instant::now() + Duration::from_millis(timeout_ms),
            timeout_ms,
        }
    }

    fn check(&self) -> Result<(), String> {
        if Instant::now() >= self.end {
            return Err(format!("command timed out after {} ms", self.timeout_ms));
        }
        Ok(())
    }
}

#[derive(Default)]
struct Streams {
    stdout: Stream,
    stderr: Stream,
    envelope: Vec<u8>,
}

impl Streams {
    fn collect(
        &mut self,
        stdout: &mut impl Read,
        mut stderr: Option<&mut dyn Read>,
        pid: Pid,
        deadline: Deadline,
        cancellable: bool,
    ) -> Result<(), String> {
        let mut chunk = [0; 8192];
        let mut exited = false;
        loop {
            if cancellable && is_cancelled() {
                return Err("command cancelled".into());
            }
            deadline.check()?;
            if !exited {
                exited = has_exited(pid).map_err(|e| format!("observe command exit: {e}"))?;
            }
            let n = self
                .stdout
                .drain(stdout, &mut chunk, MAX_STDOUT_BYTES)
                .map_err(|e| format!("read command stdout: {e}"))?;
            self.envelope
                .extend_from_slice(&chunk[..n.min(MAX_STDOUT_BYTES + 1 - self.envelope.len())]);
            // Service each ready pipe once per iteration, even if the other stays busy.
            let m = match stderr.as_deref_mut() {
                Some(pipe) => self
                    .stderr
                    .drain(pipe, &mut chunk, STDERR_LIMIT)
                    .map_err(|e| format!("read command stderr: {e}"))?,
                None => 0,
            };
            if exited && self.stdout.eof && (stderr.is_none() || self.stderr.eof) {
                return Ok(());
            }
            if n == 0 && m == 0 {
                pause_until(deadline.end);
            }
        }
    }
}

fn has_exited(pid: Pid) -> io::Result<bool> {
    // SAFETY: waitid writes siginfo. WNOWAIT keeps the leader's PID reserved
    // until after the group signal, so we do not signal a recycled group ID.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        match cvt(libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )) {
            Ok(()) => Ok(info.si_pid() != 0),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(false),
            Err(e) => Err(e),
        }
    }
}

fn terminate(mut child: Child, pid: Pid) -> Result<ExitStatus, String> {
    // Do not signal by PID if the direct child is no longer waitable.
    has_exited(pid).map_err(|e| format!("observe command before cleanup: {e}"))?;
    // SAFETY: pid is the positive ID of our unreaped child and the group it created.
    let signal = cvt(unsafe { libc::kill(-pid, libc::SIGKILL) });
    let signal_error = signal
        .err()
        .filter(|e| e.raw_os_error() != Some(libc::ESRCH));
    let deadline = Instant::now() + REAP_GRACE;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return match signal_error {
                    Some(e) => Err(format!("kill command group: {e}")),
                    None => Ok(status),
                };
            }
            Err(e) if e.kind() != io::ErrorKind::Interrupted => {
                return Err(format!("reap command: {e}"));
            }
            _ if Instant::now() >= deadline => break,
            _ => pause_until(deadline),
        }
    }
    // A task stuck in the kernel may not exit promptly even after SIGKILL.
    thread::Builder::new()
        .name("matato-command-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(|e| format!("command reap timed out; start reaper: {e}"))?;
    Err(match signal_error {
        Some(e) => format!("kill command group: {e}; command reap timed out"),
        None => "command reap timed out".into(),
    })
}

fn pause_until(deadline: Instant) {
    thread::sleep(POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
}

fn cvt(result: libc::c_int) -> io::Result<()> {
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
