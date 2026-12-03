use super::{Observed, SuiteProgress};
use crate::{
    contract::{self, Cleanup, LoadedSuite, Resolved, RuntimeProfile, Status},
    evidence::{
        Diagnostic, Evidence, Phase, SafeLabel, SafeScenarioResult, ScenarioProgress, StepEvidence,
        StepKey, StepStatus, SuiteOutcome,
    },
    http_replay, replay,
    report::BindingLabel,
    runtime::{self, Runtime},
};

pub(super) fn dispatch(
    suite: Resolved,
    run_id: &str,
    evidence: &mut Evidence,
    progress: SuiteProgress<'_>,
) -> Observed<(BindingLabel, SuiteOutcome)> {
    let suite_id = SafeLabel::id(match &suite {
        Resolved::Command(suite) => &suite.suite.id,
        Resolved::Http(suite, _) => &suite.id,
        Resolved::Browser(suite, _) => &suite.id,
        Resolved::InteractiveBrowser(suite) => &suite.id,
    });
    let progress = &|result: &SafeScenarioResult| progress(&suite_id, result);
    let (binding, outcome) = match suite {
        Resolved::Command(suite) => (
            BindingLabel::Profile(SafeLabel::id(&suite.profile_id)),
            run_command(&suite, run_id, evidence, progress),
        ),
        Resolved::Http(suite, target) => (
            BindingLabel::Http,
            http_replay::run_observed(&suite, &target, None, evidence, progress),
        ),
        Resolved::Browser(suite, binding) => (
            BindingLabel::BrowserFixture(SafeLabel::id(binding.fixture())),
            run_browser(&suite, &binding, evidence, progress),
        ),
        Resolved::InteractiveBrowser(suite) => (
            match &suite.target {
                contract::interactive::Target::Managed(id) => {
                    BindingLabel::BrowserFixture(SafeLabel::id(id))
                }
                contract::interactive::Target::Existing(_) => BindingLabel::BrowserOrigin,
            },
            run_interactive(&suite, evidence, progress),
        ),
    };
    let verdict = if outcome.diagnostic.is_some()
        || outcome.cleanup == Cleanup::Failed
        || outcome
            .scenarios
            .iter()
            .any(|s| matches!(s.status, StepStatus::Blocked | StepStatus::NotRun))
    {
        Status::Blocked
    } else if outcome
        .scenarios
        .iter()
        .any(|s| s.status == StepStatus::Fail)
    {
        Status::Fail
    } else {
        Status::Pass
    };
    Observed {
        verdict,
        outcome: (binding, outcome),
    }
}

#[cfg(feature = "browser")]
fn run_browser(
    suite: &contract::browser::BrowserSuite,
    binding: &contract::browser::BrowserBinding,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    use crate::browser_replay::{self, Provision};
    use contract::browser::Action;
    use std::{env, path::Path};

    let driver = env::var_os("MATATO_BROWSER_DRIVER_DIR");
    let chromium = env::var_os("MATATO_BROWSER_CHROMIUM");
    let screenshot_paths: Vec<_> = suite
        .scenarios
        .iter()
        .flat_map(|scenario| &scenario.steps)
        .filter_map(|step| match &step.action {
            Action::Navigate { path } | Action::AssertUrl { path } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    let provision = driver
        .as_deref()
        .zip(chromium.as_deref())
        .map(|(driver, chromium)| Provision {
            driver_dir: Path::new(driver),
            chromium: Path::new(chromium),
            screenshot_paths: &screenshot_paths,
        });
    let target = browser_replay::ReplayTarget {
        binding,
        provision: provision.as_ref(),
    };
    browser_replay::run_observed(suite, target, None, evidence, progress)
}

#[cfg(not(feature = "browser"))]
fn run_browser(
    suite: &contract::browser::BrowserSuite,
    _binding: &contract::browser::BrowserBinding,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    let scenarios = suite
        .scenarios
        .iter()
        .map(|scenario| {
            for step in &scenario.steps {
                evidence.record(StepEvidence::not_run(
                    StepKey::new(&suite.id, &scenario.id, &step.id),
                    Phase::Replay,
                ));
            }
            let result = not_run(&scenario.id);
            progress(&result);
            result
        })
        .collect();
    SuiteOutcome {
        scenarios,
        cleanup: Cleanup::NotRequired,
        diagnostic: Some(Diagnostic::PlatformUnavailable),
    }
}

#[cfg(feature = "browser")]
fn run_interactive(
    suite: &contract::interactive::Suite,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    crate::browser_replay::interactive::run(suite, evidence, progress)
}

#[cfg(not(feature = "browser"))]
fn run_interactive(
    suite: &contract::interactive::Suite,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    let scenarios = suite
        .scenarios
        .iter()
        .map(|scenario| {
            for step in &scenario.steps {
                evidence.record(StepEvidence::not_run(
                    StepKey::new(&suite.id, &scenario.id, &step.id),
                    Phase::Replay,
                ));
            }
            let result = not_run(&scenario.id);
            progress(&result);
            result
        })
        .collect();
    SuiteOutcome {
        scenarios,
        cleanup: Cleanup::NotRequired,
        diagnostic: Some(Diagnostic::PlatformUnavailable),
    }
}

fn not_run(id: &str) -> SafeScenarioResult {
    SafeScenarioResult {
        id: SafeLabel::id(id),
        status: StepStatus::NotRun,
        elapsed: None,
        detail: None,
        failing_step: None,
        expected: None,
        actual: None,
    }
}

fn run_command(
    suite: &LoadedSuite,
    run_id: &str,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    let RuntimeProfile::Managed { target, .. } = &suite.profile;
    let id = &suite.suite.id;
    let mut runtime = Runtime::new(&suite.profile, run_id);
    let preparation = runtime.prepare_with_evidence(id, evidence).err();
    let scenarios = suite
        .suite
        .scenarios
        .iter()
        .map(|scenario| {
            let result = if preparation.is_some() || runtime::is_cancelled() {
                evidence.record(StepEvidence::not_run(
                    StepKey::new(id, &scenario.id, "command"),
                    Phase::Replay,
                ));
                not_run(&scenario.id)
            } else {
                replay::run_with_evidence(id, scenario, target, run_id, evidence)
            };
            progress(&result);
            result
        })
        .collect();
    let required = runtime.cleanup_required();
    let stop = runtime.finish_with_evidence(id, evidence).err();
    let cleanup = match (stop, required) {
        (Some(_), _) => Cleanup::Failed,
        (None, true) => Cleanup::Passed,
        (None, false) => Cleanup::NotRequired,
    };
    SuiteOutcome {
        scenarios,
        cleanup,
        diagnostic: preparation
            .or(stop)
            .or_else(|| runtime::is_cancelled().then_some(Diagnostic::Cancelled)),
    }
}
