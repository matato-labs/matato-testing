//! Select saved work, dispatch deterministic adapters and finalize local reports.

pub use crate::contract::{Bindings, Resolved, Selection, Selector};
use crate::{
    contract::{self, Cleanup, LoadedSuite, RuntimeProfile, Status},
    evidence::{
        Diagnostic, Evidence, Phase, SafeLabel, SafeScenarioResult, StepEvidence, StepKey,
        StepStatus, SuiteOutcome,
    },
    http_replay, replay,
    report::{self, BindingLabel, RunSummary, SuiteRow},
    runtime::{self, Runtime},
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub struct ExecuteRequest {
    pub root: PathBuf,
    pub selector: Selector,
    pub bindings: Bindings,
}

pub struct Execution {
    pub root: PathBuf,
    pub run_id: String,
    pub selector: Selector,
    bindings: Bindings,
    selection: Result<Vec<Selection>, &'static str>,
}

impl Execution {
    pub fn open(request: ExecuteRequest) -> Result<Self, &'static str> {
        let root = contract::git_root(&request.root)?;
        // Keep a failed selection with a valid root so MAT-14 can commit a
        // fresh report and the CLI can distinguish exit 3 from blocked.
        let selection = contract::lookup(&root, &request.selector);
        Ok(Self {
            root,
            selection,
            run_id: contract::nonce()?,
            selector: request.selector,
            bindings: request.bindings,
        })
    }

    /// Dispatch once per eligible suite, in snapshot order.
    pub fn execute<T>(
        &self,
        mut dispatch: impl FnMut(Resolved, &str) -> Observed<T>,
    ) -> Result<Schedule<'_, T>, &'static str> {
        let selection = self.selection.as_ref().map_err(|error| *error)?;
        let wildcard = matches!(self.selector, Selector::All);
        #[cfg(target_os = "linux")]
        runtime::install_ctrl_c_handler().map_err(|_| "cannot install cancellation handler")?;
        let start = Instant::now();
        let mut rows = Vec::with_capacity(selection.len());
        let mut verdict = None;
        for item in selection {
            let started = Instant::now();
            let disposition = self.run_selected(item, wildcard, &mut dispatch)?;
            let status = match &disposition {
                Disposition::Observed(observation) => Some(observation.verdict),
                Disposition::Blocked(_) | Disposition::NotRun => Some(Status::Blocked),
                Disposition::Excluded(_) => None,
            };
            verdict = verdict
                .into_iter()
                .chain(status)
                .max_by_key(|status| status.exit_code());
            let elapsed = match &disposition {
                Disposition::NotRun | Disposition::Excluded(_) => None,
                _ => Some(started.elapsed()),
            };
            rows.push(Row {
                selection: item,
                disposition,
                elapsed,
            });
        }
        let diagnostic = if runtime::is_cancelled() {
            Some("execution cancelled")
        } else if verdict.is_none() {
            Some("no eligible suites")
        } else {
            None
        };
        Ok(Schedule {
            verdict: if diagnostic.is_some() {
                Status::Blocked
            } else {
                verdict.unwrap_or(Status::Blocked)
            },
            diagnostic,
            elapsed: start.elapsed(),
            rows,
        })
    }

    fn run_selected<T>(
        &self,
        item: &Selection,
        wildcard: bool,
        dispatch: &mut impl FnMut(Resolved, &str) -> Observed<T>,
    ) -> Result<Disposition<T>, &'static str> {
        if runtime::is_cancelled() {
            return Ok(Disposition::NotRun);
        }
        let identity = match contract::saved_identity(&self.root, &item.suite) {
            Ok(identity) => identity,
            Err(error) => return Ok(Disposition::Blocked(error)),
        };
        if wildcard && !identity.direct_http && !self.bindings.supplied(identity.kind) {
            let reason = match identity.kind {
                contract::Kind::Command => "excluded: command suite requires --profile",
                contract::Kind::Http => "excluded: HTTP suite requires --url",
                contract::Kind::Browser => "excluded: browser suite requires --url and --fixture",
            };
            return Ok(Disposition::Excluded(reason));
        }
        if !wildcard && self.bindings.unused(identity.kind) {
            return Err("unused binding option for selected suite");
        }
        let mut suite = match contract::preflight(&self.root, &item.suite, &self.bindings) {
            Ok(suite) => suite,
            Err(error) => return Ok(Disposition::Blocked(error)),
        };
        if let Some(id) = &item.scenario
            && !retain_scenario(&mut suite, id)
        {
            return Ok(Disposition::Blocked(
                "selected scenario no longer in manifest",
            ));
        }
        if runtime::is_cancelled() {
            return Ok(Disposition::NotRun);
        }
        Ok(Disposition::Observed(dispatch(suite, &self.run_id)))
    }
}

