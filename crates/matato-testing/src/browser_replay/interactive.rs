//! Interactive and read-only replay share the native driver and report pipeline.
mod actions;
mod fixture;

mod network;
mod policy;
#[cfg(all(test, target_os = "linux"))]
#[path = "../../tests/bdd/fixture.rs"]
pub(crate) mod steps;
mod target;

use self::{actions::Session, fixture::Fixture, policy::Managed, target::Destination};
use super::{CHROMIUM_VERSION, Files, Provision, checked_files, closed, local_process};
use crate::{
    contract::{
        Cleanup,
        interactive::{Scenario, Suite, Target},
        nonce,
    },
    evidence::{
        Diagnostic, Evidence, MissingReason, Phase, SafeLabel, SafeScenarioResult, SafeValue,
        ScenarioProgress, StepEvidence, StepKey, StepPayload, StepStatus, SuiteOutcome,
    },
    runtime,
};
use std::{env, path::Path, sync::Arc, time::Instant};

pub(crate) fn run(
    suite: &Suite,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    match Runner::open(suite) {
        Ok(runner) => runner.run(suite, evidence, progress),
        Err(issue) => SuiteOutcome {
            scenarios: suite
                .scenarios
                .iter()
                .map(|scenario| {
                    let result = Replay { suite, scenario }.unstarted(evidence, Some(issue));
                    progress(&result);
                    result
                })
                .collect(),
            cleanup: Cleanup::NotRequired,
            diagnostic: Some(issue),
        },
    }
}

struct Runner {
    target: Arc<Destination>,
    files: Files,
    async_runtime: tokio::runtime::Runtime,
}

impl Runner {
    fn open(suite: &Suite) -> Result<Self, Diagnostic> {
        let unavailable = Diagnostic::PlatformUnavailable;
        if !cfg!(target_os = "linux") {
            return Err(unavailable);
        }
        runtime::install_shutdown_handlers().map_err(|_| Diagnostic::SupervisionFailed)?;
        let target = match &suite.target {
            Target::Managed(fixture) => {
                let path = env::var_os("MATATO_INTERACTIVE_FIXTURE_POLICY")
                    .ok_or(Diagnostic::FixturePolicy)?;
                let managed = Managed::load(Path::new(&path), suite, fixture)
                    .ok_or(Diagnostic::FixturePolicy)?;
                Destination::Managed(Box::new(managed))
            }
            Target::Existing(origin) => Destination::Existing(origin.clone()),
        };
        let driver = env::var_os("MATATO_BROWSER_DRIVER_DIR").ok_or(unavailable)?;
        let chromium = env::var_os("MATATO_BROWSER_CHROMIUM").ok_or(unavailable)?;
        let files = checked_files(&Provision {
            driver_dir: Path::new(&driver),
            chromium: Path::new(&chromium),
            screenshot_paths: &[],
        })
        .ok_or(unavailable)?;
        let async_runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| unavailable)?;
        Ok(Self {
            target: Arc::new(target),
            files,
            async_runtime,
        })
    }

    fn run(
        &self,
        suite: &Suite,
        evidence: &mut Evidence,
        progress: ScenarioProgress<'_>,
    ) -> SuiteOutcome {
        let mut diagnostic = None;
        let mut cleanup = Cleanup::NotRequired;
        let mut scenarios = Vec::new();
        let managed = self.target.managed();
        let reserved = !runtime::is_cancelled()
            && managed.is_none_or(|fixture| fixture.reserve(&evidence.run_id).is_ok());
        if !reserved && !runtime::is_cancelled() {
            diagnostic = Some(Diagnostic::FixtureUnavailable);
        }
        for scenario in &suite.scenarios {
            let replay = Replay { suite, scenario };
            let result = if runtime::is_cancelled() || cleanup == Cleanup::Failed || !reserved {
                replay.unstarted(evidence, diagnostic.filter(|_| !reserved))
            } else {
                let (result, stopped) = self.run_scenario(&replay, evidence);
                if stopped != Cleanup::NotRequired {
                    cleanup = stopped;
                }
                result
            };
            progress(&result);
            scenarios.push(result);
        }
        if reserved
            && cleanup != Cleanup::Failed
            && managed.is_some_and(|fixture| fixture.release().is_err())
        {
            cleanup = Cleanup::Failed;
        }
        let diagnostic = match cleanup {
            Cleanup::Failed => Some(Diagnostic::CleanupFailed),
            _ if runtime::is_cancelled() => Some(Diagnostic::Cancelled),
            _ => diagnostic,
        };
        SuiteOutcome {
            scenarios,
            cleanup,
            diagnostic,
        }
    }

    fn run_scenario(
        &self,
        replay: &Replay<'_>,
        evidence: &mut Evidence,
    ) -> (SafeScenarioResult, Cleanup) {
        let Some(managed) = self.target.managed() else {
            let (mut result, clean) = self.run_browser(replay, None, evidence);
            if !clean {
                result.block(Diagnostic::CleanupFailed);
            }
            return (
                result,
                if clean {
                    Cleanup::Passed
                } else {
                    Cleanup::Failed
                },
            );
        };
        let Ok(run_id) = nonce() else {
            return (
                replay.unstarted(evidence, Some(Diagnostic::SupervisionFailed)),
                Cleanup::NotRequired,
            );
        };
        let suite = &replay.suite.id;
        let mut fixture =
            Fixture::new(&managed.policy.runtime, &run_id, suite, &replay.scenario.id);
        let preparation = fixture
            .prepare(evidence)
            .and_then(|()| prove_fixture(managed, replay, &run_id, evidence));
        let (mut result, browser_clean) = match preparation {
            Ok(()) => self.run_browser(replay, Some(&run_id), evidence),
            Err(issue) => (replay.unstarted(evidence, Some(issue)), true),
        };
        let required = fixture.cleanup_required();
        let stopped = fixture.finish(evidence);
        let cleanup = if stopped.is_err() || !browser_clean {
            result.block(Diagnostic::CleanupFailed);
            Cleanup::Failed
        } else if required {
            Cleanup::Passed
        } else {
            Cleanup::NotRequired
        };
        (result, cleanup)
    }

    fn run_browser(
        &self,
        replay: &Replay<'_>,
        run_id: Option<&str>,
        evidence: &mut Evidence,
    ) -> (SafeScenarioResult, bool) {
        tracing::dispatcher::with_default(&tracing::Dispatch::none(), || {
            self.async_runtime
                .block_on(self.replay(replay, run_id, evidence))
        })
    }

    async fn replay(
        &self,
        replay: &Replay<'_>,
        run_id: Option<&str>,
        evidence: &mut Evidence,
    ) -> (SafeScenarioResult, bool) {
        let started = Instant::now();
        let Ok((private, sink, proxy, process)) = local_process(&self.files, true) else {
            replay.lifecycle(
                evidence,
                "browser-setup",
                Phase::Setup,
                started,
                Some(Diagnostic::PlatformUnavailable),
            );
            return (
                replay.unstarted(evidence, Some(Diagnostic::PlatformUnavailable)),
                true,
            );
        };
        let browser = process.launch(&self.files, &proxy).await;
        let supported = browser.as_ref().filter(|b| b.version() == CHROMIUM_VERSION);
        let issue = supported
            .is_none()
            .then_some(Diagnostic::PlatformUnavailable);
        replay.lifecycle(evidence, "browser-setup", Phase::Setup, started, issue);
        let mut session = Session::new(self.target.clone(), run_id);
        let mut result = match supported {
            Some(browser) => session.steps(browser, replay, evidence).await,
            None => replay.unstarted(evidence, issue),
        };
        let started = Instant::now();
        let context_ok = session.close().await;
        if result.status != StepStatus::Blocked
            && let Some(issue) = session.issue()
        {
            result.block(issue);
        }
        let browser_ok = match browser {
            Some(browser) => closed(browser.close()).await,
            None => true,
        };
        let driver_ok = process.finish().await;
        drop(sink);
        let clean = private.close().is_ok() && driver_ok && browser_ok && context_ok;
        replay.lifecycle(
            evidence,
            "browser-cleanup",
            Phase::Cleanup,
            started,
            (!clean).then_some(Diagnostic::CleanupFailed),
        );
        (result, clean)
    }
}

