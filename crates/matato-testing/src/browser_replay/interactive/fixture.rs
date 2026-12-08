//! Own a managed browser fixture for one scenario. Hold its lease through teardown.
//! Services that outlive start must leave its process group, redirect stdio and
//! let stop find their resources by MATATO_RUN_ID, even after partial startup.

use crate::runtime::is_cancelled;
use crate::{
    contract::{CommandSpec, RuntimeProfile},
    evidence::{
        Diagnostic, Evidence, MissingReason, Phase, SafeValue, StepEvidence, StepKey, StepPayload,
        StepStatus,
    },
};
use std::time::Instant;

#[cfg(target_os = "linux")]
#[path = "fixture_linux.rs"]
mod platform;

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::CommandSpec;
    use crate::evidence::FixtureProcess;
    pub(super) fn execute(
        _: &CommandSpec,
        _: &str,
        _: &str,
        _: bool,
        _: &mut Option<FixtureProcess>,
    ) -> Result<(), String> {
        Err("managed browser fixtures require Linux".into())
    }
}

pub(crate) struct Fixture<'a> {
    profile: &'a RuntimeProfile,
    run: &'a str,
    suite: &'a str,
    scenario: &'a str,
    lease: Option<std::fs::File>,
}

impl<'a> Fixture<'a> {
    pub(crate) fn new(
        profile: &'a RuntimeProfile,
        run: &'a str,
        suite: &'a str,
        scenario: &'a str,
    ) -> Self {
        Self {
            profile,
            run,
            suite,
            scenario,
            lease: None,
        }
    }

    pub(crate) fn prepare(&mut self, evidence: &mut Evidence) -> Result<(), Diagnostic> {
        if is_cancelled() {
            return Err(Diagnostic::Cancelled);
        }
        let RuntimeProfile::Managed {
            start, readiness, ..
        } = self.profile;
        let lease = std::fs::File::open(&start.program).map_err(|_| Diagnostic::SetupFailed)?;
        lease.try_lock().map_err(|_| Diagnostic::SetupFailed)?;
        self.lease = Some(lease);
        if let Err(issue) = self.lifecycle("start", start, Phase::Setup, Some(evidence)) {
            evidence.record(StepEvidence::not_run(self.key("readiness"), Phase::Setup));
            return Err(issue);
        }
        self.lifecycle("readiness", readiness, Phase::Setup, Some(evidence))
    }

    fn key(&self, phase: &str) -> StepKey {
        StepKey::new(self.suite, "runtime", &format!("{}.{phase}", self.scenario))
    }

    fn lifecycle(
        &self,
        name: &str,
        command: &CommandSpec,
        phase: Phase,
        evidence: Option<&mut Evidence>,
    ) -> Result<(), Diagnostic> {
        let RuntimeProfile::Managed { target, .. } = self.profile;
        let started = Instant::now();
        let mut observation = None;
        let setup = matches!(phase, Phase::Setup);
        let result =
            platform::execute(command, target, self.run, setup, &mut observation).map_err(|_| {
                if !setup {
                    Diagnostic::CleanupFailed
                } else if is_cancelled() {
                    Diagnostic::Cancelled
                } else {
                    Diagnostic::SetupFailed
                }
            });
        if let Some(evidence) = evidence {
            let code = observation.as_ref().and_then(|process| process.exit_code);
            evidence.record(StepEvidence {
                key: self.key(name),
                phase,
                elapsed: Some(started.elapsed()),
                status: if result.is_ok() {
                    StepStatus::Pass
                } else {
                    StepStatus::Blocked
                },
                detail: result.err().map(SafeValue::Diagnostic),
                expected: Some(SafeValue::Number(0)),
                actual: Some(code.map_or(SafeValue::Unavailable, |code| {
                    SafeValue::Number(code.into())
                })),
                payload: observation.map_or(
                    StepPayload::None(MissingReason::NotAttempted),
                    StepPayload::FixtureProcess,
                ),
            });
        }
        result
    }

    pub(crate) fn cleanup_required(&self) -> bool {
        self.lease.is_some()
    }

    pub(crate) fn finish(mut self, evidence: &mut Evidence) -> Result<(), Diagnostic> {
        self.stop(Some(evidence))
    }

    fn stop(&mut self, evidence: Option<&mut Evidence>) -> Result<(), Diagnostic> {
        if let Some(_lease) = self.lease.take() {
            let RuntimeProfile::Managed { stop, .. } = self.profile;
            self.lifecycle("stop", stop, Phase::Cleanup, evidence)?;
        }
        Ok(())
    }
}

impl Drop for Fixture<'_> {
    fn drop(&mut self) {
        if let Err(issue) = self.stop(None) {
            eprintln!("fixture cleanup: {issue}");
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "fixture_tests.rs"]
mod tests;
