use super::{
    ExecuteRequest, Execution, Output, Resolved, dispatch, exit_code, observe, observe_candidate,
    safe_diagnostic, suite_row,
};
use crate::{
    baseline::Candidate,
    contract::{self, Status},
    evidence::{Diagnostic, Evidence, SafeLabel},
    report::{self, RunSummary},
    status::{Bindings, Current, SelectedScenarios, Store},
};
use std::{fmt::Write as _, path::Path};

pub fn run_with_terminal(request: ExecuteRequest, verbose: bool) -> Result<Output, &'static str> {
    let execution = Execution::open(request)?;
    let root = &execution.root;
    let (store, mut current) = open_status(root)?;
    let mut evidence = Evidence::transient(&execution.run_id);
    let mut bindings = Bindings::new();
    let mut selected = SelectedScenarios::new();
    let run = observe(
        root,
        &execution.run_id,
        execution.selector.label(),
        &mut evidence,
        |run, evidence| {
            let schedule = execution.execute_identified(|suite, manifest, run_id| {
                if let (Resolved::Http(suite, target), Some(manifest)) = (&suite, manifest) {
                    bindings.insert(
                        suite.id.clone(),
                        (manifest, contract::sha256(target.as_str().as_bytes())),
                    );
                }
                dispatch(suite, run_id, evidence)
            });
            match schedule {
                Ok(schedule) => {
                    run.verdict = schedule.verdict;
                    run.diagnostic = schedule.diagnostic.map(safe_diagnostic);
                    run.suites = schedule
                        .rows
                        .into_iter()
                        .map(|row| {
                            if let Some(id) = &row.selection.scenario {
                                selected.insert(row.selection.suite.clone(), id.clone());
                            }
                            suite_row(row)
                        })
                        .collect();
                }
                Err(error) => run.runner_error = Some(safe_diagnostic(error)),
            }
        },
    );
    if run.runner_error.is_some() || !stable_revision(&run) {
        bindings.clear();
    }
    current.update(root, &run, &bindings, &selected);
    Ok(output(&store, &current, &run, &evidence, verbose))
}

/// Run only the staged bytes approved for their built-in target, not a saved suite or override.
pub fn run_approved(
    root: &Path,
    id: &str,
    digest: &str,
    verbose: bool,
) -> Result<Output, &'static str> {
    if !cfg!(target_os = "linux") {
        return Err("baseline publication requires Linux");
    }
    let root = contract::git_root(root)?;
    let (store, mut current) = open_status(&root)?;
    let (candidate, suite) = Candidate::open(&root, id, digest)?;
    let run_id = contract::nonce()?;
    let mut evidence = Evidence::transient(&run_id);
    let mut run = observe(&root, &run_id, id, &mut evidence, |run, evidence| {
        observe_candidate(run, evidence, &run_id, Ok(suite), || {
            candidate.current(&root, id)
        });
    });
    let mut published = false;
    if run.verdict == Status::Pass && run.runner_error.is_none() {
        if !stable_revision(&run) {
            run.verdict = Status::Blocked;
            run.diagnostic = Some(Diagnostic::RevisionChanged);
        } else if let (Some(row), Some(revision)) = (run.suites.first(), &run.start_revision) {
            published = store
                .visible()
                .and_then(|()| candidate.publish(store.path(), &root, row, &run_id, revision))
                .is_ok();
        }
    }
    if published {
        let bindings = Bindings::from([(id.into(), (digest.into(), candidate.binding))]);
        current.update(&root, &run, &bindings, &SelectedScenarios::new());
    }
    let publish_failed = !published && run.verdict == Status::Pass && run.runner_error.is_none();
    if publish_failed {
        run.runner_error = Some(Diagnostic::BaselineWriteFailed);
    }
    current.record_candidate(&root, id, &run);
    let mut out = output(&store, &current, &run, &evidence, verbose);
    if published {
        let _ = writeln!(out.summary, "Baseline saved for {id}");
    }
    Ok(out)
}

fn stable_revision(run: &RunSummary) -> bool {
    if let (Some(start), Some(end)) = (&run.start_revision, &run.end_revision) {
        start.commit().is_some() && start.commit() == end.commit() && start.clean == end.clean
    } else {
        false
    }
}

fn open_status(root: &Path) -> Result<(Store, Current), &'static str> {
    let store = Store::open(root)
        .map_err(|_| "could not open local status storage; no replay attempted")?;
    let current = store
        .load()
        .map_err(|_| "could not read local status; no replay attempted")?;
    Ok((store, current))
}

fn output(
    store: &Store,
    current: &Current,
    run: &RunSummary,
    evidence: &Evidence,
    verbose: bool,
) -> Output {
    let mut summary = if verbose {
        report::terminal_run(run, Some(evidence))
    } else {
        report::terminal_overview(run, Some(evidence))
    };
    let saved = store.save(current, run.run_id.as_str()).is_ok();
    if saved {
        let mut regressions = current.regressions();
        for (suite, scenario) in regressions.by_ref().take(100) {
            let suite = SafeLabel::id(suite);
            let scenario = SafeLabel::id(scenario);
            let _ = writeln!(
                summary,
                "Regression: {}/{}",
                suite.as_str(),
                scenario.as_str()
            );
        }
        if regressions.next().is_some() {
            let _ = writeln!(summary, "More regressions in the status file.");
        }
    }
    Output {
        code: exit_code(run, !saved),
        summary,
        report: if saved {
            format!("Status: {}\n", crate::status::STATUS_FILE)
        } else {
            "Status error: could not save current results\n".into()
        },
    }
}
