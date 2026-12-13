//! Standalone HTML view of current declarations and one saved run. Never replays a suite.
mod graph;
mod legacy;
#[cfg(all(test, target_os = "linux"))]
mod tests;
mod trace;
use trace::Step;
pub(super) use trace::traces;
mod view;

use crate::{
    contract::{self, Selector},
    evidence,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pass,
    Fail,
    Blocked,
    Excluded,
    NotRun,
    Skipped,
    #[serde(skip)]
    NoRun,
    #[serde(skip)]
    NoEvidence,
}
impl From<evidence::StepStatus> for Status {
    fn from(value: evidence::StepStatus) -> Self {
        match value {
            evidence::StepStatus::Pass => Self::Pass,
            evidence::StepStatus::Fail => Self::Fail,
            evidence::StepStatus::Blocked => Self::Blocked,
            evidence::StepStatus::NotRun => Self::NotRun,
        }
    }
}
impl Status {
    fn label(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Pass => ("pass", "✓", "Passed"),
            Self::Fail => ("fail", "×", "Failed"),
            Self::Blocked => ("blocked", "!", "Blocked"),
            Self::Excluded => ("excluded", "−", "Excluded"),
            Self::Skipped => ("skipped", "−", "Skipped"),
            Self::NotRun => ("not_run", "○", "Not run"),
            Self::NoRun => ("no_run", "○", "No run yet"),
            Self::NoEvidence => ("no_evidence", "?", "No evidence"),
        }
    }
}
#[derive(Deserialize)]
struct Row {
    id: String,
    status: Status,
    failing_step: Option<String>,
    detail: Option<String>,
    expected: Option<String>,
    actual: Option<String>,
    duration_ms: Option<u64>,
    steps: Option<Vec<Step>>,
    #[serde(skip)]
    legacy: bool,
}
#[derive(Deserialize)]
struct SuiteResult {
    id: String,
    status: Status,
    scenarios: Vec<Row>,
    duration_ms: Option<u64>,
    cleanup: Option<String>,
    #[serde(default)]
    suite_steps: Vec<Step>,
    diagnostic: Option<String>,
}
#[derive(Deserialize)]
struct Run {
    version: u32,
    run_id: String,
    selector: String,
    status: Status,
    runner_error: Option<String>,
    duration_ms: Option<u64>,
    first_issue: Option<String>,
    omitted_steps: Option<usize>,
    suites: Vec<SuiteResult>,
}
#[derive(Deserialize)]
struct Scenario {
    id: String,
    #[serde(default)]
    steps: Vec<Value>,
    cleanup: Option<Value>,
}
struct Case {
    id: String,
    declaration: Option<Scenario>,
    result: Option<Row>,
    status: Status,
}
struct Suite {
    id: String,
    status: Status,
    cases: Vec<Case>,
    duration_ms: Option<u64>,
    cleanup: Option<String>,
    suite_steps: Vec<Step>,
    diagnostic: Option<String>,
}
type Error = &'static str;

fn snapshot(root: &Path) -> Result<Option<Run>, Error> {
    let path = match contract::real_path(root, ".matato-testing/results/latest.json", false) {
        Ok(path) => path,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("cannot read latest run snapshot"),
    };
    let bytes = fs::read(path).map_err(|_| "cannot read latest run snapshot")?;
    let mut run: Run = serde_json::from_slice(&bytes).map_err(|_| "invalid latest run snapshot")?;
    if run.version != 1 || !contract::is_hex_id(&run.run_id, 32) {
        return Err("unsupported latest run snapshot");
    }
    if run.omitted_steps.is_none() {
        legacy::recover(root, &mut run);
    }
    Ok(Some(run))
}
fn unique<T>(items: Vec<T>, key: impl Fn(&T) -> &str) -> Result<BTreeMap<String, T>, Error> {
    let mut result = BTreeMap::new();
    for item in items {
        if result.insert(key(&item).to_owned(), item).is_some() {
            return Err("duplicate suite or scenario ID in report input");
        }
    }
    Ok(result)
}
fn declarations(root: &Path, id: &str) -> Result<BTreeMap<String, Scenario>, Error> {
    let mut items = Vec::new();
    for value in contract::review::declared_paths(root, id)? {
        let case: Scenario =
            serde_json::from_value(value).map_err(|_| "invalid scenario declaration")?;
        contract::validate_id(&case.id).map_err(|_| "invalid scenario ID")?;
        for step in case.steps.iter().chain(case.cleanup.iter()) {
            contract::validate_id(step["id"].as_str().ok_or("missing step ID")?)
                .map_err(|_| "invalid step ID")?;
        }
        items.push(case);
    }
    unique(items, |c| &c.id)
}
fn join(
    id: String,
    cases: BTreeMap<String, Scenario>,
    saved: Option<SuiteResult>,
    selector: Option<&str>,
) -> Result<Suite, Error> {
    let fallback = match selector {
        None => Status::NoRun,
        Some(s) if s == "--all" || s == id || cases.contains_key(s) => Status::NoEvidence,
        _ => Status::NotRun,
    };
    let status = saved.as_ref().map_or(fallback, |s| s.status);
    let (rows, diagnostic, duration_ms, cleanup, suite_steps) = saved
        .map(|s| {
            (
                s.scenarios,
                s.diagnostic,
                s.duration_ms,
                s.cleanup,
                s.suite_steps,
            )
        })
        .unwrap_or_default();
    let mut rows = unique(rows, |r| &r.id)?;
    let mut paths = Vec::new();
    for (key, decl) in cases {
        let expected = match selector {
            None => Status::NoRun,
            Some(s) if status != Status::Excluded && (s == "--all" || s == id || s == key) => {
                Status::NoEvidence
            }
            _ => Status::NotRun,
        };
        let result = rows.remove(&key);
        paths.push(Case {
            id: key,
            status: result.as_ref().map_or(expected, |r| r.status),
            result,
            declaration: Some(decl),
        });
    }
    paths.extend(rows.into_iter().map(|(id, r)| Case {
        id,
        status: r.status,
        result: Some(r),
        declaration: None,
    }));
    Ok(Suite {
        id,
        status,
        cases: paths,
        duration_ms,
        cleanup,
        suite_steps,
        diagnostic,
    })
}

pub fn generate(root: &Path) -> Result<PathBuf, Error> {
    let root = contract::project_root(root)?;
    let mut run = snapshot(&root)?;
    let mut results = unique(
        run.as_mut()
            .map(|r| std::mem::take(&mut r.suites))
            .unwrap_or_default(),
        |s| &s.id,
    )?;
    let selector = run.as_ref().map(|r| r.selector.as_str());
    let mut suites = Vec::new();
    for item in contract::lookup(&root, &Selector::All)? {
        let decl = declarations(&root, &item.suite)?;
        let saved = results.remove(&item.suite);
        suites.push(join(item.suite, decl, saved, selector)?);
    }
    for (id, saved) in results {
        suites.push(join(id, BTreeMap::new(), Some(saved), selector)?);
    }
    suites.sort_by_key(|s| match s.status {
        Status::Fail => 0,
        Status::Blocked => 1,
        Status::NoEvidence => 2,
        _ => 3,
    });
    let html = view::render(&root, &suites, run.as_ref());
    evidence::replace_run_map(&root, html.as_bytes()).map_err(|_| "could not save suite run map")
}
