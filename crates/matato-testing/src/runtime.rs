//! Runs preflighted commands against the explicit profile target.
//!
//! Measured on x86_64 Linux. Other operating systems fail closed.
//! The supervisor kills the command's process group and reaps its direct child.
//! Managed services that outlive `start` must leave that group, redirect their
//! stdio and be tracked by the profile under `MATATO_RUN_ID`. Only `stop` can
//! clean up such services. Recipes must not leave untracked processes behind.
//! A failed stop (or an uncatchable runner termination) can leave resources.
//! Managed runs take a nonblocking exclusive lock on the readable start
//! executable's inode through cleanup. This also serializes profiles that share
//! that file. The lock does not cover different executables sharing a target,
//! replaced executables, or hosts/filesystems without shared lock semantics.
//! The runner must leave SIGCHLD at its default and own child reaping. Command
//! deadlines bound supervision, not a spawn syscall stuck in the kernel; reaping
//! after SIGKILL has a short additional grace period.

use crate::{
    contract::{CommandSpec, RuntimeProfile},
    evidence::{
        CommandEvidence, Diagnostic, Evidence, MissingReason, Phase, SafeValue, StepEvidence,
        StepKey, StepPayload, StepStatus,
    },
};
use std::{
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Instant,
};

pub(crate) const MAX_STDOUT_BYTES: usize = 65_536;

#[cfg(target_os = "linux")]
#[path = "runtime/linux.rs"]
mod platform;

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::{CommandEvidence, CommandOutput, CommandSpec, ProcessPolicy};

    pub(super) const UNSUPPORTED: &str = "runtime supervision requires Linux";

    pub(super) fn execute(
        _: &CommandSpec,
        _: &str,
        _: &str,
        _: ProcessPolicy,
        _: Option<&mut Option<CommandEvidence>>,
    ) -> Result<CommandOutput, String> {
        Err(UNSUPPORTED.into())
    }
}

#[derive(Clone, Copy)]
struct ProcessPolicy {
    cancellable: bool,
    clear_env: bool,
}

static CANCELLED: AtomicBool = AtomicBool::new(false);

/// Install the CLI's process-wide SIGINT handler before starting a run. The
/// cancellation flag stays set until process exit. Call `finish` even after
/// cancellation, and check `is_cancelled` before scheduling more scenarios.
pub fn install_ctrl_c_handler() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        use std::sync::OnceLock;
        static INSTALL: OnceLock<Result<(), String>> = OnceLock::new();
        INSTALL
            .get_or_init(platform::install_ctrl_c_handler)
            .clone()
    }
    #[cfg(not(target_os = "linux"))]
    Err(platform::UNSUPPORTED.into())
}

pub fn is_cancelled() -> bool {
    CANCELLED.load(Relaxed)
}

#[derive(Debug)]
pub struct CommandOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
}

/// Execute a resolved command. Stderr goes directly to the caller's stderr.
/// Nonzero exit codes remain distinct from supervision errors.
pub fn execute(command: &CommandSpec, target: &str, run_id: &str) -> Result<CommandOutput, String> {
    platform::execute(
        command,
        target,
        run_id,
        ProcessPolicy {
            cancellable: true,
            clear_env: false,
        },
        None,
    )
}

pub(crate) fn execute_observed(
    command: &CommandSpec,
    target: &str,
    run_id: &str,
    clear_env: bool,
) -> (Result<CommandOutput, String>, Option<CommandEvidence>) {
    let mut observation = None;
    let output = platform::execute(
        command,
        target,
        run_id,
        ProcessPolicy {
            cancellable: true,
            clear_env,
        },
        Some(&mut observation),
    );
    (output, observation)
}

pub(crate) fn command_diagnostic(cancellable: bool, failure: Diagnostic) -> Diagnostic {
    if cancellable && is_cancelled() {
        Diagnostic::Cancelled
    } else if !cfg!(target_os = "linux") {
        Diagnostic::PlatformUnavailable
    } else {
        failure
    }
}

pub(crate) fn command_payload(observation: Option<CommandEvidence>) -> StepPayload {
    observation.map_or(
        StepPayload::None(MissingReason::NotAttempted),
        StepPayload::Command,
    )
}

struct LifecycleEvidence<'a> {
    suite_id: &'a str,
    sink: &'a mut Evidence,
}

pub struct Runtime<'a> {
    profile: &'a RuntimeProfile,
    run_id: &'a str,
    attempted: bool,
    quiet: bool,
    clear_env: bool,
    #[cfg(target_os = "linux")]
    lease: Option<std::fs::File>,
}