fn retain_scenario(suite: &mut Resolved, id: &str) -> bool {
    match suite {
        Resolved::Command(suite) => {
            suite.suite.scenarios.retain(|scenario| scenario.id == id);
            !suite.suite.scenarios.is_empty()
        }
        Resolved::Http(suite, _) => {
            suite.scenarios.retain(|scenario| scenario.id == id);
            !suite.scenarios.is_empty()
        }
        Resolved::Browser(suite, _) => {
            suite.scenarios.retain(|scenario| scenario.id == id);
            !suite.scenarios.is_empty()
        }
    }
}

/// A verified adapter verdict and its safe outcome.
pub struct Observed<T> {
    pub verdict: Status,
    pub outcome: T,
}

pub enum Disposition<T> {
    Excluded(&'static str),
    NotRun,
    Blocked(&'static str),
    Observed(Observed<T>),
}

pub struct Row<'a, T> {
    pub selection: &'a Selection,
    pub disposition: Disposition<T>,
    pub elapsed: Option<Duration>,
}

pub struct Schedule<'a, T> {
    pub verdict: Status,
    pub diagnostic: Option<&'static str>,
    pub elapsed: Duration,
    pub rows: Vec<Row<'a, T>>,
}

pub struct Output {
    pub code: u8,
    pub summary: String,
    pub report: String,
}

pub fn run(request: ExecuteRequest) -> Result<Output, &'static str> {
    run_with_terminal(request, false)
}

pub fn run_with_terminal(request: ExecuteRequest, verbose: bool) -> Result<Output, &'static str> {
    let execution = Execution::open(request)?;
    run_report(
        &execution.root,
        &execution.run_id,
        execution.selector.label(),
        ReportKind::Latest { verbose },
        |run, evidence| match execution.execute(|suite, run_id| dispatch(suite, run_id, evidence)) {
            Ok(schedule) => {
                run.verdict = schedule.verdict;
                run.diagnostic = schedule.diagnostic.map(safe_diagnostic);
                run.suites = schedule.rows.into_iter().map(suite_row).collect();
            }
            Err(error) => run.runner_error = Some(safe_diagnostic(error)),
        },
    )
}

pub(crate) fn run_candidate(
    root: &Path,
    run_id: &str,
    selector: &str,
    suite: Result<Resolved, Diagnostic>,
    still_current: impl Fn() -> bool,
) -> Result<Output, &'static str> {
    let kind = ReportKind::Verification;
    run_report(root, run_id, selector, kind, |run, evidence| {
        #[cfg(target_os = "linux")]
        if runtime::install_ctrl_c_handler().is_err() {
            run.runner_error = Some(Diagnostic::SupervisionFailed);
            return;
        }
        let suite = match suite {
            Ok(pair) => pair,
            Err(error) => {
                run.diagnostic = Some(error);
                return;
            }
        };
        if !still_current() {
            run.diagnostic = Some(Diagnostic::StaleCandidate);
            return;
        }
        let (id, count, required) = candidate_coverage(&suite);
        let selection = Selection {
            suite: id.into(),
            scenario: None,
        };
        let start = Instant::now();
        let observed = dispatch(suite, run_id, evidence);
        let mut row = suite_row(Row {
            selection: &selection,
            disposition: Disposition::Observed(observed),
            elapsed: Some(start.elapsed()),
        });
        let diagnostic = candidate_diagnostic(&row, count, required, still_current());
        run.verdict = row.verdict.unwrap_or(Status::Blocked);
        if let Some(error) = diagnostic {
            run.diagnostic = Some(error);
            run.verdict = Status::Blocked;
            row.verdict = Some(Status::Blocked);
        }
        run.suites.push(row);
    })
}