fn prove_fixture(
    fixture: &Managed,
    replay: &Replay<'_>,
    run_id: &str,
    evidence: &mut Evidence,
) -> Result<(), Diagnostic> {
    let started = Instant::now();
    let proved = !runtime::is_cancelled() && network::prove(fixture, run_id);
    let issue = if runtime::is_cancelled() {
        Some(Diagnostic::Cancelled)
    } else {
        (!proved).then_some(Diagnostic::FixtureUnavailable)
    };
    replay.lifecycle(evidence, "fixture-proof", Phase::Setup, started, issue);
    issue.map_or(Ok(()), Err)
}

struct Replay<'a> {
    suite: &'a Suite,
    scenario: &'a Scenario,
}

impl Replay<'_> {
    fn key(&self, id: &str) -> StepKey {
        StepKey::new(&self.suite.id, &self.scenario.id, id)
    }

    fn lifecycle(
        &self,
        evidence: &mut Evidence,
        id: &str,
        phase: Phase,
        start: Instant,
        issue: Option<Diagnostic>,
    ) {
        evidence.record(StepEvidence {
            key: StepKey::new(
                &self.suite.id,
                "runtime",
                &format!("{}.{id}", self.scenario.id),
            ),
            phase,
            elapsed: Some(start.elapsed()),
            status: if issue.is_some() {
                StepStatus::Blocked
            } else {
                StepStatus::Pass
            },
            detail: issue.map(SafeValue::Diagnostic),
            expected: None,
            actual: None,
            payload: StepPayload::None(MissingReason::NotApplicable),
        });
    }

    fn summary(&self, status: StepStatus, issue: Option<Diagnostic>) -> SafeScenarioResult {
        SafeScenarioResult {
            id: SafeLabel::id(&self.scenario.id),
            status,
            elapsed: None,
            detail: issue.map(SafeValue::Diagnostic),
            failing_step: None,
            expected: None,
            actual: None,
        }
    }

    fn unstarted(&self, evidence: &mut Evidence, issue: Option<Diagnostic>) -> SafeScenarioResult {
        for step in &self.scenario.steps {
            evidence.record(StepEvidence::not_run(self.key(&step.id), Phase::Replay));
        }
        self.summary(
            if issue.is_some() {
                StepStatus::Blocked
            } else {
                StepStatus::NotRun
            },
            issue,
        )
    }
}

impl SafeScenarioResult {
    fn block(&mut self, issue: Diagnostic) {
        self.status = StepStatus::Blocked;
        self.detail = Some(SafeValue::Diagnostic(issue));
        self.failing_step = None;
        self.expected = None;
        self.actual = None;
    }
}