impl<'a> Runtime<'a> {
    pub fn new(profile: &'a RuntimeProfile, run_id: &'a str) -> Runtime<'a> {
        Self {
            profile,
            run_id,
            attempted: false,
            quiet: false,
            clear_env: false,
            #[cfg(target_os = "linux")]
            lease: None,
        }
    }

    pub(crate) fn with_empty_environment(mut self, clear_env: bool) -> Self {
        self.clear_env = clear_env;
        self
    }

    pub fn prepare(&mut self) -> Result<(), String> {
        self.prepare_inner(None)
    }

    /// Prepare the profile without forwarding command stderr or raw diagnostics.
    pub fn prepare_with_evidence(
        &mut self,
        suite_id: &str,
        evidence: &mut Evidence,
    ) -> Result<(), Diagnostic> {
        self.quiet = true;
        self.prepare_inner(Some(LifecycleEvidence {
            suite_id,
            sink: evidence,
        }))
        .map_err(|_| command_diagnostic(true, Diagnostic::SetupFailed))
    }

    fn prepare_inner(&mut self, mut evidence: Option<LifecycleEvidence<'_>>) -> Result<(), String> {
        if std::mem::replace(&mut self.attempted, true) {
            return Err("runtime preparation already attempted".into());
        }
        if is_cancelled() {
            return Err("runtime preparation cancelled".into());
        }
        match self.profile {
            RuntimeProfile::External { target, readiness } => {
                self.lifecycle("readiness", readiness, target, true, evidence.as_mut())
            }
            RuntimeProfile::Managed {
                target,
                start,
                readiness,
                ..
            } => {
                self.acquire(start)?;
                if let Err(error) = self.lifecycle("start", start, target, true, evidence.as_mut())
                {
                    if let Some(evidence) = evidence {
                        evidence.sink.record(StepEvidence::not_run(
                            StepKey::new(evidence.suite_id, "runtime", "readiness"),
                            Phase::Setup,
                        ));
                    }
                    return Err(error);
                }
                self.lifecycle("readiness", readiness, target, true, evidence.as_mut())
            }
        }
    }

    fn acquire(&mut self, start: &CommandSpec) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            use std::fs::{File, TryLockError};
            // shortcut: lock the start executable inode (also serializes profiles
            // that share it); switch to an explicit lease key when the contract has one.
            let lease =
                File::open(&start.program).map_err(|e| format!("managed profile lock: {e}"))?;
            lease.try_lock().map_err(|e| match e {
                TryLockError::WouldBlock => "managed profile already in use".into(),
                TryLockError::Error(e) => format!("managed profile lock: {e}"),
            })?;
            self.lease = Some(lease);
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = start;
            Err(platform::UNSUPPORTED.into())
        }
    }

    fn lifecycle(
        &self,
        phase: &str,
        command: &CommandSpec,
        target: &str,
        cancellable: bool,
        evidence: Option<&mut LifecycleEvidence<'_>>,
    ) -> Result<(), String> {
        let started = Instant::now();
        let mut observation = None;
        let capture = (self.quiet || evidence.is_some()).then_some(&mut observation);
        let output = platform::execute(
            command,
            target,
            self.run_id,
            ProcessPolicy {
                cancellable,
                clear_env: self.clear_env,
            },
            capture,
        );
        if let Some(evidence) = evidence {
            let passed = matches!(&output, Ok(output) if output.exit_code == Some(0));
            let failure = if cancellable {
                Diagnostic::SetupFailed
            } else {
                Diagnostic::CleanupFailed
            };
            evidence.sink.record(StepEvidence {
                key: StepKey::new(evidence.suite_id, "runtime", phase),
                phase: if cancellable {
                    Phase::Setup
                } else {
                    Phase::Cleanup
                },
                elapsed: Some(started.elapsed()),
                status: if passed {
                    StepStatus::Pass
                } else {
                    StepStatus::Blocked
                },
                detail: (!passed)
                    .then(|| SafeValue::Diagnostic(command_diagnostic(cancellable, failure))),
                expected: Some(SafeValue::Number(0)),
                actual: Some(
                    observation
                        .as_ref()
                        .and_then(|process| process.exit_code)
                        .map_or(SafeValue::Unavailable, |code| {
                            SafeValue::Number(code.into())
                        }),
                ),
                payload: command_payload(observation),
            });
        }
        match output {
            Ok(CommandOutput {
                exit_code: Some(0), ..
            }) => Ok(()),
            Ok(CommandOutput {
                exit_code: Some(code),
                ..
            }) => Err(format!("{phase}: exit code {code}")),
            Ok(_) => Err(format!("{phase}: terminated by signal")),
            Err(e) => Err(format!("{phase}: {e}")),
        }
    }

    /// Whether `finish` will attempt managed cleanup.
    pub fn cleanup_required(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.lease.is_some();
        #[cfg(not(target_os = "linux"))]
        false
    }

    /// Call once after every preparation attempt, including on error. Stop
    /// ignores cancellation, but still uses its configured timeout.
    pub fn finish(mut self) -> Result<(), String> {
        self.stop(None)
    }

    /// Finish managed cleanup, ignoring cancellation as in `finish`.
    pub fn finish_with_evidence(
        mut self,
        suite_id: &str,
        evidence: &mut Evidence,
    ) -> Result<(), Diagnostic> {
        self.quiet = true;
        self.stop(Some(LifecycleEvidence {
            suite_id,
            sink: evidence,
        }))
        .map_err(|_| Diagnostic::CleanupFailed)
    }

    fn stop(&mut self, mut evidence: Option<LifecycleEvidence<'_>>) -> Result<(), String> {
        #[cfg(not(target_os = "linux"))]
        let _ = evidence.as_mut();

        #[cfg(target_os = "linux")]
        if let Some(_lease) = self.lease.take()
            && let RuntimeProfile::Managed { target, stop, .. } = self.profile
        {
            return self.lifecycle("stop", stop, target, false, evidence.as_mut());
        }
        Ok(())
    }
}

impl Drop for Runtime<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.stop(None) {
            if self.quiet {
                eprintln!("runtime cleanup: {}", Diagnostic::CleanupFailed);
            } else {
                eprintln!("runtime cleanup: {e}");
            }
        }
    }
}