fn candidate_coverage(suite: &Resolved) -> (&str, usize, bool) {
    match suite {
        Resolved::Http(suite, _) => (
            &suite.id,
            suite.scenarios.len(),
            suite.scenarios.iter().any(|s| s.cleanup.is_some()),
        ),
        Resolved::Browser(suite, _) => (&suite.id, suite.scenarios.len(), true),
        Resolved::Command(suite) => (&suite.suite.id, suite.suite.scenarios.len(), true),
    }
}

fn candidate_diagnostic(
    row: &SuiteRow,
    count: usize,
    cleanup_required: bool,
    current: bool,
) -> Option<Diagnostic> {
    if runtime::is_cancelled() {
        Some(Diagnostic::Cancelled)
    } else if !current {
        Some(Diagnostic::StaleCandidate)
    } else if row.verdict == Some(Status::Pass) && (count == 0 || row.scenarios.len() != count) {
        Some(Diagnostic::InvalidManifest)
    } else if row.verdict == Some(Status::Pass)
        && cleanup_required
        && row.cleanup != Cleanup::Passed
    {
        Some(Diagnostic::CleanupFailed)
    } else {
        None
    }
}

enum ReportKind {
    Latest { verbose: bool },
    Verification,
}

fn run_report(
    root: &Path,
    run_id: &str,
    selector: &str,
    kind: ReportKind,
    perform: impl FnOnce(&mut RunSummary, &mut Evidence),
) -> Result<Output, &'static str> {
    let started = Instant::now();
    let mut evidence = match kind {
        ReportKind::Latest { .. } => Evidence::transient(run_id),
        ReportKind::Verification => Evidence::open(root, run_id)
            .map_err(|_| "could not create a fresh report directory; no replay attempted")?,
    };
    let before = report::safe_revision(root);
    let mut run = RunSummary {
        run_id: SafeLabel::id(run_id),
        selector: SafeLabel::selector(selector),
        verdict: Status::Blocked,
        elapsed: Duration::ZERO,
        start_revision: before.as_ref().ok().cloned(),
        end_revision: None,
        suites: Vec::new(),
        diagnostic: None,
        runner_error: before.err(),
    };
    if run.runner_error.is_none() {
        perform(&mut run, &mut evidence);
        match report::safe_revision(root) {
            Ok(after) => run.end_revision = Some(after),
            Err(error) => run.runner_error = Some(error),
        }
    }
    run.elapsed = started.elapsed();
    let summary = if matches!(kind, ReportKind::Latest { verbose: true }) {
        report::terminal_run(&run, Some(&evidence))
    } else {
        report::terminal_overview(&run, Some(&evidence))
    };
    let saved = match kind {
        ReportKind::Latest { .. } => report::finish_latest(root, &run, &evidence),
        ReportKind::Verification => report::finish(evidence, &run),
    };
    let code = if saved.is_err() || run.runner_error.is_some() {
        3
    } else {
        run.verdict.exit_code()
    };
    Ok(Output {
        code,
        summary,
        report: report::terminal_report(saved.as_deref()),
    })
}

