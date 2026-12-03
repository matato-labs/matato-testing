//! Select saved work, dispatch deterministic adapters and finalize local reports.

use crate::{
    contract::{self, Cleanup, Status},
    evidence::{Diagnostic, Evidence, SafeLabel, SafeScenarioResult, SuiteOutcome},
    parallel,
    report::{self, BindingLabel, RunSummary, SuiteRow},
    runtime,
};
pub use crate::{
    contract::{Bindings, Resolved, Selection, Selector},
    parallel::RunMode,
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
        self.schedule(|selection, wildcard| {
            selection
                .iter()
                .map(|item| self.run_row(item, wildcard, false, &mut dispatch))
                .collect()
        })
    }

    fn execute_parallel(
        &self,
        evidence: &mut Evidence,
        progress: SuiteProgress<'_>,
    ) -> Result<Schedule<'_, (BindingLabel, SuiteOutcome)>, &'static str> {
        const SUITE_WORKERS: usize = 8;
        self.schedule(|selection, wildcard| {
            let mut rows = Vec::with_capacity(selection.len());
            for batch in selection.chunks(SUITE_WORKERS) {
                let results = parallel::map(batch, |item| {
                    let mut local = Evidence::transient(&self.run_id);
                    // Give each managed lifecycle a different ownership ID.
                    let runtime_id = contract::nonce()?;
                    let row = self.run_row(item, wildcard, true, |suite, _| {
                        dispatch(suite, &runtime_id, &mut local, progress)
                    })?;
                    Ok((row, local))
                });
                for (item, result) in batch.iter().zip(results) {
                    match result {
                        Ok(Ok((row, local))) => {
                            merge_evidence(evidence, local);
                            rows.push(row);
                        }
                        Ok(Err(error)) => return Err(error),
                        Err(_) => rows.push(Row {
                            selection: item,
                            disposition: Disposition::Blocked("cannot start suite worker"),
                            elapsed: None,
                        }),
                    }
                }
            }
            Ok(rows)
        })
    }

    fn schedule<'a, T>(
        &'a self,
        collect: impl FnOnce(&'a [Selection], bool) -> Result<Vec<Row<'a, T>>, &'static str>,
    ) -> Result<Schedule<'a, T>, &'static str> {
        let selection = self.selection.as_ref().map_err(|error| *error)?;
        let wildcard = matches!(self.selector, Selector::All);
        #[cfg(target_os = "linux")]
        runtime::install_ctrl_c_handler().map_err(|_| "cannot install cancellation handler")?;
        let start = Instant::now();
        let rows = collect(selection, wildcard)?;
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
        wildcard: bool,
        parallel: bool,
        dispatch: impl FnOnce(Resolved, &str) -> Observed<T>,
    ) -> Result<Row<'a, T>, &'static str> {
        let started = Instant::now();
        let disposition = self.run_selected(item, wildcard, parallel, dispatch)?;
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
        wildcard: bool,
        parallel: bool,
        dispatch: impl FnOnce(Resolved, &str) -> Observed<T>,
    ) -> Result<Disposition<T>, &'static str> {
        if runtime::is_cancelled() {
            return Ok(Disposition::NotRun);
        }
        let identity = match contract::saved_identity(&self.root, &item.suite) {
            Ok(identity) => identity,
            Err(error) => return Ok(Disposition::Blocked(error)),
        };
        if let Some(disposition) = self.selection_gate(identity, wildcard, parallel)? {
            return Ok(disposition);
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

    fn selection_gate<T>(
        &self,
        identity: contract::Identity,
        wildcard: bool,
        parallel: bool,
    ) -> Result<Option<Disposition<T>>, &'static str> {
        if identity.kind == contract::Kind::InteractiveBrowser {
            if wildcard {
                return Ok(Some(Disposition::Excluded(EXPLICIT_BROWSER)));
            }
            if parallel {
                return Ok(Some(Disposition::Blocked(
                    "interactive browser requires sequential mode",
                )));
            }
        }
        if wildcard && !identity.direct_http && !self.bindings.supplied(identity.kind) {
            let reason = match identity.kind {
                contract::Kind::Command => "excluded: command suite requires --profile",
                contract::Kind::Http => "excluded: HTTP suite requires --url",
                contract::Kind::Browser => "excluded: browser suite requires --url and --fixture",
                contract::Kind::InteractiveBrowser => unreachable!(),
            };
            return Ok(Some(Disposition::Excluded(reason)));
        }
        if !wildcard && self.bindings.unused(identity.kind) {
            return Err("unused binding option for selected suite");
        }
        Ok(None)
    }
}

const EXPLICIT_BROWSER: &str = "interactive browser requires explicit selection";

// Only normal replay uses parallel workers. Its evidence has no attachment storage.
fn merge_evidence(evidence: &mut Evidence, local: Evidence) {
    for step in local.steps {
        evidence.record(step);
    }
    evidence.omitted = evidence.omitted.saturating_add(local.omitted);
    if evidence.first_omitted_error.is_none() {
        evidence.first_omitted_error = local.first_omitted_error;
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
    run_with_mode(request, verbose, RunMode::Sequential)
}

pub fn run_with_mode(
    request: ExecuteRequest,
    verbose: bool,
    mode: RunMode,
) -> Result<Output, &'static str> {
    run_with_progress(request, verbose, mode, |_, _| {})
}

/// Report each scenario result with its suite ID as soon as the adapter has it. Parallel workers
/// may call `progress` concurrently; the final report stays in selection order.
pub fn run_with_progress(
    request: ExecuteRequest,
    verbose: bool,
    mode: RunMode,
    progress: impl Fn(&SafeLabel, &SafeScenarioResult) + Sync,
) -> Result<Output, &'static str> {
    let execution = Execution::open(request)?;
    run_report(
        &execution.root,
        &execution.run_id,
        execution.selector.label(),
        ReportKind::Latest { verbose },
        |run, evidence| {
            let schedule = match mode {
                RunMode::Sequential => {
                    execution.execute(|suite, run_id| dispatch(suite, run_id, evidence, &progress))
                }
                RunMode::Parallel => execution.execute_parallel(evidence, &progress),
            };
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
        ReportKind::Latest { .. } => Evidence::transient(run_id),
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
        "ambiguous scenario ID" | "ambiguous suite ID" => Diagnostic::AmbiguousSelector,
        "unknown suite or scenario ID" => Diagnostic::UnknownSelector,
        "cannot install cancellation handler" | "cannot start suite worker" => {
            Diagnostic::SupervisionFailed
        }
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
        | "browser binding does not match fixture manifest"
        | "interactive browser fixture does not match manifest" => Diagnostic::BindingMismatch,
        "interactive browser requires sequential mode" => Diagnostic::SequentialRequired,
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
            result.diagnostic = Some(if reason == EXPLICIT_BROWSER {
                Diagnostic::ExplicitSelectionRequired
            } else {
                Diagnostic::ExcludedNoBinding
            });
        }
        Disposition::NotRun => result.diagnostic = Some(Diagnostic::Cancelled),
    }
    result
}
