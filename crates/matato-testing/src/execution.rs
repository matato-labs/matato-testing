//! Selection and scheduling only. MAT-14 supplies provenance projection and
//! final report persistence; MAT-16/MAT-18 supply evidence-aware dispatch.

pub use crate::contract::{Bindings, Resolved, Selection, Selector};
use crate::{
    contract::{self, Cleanup, LoadedSuite, RuntimeProfile, Scenario, Status},
    runtime::{self, Runtime},
};
use std::{
    path::PathBuf,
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

    /// Dispatch once per eligible suite, in snapshot order. The caller opens
    /// evidence before scheduling and always finalizes it after scheduling,
    /// including invocation errors. Do not dispatch through the V1 observers
    /// until MAT-18 removes unsanitized stderr and supplies observation capture.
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
        if wildcard && !self.bindings.supplied(identity.kind) {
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
        if let Some(id) = &item.scenario {
            let found = match &mut suite {
                Resolved::Command(suite) => {
                    suite.suite.scenarios.retain(|scenario| &scenario.id == id);
                    !suite.suite.scenarios.is_empty()
                }
                Resolved::Http(suite, _) => {
                    suite.scenarios.retain(|scenario| &scenario.id == id);
                    !suite.scenarios.is_empty()
                }
            };
            if !found {
                return Ok(Disposition::Blocked(
                    "selected scenario no longer in manifest",
                ));
            }
        }
        if runtime::is_cancelled() {
            return Ok(Disposition::NotRun);
        }
        Ok(Disposition::Observed(dispatch(suite, &self.run_id)))
    }
}

/// Opaque until the adapter and shared evidence contracts land. Execution
/// never copies or renders recipe strings from the legacy result envelope.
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

pub struct CommandRun<T> {
    pub scenarios: Vec<(String, Disposition<T>)>,
    pub cleanup: Cleanup,
    pub preparation_failed: bool,
    pub cancelled: bool,
}

/// V1 lifecycle order. The replay closure projects actual observations at the
/// adapter boundary. MAT-18 must wire lifecycle evidence at prepare/finish.
pub fn run_command<T>(
    suite: &LoadedSuite,
    run_id: &str,
    mut replay: impl FnMut(&Scenario, &str, &str) -> Observed<T>,
) -> Observed<CommandRun<T>> {
    let target = match &suite.profile {
        RuntimeProfile::External { target, .. } | RuntimeProfile::Managed { target, .. } => target,
    };
    let mut runtime = Runtime::new(&suite.profile, run_id);
    let preparation_failed = runtime.prepare().is_err();
    let mut verdict = Status::Pass;
    let mut scenarios = Vec::with_capacity(suite.suite.scenarios.len());
    for scenario in &suite.suite.scenarios {
        let (status, disposition) = if preparation_failed || runtime::is_cancelled() {
            (Status::Blocked, Disposition::NotRun)
        } else {
            let observation = replay(scenario, target, run_id);
            (observation.verdict, Disposition::Observed(observation))
        };
        verdict = worst_status(verdict, status);
        scenarios.push((scenario.id.clone(), disposition));
    }
    let required = runtime.cleanup_required();
    let cleanup = match (runtime.finish(), required) {
        (Err(_), _) => Cleanup::Failed,
        (Ok(()), true) => Cleanup::Passed,
        (Ok(()), false) => Cleanup::NotRequired,
    };
    let cancelled = runtime::is_cancelled();
    if preparation_failed || cancelled || cleanup == Cleanup::Failed {
        verdict = Status::Blocked;
    }
    Observed {
        verdict,
        outcome: CommandRun {
            scenarios,
            cleanup,
            preparation_failed,
            cancelled,
        },
    }
}

fn worst_status(a: Status, b: Status) -> Status {
    if a.exit_code() >= b.exit_code() { a } else { b }
}