fn safe_diagnostic(error: &'static str) -> Diagnostic {
    match error {
        "execution cancelled" => Diagnostic::Cancelled,
        "no eligible suites" => Diagnostic::NoEligibleSuites,
        "ambiguous scenario ID" => Diagnostic::AmbiguousSelector,
        "unknown suite or scenario ID" => Diagnostic::UnknownSelector,
        "cannot install cancellation handler" => Diagnostic::SupervisionFailed,
        "missing or unsafe verification sidecar" => Diagnostic::VerificationRequired,
        _ if error.contains("verification") || error.contains("verified revision") => {
            Diagnostic::InvalidVerification
        }
        "unused binding option for selected suite"
        | "supplied binding does not match the verified binding"
        | "unknown profile"
        | "invalid HTTP base URL"
        | "invalid browser origin"
        | "invalid browser fixture ID"
        | "browser binding does not match fixture manifest" => Diagnostic::BindingMismatch,
        _ if error.contains("requires --") => Diagnostic::MissingBinding,
        _ => Diagnostic::InvalidManifest,
    }
}

fn suite_row(row: Row<'_, (BindingLabel, SuiteOutcome)>) -> SuiteRow {
    let mut result = SuiteRow {
        id: SafeLabel::id(&row.selection.suite),
        binding: None,
        verdict: Some(Status::Blocked),
        elapsed: row.elapsed,
        diagnostic: None,
        cleanup: Cleanup::NotRequired,
        scenarios: Vec::new(),
    };
    match row.disposition {
        Disposition::Observed(Observed {
            verdict,
            outcome: (binding, outcome),
        }) => {
            result.binding = Some(binding);
            result.verdict = Some(verdict);
            result.diagnostic = outcome.diagnostic;
            result.cleanup = outcome.cleanup;
            result.scenarios = outcome.scenarios;
        }
        Disposition::Blocked(error) => result.diagnostic = Some(safe_diagnostic(error)),
        Disposition::Excluded(_) => {
            result.verdict = None;
            result.diagnostic = Some(Diagnostic::ExcludedNoBinding);
        }
        Disposition::NotRun => result.diagnostic = Some(Diagnostic::Cancelled),
    }
    result
}

fn dispatch(
    suite: Resolved,
    run_id: &str,
    evidence: &mut Evidence,
) -> Observed<(BindingLabel, SuiteOutcome)> {
    let (binding, outcome) = match suite {
        Resolved::Command(suite) => (
            BindingLabel::Profile(SafeLabel::id(&suite.profile_id)),
            run_command(&suite, run_id, evidence),
        ),
        Resolved::Http(suite, target) => (
            BindingLabel::Http,
            http_replay::run_with_evidence(&suite, &target, None, evidence),
        ),
        Resolved::Browser(suite, binding) => (
            BindingLabel::BrowserFixture(SafeLabel::id(binding.fixture())),
            run_browser(&suite, &binding, evidence),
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
    browser_replay::run(suite, binding, None, provision.as_ref(), evidence)
}

#[cfg(not(feature = "browser"))]
fn run_browser(
    suite: &contract::browser::BrowserSuite,
    _binding: &contract::browser::BrowserBinding,
    evidence: &mut Evidence,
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
            not_run(&scenario.id)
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

fn run_command(suite: &LoadedSuite, run_id: &str, evidence: &mut Evidence) -> SuiteOutcome {
    let RuntimeProfile::Managed { target, .. } = &suite.profile;
    let id = &suite.suite.id;
    let mut runtime = Runtime::new(&suite.profile, run_id);
    let preparation = runtime.prepare_with_evidence(id, evidence).err();
    let scenarios = suite
        .suite
        .scenarios
        .iter()
        .map(|scenario| {
            if preparation.is_some() || runtime::is_cancelled() {
                evidence.record(StepEvidence::not_run(
                    StepKey::new(id, &scenario.id, "command"),
                    Phase::Replay,
                ));
                return not_run(&scenario.id);
            }
            replay::run_with_evidence(id, scenario, target, run_id, evidence)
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
