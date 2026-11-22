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

use crate::contract::{CommandSpec, RuntimeProfile};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

#[cfg(target_os = "linux")]
#[path = "runtime/linux.rs"]
mod platform;

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::{CommandOutput, CommandSpec};

    pub(super) const UNSUPPORTED: &str = "runtime supervision requires Linux";

    pub(super) fn execute(
        _: &CommandSpec,
        _: &str,
        _: &str,
        _: bool,
    ) -> Result<CommandOutput, String> {
        Err(UNSUPPORTED.into())
    }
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
    platform::execute(command, target, run_id, true)
}

pub struct Runtime<'a> {
    profile: &'a RuntimeProfile,
    run_id: &'a str,
    attempted: bool,
    #[cfg(target_os = "linux")]
    lease: Option<std::fs::File>,
}

impl<'a> Runtime<'a> {
    pub fn new(profile: &'a RuntimeProfile, run_id: &'a str) -> Runtime<'a> {
        Self {
            profile,
            run_id,
            attempted: false,
            #[cfg(target_os = "linux")]
            lease: None,
        }
    }

    pub fn prepare(&mut self) -> Result<(), String> {
        if std::mem::replace(&mut self.attempted, true) {
            return Err("runtime preparation already attempted".into());
        }
        if is_cancelled() {
            return Err("runtime preparation cancelled".into());
        }
        match self.profile {
            RuntimeProfile::External { target, readiness } => {
                self.lifecycle("readiness", readiness, target, true)
            }
            RuntimeProfile::Managed {
                target,
                start,
                readiness,
                ..
            } => {
                self.acquire(start)?;
                self.lifecycle("start", start, target, true)?;
                self.lifecycle("readiness", readiness, target, true)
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
    ) -> Result<(), String> {
        match platform::execute(command, target, self.run_id, cancellable) {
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
        self.stop()
    }

    fn stop(&mut self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if let Some(_lease) = self.lease.take()
            && let RuntimeProfile::Managed { target, stop, .. } = self.profile
        {
            return self.lifecycle("stop", stop, target, false);
        }
        Ok(())
    }
}

impl Drop for Runtime<'_> {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            eprintln!("runtime cleanup: {e}");
        }
    }
}
