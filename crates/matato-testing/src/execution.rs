//! Select saved work, dispatch deterministic adapters and finalize local reports.

pub use crate::contract::{Bindings, Resolved, Selection, Selector};
use crate::{
    contract::{self, Cleanup, Kind, SavedManifest, Status, UNUSED_BINDING},
    evidence::{Diagnostic, Evidence, SafeLabel, SafeScenarioResult, SuiteOutcome},
    report::{self, BindingLabel, RunSummary, SuiteRow},
    runtime,
};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod adapters;
use adapters::dispatch;

type SuiteProgress<'a> = &'a (dyn Fn(&SafeLabel, &SafeScenarioResult) + Sync);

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
        let root = contract::project_root(&request.root)?;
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
        let manifests = selection
            .iter()
            .map(|item| SavedManifest::read(&self.root, &item.suite))
            .collect::<Vec<_>>();
        let planned = selection.iter().zip(&manifests);
        // Use the same manifests for the shared origin check and dispatch.
        if wildcard
            && self.bindings.origin.is_none()
            && let Some((item, _)) = planned.clone().find(|(_, manifest)| {
                manifest
                    .as_ref()
                    .is_ok_and(|saved| saved.identity.direct_http)
            })
        {
            return Ok(Schedule {
                verdict: Status::Blocked,
                diagnostic: None,
                elapsed: start.elapsed(),
                rows: vec![Row {
                    selection: item,
                    disposition: Disposition::Blocked(MISSING_ORIGIN),
                    elapsed: None,
                }],
            });
        }
        let rows = planned
            .map(|(item, saved)| {
                self.run_row(
                    item,
                    saved.as_ref().map_err(|error| *error),
                    wildcard,
                    &mut dispatch,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let verdict = rows
            .iter()
            .filter_map(|row| match &row.disposition {
                Disposition::Observed(observation) => Some(observation.verdict),
                Disposition::Blocked(_) | Disposition::NotRun => Some(Status::Blocked),
                Disposition::Excluded(_) => None,
            })
            .max_by_key(|status| status.exit_code());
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

    fn run_row<'a, T>(
        &self,
        item: &'a Selection,
        saved: Result<&SavedManifest, &'static str>,
        wildcard: bool,
        dispatch: impl FnOnce(Resolved, &str) -> Observed<T>,
    ) -> Result<Row<'a, T>, &'static str> {
        let started = Instant::now();
        let disposition = self.run_selected(item, saved, wildcard, dispatch)?;
        let elapsed = match &disposition {
            Disposition::NotRun | Disposition::Excluded(_) => None,
            _ => Some(started.elapsed()),
        };
        Ok(Row {
            selection: item,
            disposition,
            elapsed,
        })
    }

    fn run_selected<T>(
        &self,
        item: &Selection,
        saved: Result<&SavedManifest, &'static str>,
        wildcard: bool,
        dispatch: impl FnOnce(Resolved, &str) -> Observed<T>,
    ) -> Result<Disposition<T>, &'static str> {
        if runtime::is_cancelled() {
            return Ok(Disposition::NotRun);
        }
        let saved = match saved {
            Ok(saved) => saved,
            Err(error) => return Ok(Disposition::Blocked(error)),
        };
        if wildcard && saved.identity.kind == Kind::InteractiveBrowser {
            return Ok(Disposition::Excluded(Diagnostic::ExplicitSelectionRequired));
        }
        if let Err(error) = saved.validate(&item.suite) {
            return Ok(Disposition::Blocked(error));
        }
        if let Some(disposition) = self.selection_gate(&saved.identity, wildcard)? {
            return Ok(disposition);
        }
        let mut suite = match contract::preflight(&self.root, &item.suite, &self.bindings, saved) {
            Ok(suite) => suite,
            Err(UNUSED_BINDING) => return Err(UNUSED_BINDING),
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

    fn selection_gate<T>(
        &self,
        identity: &contract::Identity,
        wildcard: bool,
    ) -> Result<Option<Disposition<T>>, &'static str> {
        if identity.direct_http && self.bindings.origin.is_none() {
            return Ok(Some(Disposition::Blocked(MISSING_ORIGIN)));
        }
        if wildcard && !identity.direct_http && !self.bindings.supplied(identity.kind) {
            let reason = match identity.kind {
                Kind::Command => Diagnostic::ExcludedCommandProfile,
                Kind::Http => Diagnostic::ExcludedHttpUrl,
                Kind::Browser => Diagnostic::ExcludedBrowserBinding,
                Kind::InteractiveBrowser => unreachable!(),
            };
            return Ok(Some(Disposition::Excluded(reason)));
        }
        if !wildcard && self.bindings.unused(identity) {
            return Err(UNUSED_BINDING);
        }
        Ok(None)
    }
}

const MISSING_ORIGIN: &str = "direct suite requires --origin";

fn retain_scenario(suite: &mut Resolved, id: &str) -> bool {
    match suite {
        Resolved::Command(suite) => {
            suite.suite.scenarios.retain(|scenario| scenario.id == id);
            !suite.suite.scenarios.is_empty()
        }
        Resolved::Http(suite, _) => suite.retain_scenario(id),
        Resolved::Browser(suite, _) => {
            suite.scenarios.retain(|scenario| scenario.id == id);
            !suite.scenarios.is_empty()
        }
        Resolved::InteractiveBrowser(suite) => {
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
    Excluded(Diagnostic),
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
    run_with_progress(request, verbose, |_, _| {})
}

/// Report each scenario result as soon as the adapter has it.
pub fn run_with_progress(
    request: ExecuteRequest,
    verbose: bool,
    progress: impl Fn(&SafeLabel, &SafeScenarioResult) + Sync,
) -> Result<Output, &'static str> {
    let execution = Execution::open(request)?;
    run_report(
        &execution.root,
        &execution.run_id,
        execution.selector.label(),
        ReportKind::Latest { verbose },
        |run, evidence| {
            let schedule =
                execution.execute(|suite, run_id| dispatch(suite, run_id, evidence, &progress));
            match schedule {
                Ok(schedule) => {
                    run.verdict = schedule.verdict;
                    run.diagnostic = schedule.diagnostic.map(safe_diagnostic);
                    run.suites = schedule.rows.into_iter().map(suite_row).collect();
                }
                Err(error) => run.runner_error = Some(safe_diagnostic(error)),
            }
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
        let observed = dispatch(suite, run_id, evidence, &|_, _| {});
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
        Resolved::InteractiveBrowser(suite) => (&suite.id, suite.scenarios.len(), true),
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
        ReportKind::Latest { .. } => Evidence::for_execution(root, run_id),
        ReportKind::Verification => Evidence::open(root, run_id)
            .map_err(|_| "could not create a fresh report directory; no replay attempted")?,
    };
    let mut run = RunSummary {
        run_id: SafeLabel::id(run_id),
        selector: SafeLabel::selector(selector),
        verdict: Status::Blocked,
        elapsed: Duration::ZERO,
        start_revision: report::safe_revision(root).ok(),
        end_revision: None,
        suites: Vec::new(),
        diagnostic: None,
        runner_error: None,
    };
    perform(&mut run, &mut evidence);
    run.end_revision = report::safe_revision(root).ok();
    run.elapsed = started.elapsed();
    let summary = if matches!(kind, ReportKind::Latest { verbose: true }) {
        report::terminal_run(&run, Some(&evidence))
    } else {
        report::terminal_overview(&run, Some(&evidence))
    };
    let (saved, screenshots) = match kind {
        ReportKind::Latest { .. } => {
            let saved = report::finish_latest(root, &run, &evidence);
            let screenshots = evidence
                .has_screenshots()
                .then(|| report::finish(evidence, &run));
            (saved, screenshots)
        }
        ReportKind::Verification => (report::finish(evidence, &run), None),
    };
    let mut report = report::terminal_report(saved.as_deref());
    if let Some(screenshots) = screenshots {
        report.push_str(&report::terminal_path(
            "Screenshot report",
            screenshots.as_deref(),
        ));
    }
    let code = if saved.is_err() || run.runner_error.is_some() {
        3
    } else {
        run.verdict.exit_code()
    };
    Ok(Output {
        code,
        summary,
        report,
    })
}

fn safe_diagnostic(error: &'static str) -> Diagnostic {
    match error {
        "execution cancelled" => Diagnostic::Cancelled,
        "no eligible suites" => Diagnostic::NoEligibleSuites,
        "ambiguous scenario ID" | "ambiguous suite ID" => Diagnostic::AmbiguousSelector,
        "unknown suite or scenario ID" => Diagnostic::UnknownSelector,
        "cannot install cancellation handler" => Diagnostic::SupervisionFailed,
        "missing or unsafe verification sidecar" => Diagnostic::VerificationRequired,
        _ if error.contains("verification") || error.contains("verified revision") => {
            Diagnostic::InvalidVerification
        }
        "suite manifest changed during execution" => Diagnostic::ChangedManifest,
        UNUSED_BINDING
        | "supplied binding does not match the verified binding"
        | "unknown profile"
        | "invalid HTTP base URL"
        | "invalid HTTP --origin"
        | "invalid HTTP --auth-origin"
        | "invalid browser origin"
        | "invalid browser fixture ID"
        | "browser binding does not match fixture manifest"
        | "interactive browser fixture does not match manifest" => Diagnostic::BindingMismatch,
        _ if error.contains("requires --origin") => Diagnostic::MissingOrigin,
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
        Disposition::Excluded(reason) => {
            result.verdict = None;
            result.diagnostic = Some(reason);
        }
        Disposition::NotRun => result.diagnostic = Some(Diagnostic::Cancelled),
    }
    result
}
