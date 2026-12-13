//! Local execution reports and Git provenance.
//!
//! Git snapshots follow Git status, not a lock or an attestation.
//! Local report writes do not promise power-loss durability.

pub mod map;

use crate::contract::{Cleanup, Revision, Status};
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Output as GitOutput},
};

/// Probe Git metadata for a project directory without caller Git environment overrides.
pub fn revision(root: &Path) -> Result<Revision, String> {
    let commit = git_text(&git(root, &["rev-parse", "--verify", "HEAD"])?)?.to_owned();
    let branch = git(root, &["symbolic-ref", "--quiet", "HEAD"])?;
    let branch = if branch.status.code() == Some(1) {
        None
    } else {
        Some(
            git_text(&branch)?
                .strip_prefix("refs/heads/")
                .ok_or("Git HEAD does not name a local branch")?
                .to_owned(),
        )
    };
    let status = git(
        root,
        &[
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    check_git(&status)?;
    Ok(Revision {
        commit,
        branch,
        clean: status.stdout.is_empty(),
    })
}

fn git(root: &Path, args: &[&str]) -> Result<GitOutput, String> {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args);
    for (key, _) in env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_")) {
        command.env_remove(key);
    }
    command
        .output()
        .map_err(|error| format!("git {}: {}: {error}", args.join(" "), root.display()))
}

fn check_git(output: &GitOutput) -> Result<(), String> {
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Git probe failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn git_text(output: &GitOutput) -> Result<&str, String> {
    check_git(output)?;
    std::str::from_utf8(&output.stdout)
        .map(|text| text.trim_end_matches(['\r', '\n']))
        .map_err(|error| format!("Git returned non-UTF-8 provenance: {error}"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportError {
    RandomUnavailable,
    InvalidRunId,
    UnsafeDirectory,
    CreateRun,
    WriteReport,
    RunMismatch,
    UnsupportedPlatform,
}

impl std::fmt::Display for ReportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::RandomUnavailable => "secure run ID generation unavailable",
            Self::InvalidRunId => "invalid run ID",
            Self::UnsafeDirectory => "report directory is unavailable or unsafe",
            Self::CreateRun => "could not create a fresh private run directory",
            Self::WriteReport => "could not commit the local report",
            Self::RunMismatch => "report does not match the evidence run",
            Self::UnsupportedPlatform => "private report storage is unavailable on this platform",
        })
    }
}

impl std::error::Error for ReportError {}
use crate::evidence::{
    Diagnostic, Evidence, SafeLabel, SafeRevision, SafeScenarioResult, SafeValue, StepScope,
    StepStatus, TEXT_LIMIT,
};
use std::{fmt::Write as _, io::Read as _, time::Duration};

/// Generate the ID before opening evidence. On collision, never reuse the old directory.
pub fn new_run_id() -> Result<String, ReportError> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|_| ReportError::RandomUnavailable)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

#[derive(Clone, Debug)]
pub enum BindingLabel {
    Http,
    BrowserFixture(SafeLabel),
    BrowserOrigin,
}

#[derive(Clone, Debug)]
pub struct SuiteRow {
    pub id: SafeLabel,
    pub binding: Option<BindingLabel>,
    /// None for an excluded suite; a cancelled selected suite is blocked.
    pub verdict: Option<Status>,
    pub elapsed: Option<Duration>,
    pub diagnostic: Option<Diagnostic>,
    pub cleanup: Cleanup,
    pub scenarios: Vec<SafeScenarioResult>,
}

#[derive(Clone, Debug)]
pub struct RunSummary {
    pub run_id: SafeLabel,
    pub selector: SafeLabel,
    pub verdict: Status,
    pub elapsed: Duration,
    pub start_revision: Option<SafeRevision>,
    pub end_revision: Option<SafeRevision>,
    pub suites: Vec<SuiteRow>,
    pub diagnostic: Option<Diagnostic>,
    /// A runner error does not replace the observed verdict.
    pub runner_error: Option<Diagnostic>,
}

pub fn safe_revision(root: &Path) -> Result<SafeRevision, Diagnostic> {
    revision(root)
        .map(|rev| SafeRevision::from(&rev))
        .map_err(|_| Diagnostic::ProvenanceUnavailable)
}

/// Render the verbose trace before `finish`, so a commit failure does not hide observed steps.
pub fn terminal_run(run: &RunSummary, evidence: Option<&Evidence>) -> String {
    render(run, evidence, false)
}

/// Pass the result of `finish` (or the open error). Never look up a previous report.
pub fn terminal_report(result: Result<&Path, &ReportError>) -> String {
    terminal_path("Report", result)
}

pub(crate) fn terminal_path(label: &str, result: Result<&Path, &ReportError>) -> String {
    match result {
        Ok(path) => {
            let path = format!("{path:?}");
            if path.len() > 4096 {
                format!("{label} saved (display path truncated)\n")
            } else {
                format!("{label}: {path}\n")
            }
        }
        Err(error) => format!("{label} error: {error}; no fresh report path\n"),
    }
}

pub fn finish(evidence: Evidence, run: &RunSummary) -> Result<PathBuf, ReportError> {
    if evidence.run_id != run.run_id.as_str() {
        return Err(ReportError::RunMismatch);
    }
    let text = render(run, Some(&evidence), true);
    evidence.commit(&text)
}

pub(crate) fn finish_latest(
    root: &Path,
    run: &RunSummary,
    evidence: &Evidence,
) -> Result<PathBuf, ReportError> {
    use serde_json::json;

    let revision = |value: &SafeRevision| {
        json!({
            "commit": value.commit(), "branch": value.branch.as_ref().map(SafeLabel::as_str), "clean": value.clean,
        })
    };
    let mut traces = map::traces(evidence);
    let suites: Vec<_> = run
        .suites
        .iter()
        .map(|suite| {
            let mut steps = traces.remove(suite.id.as_str()).unwrap_or_default();
            let scenarios: Vec<_> = suite
                .scenarios
                .iter()
                .map(|scenario| {
                    json!({
                        "id": scenario.id.as_str(),
                        "status": status(scenario.status),
                        "duration_ms": scenario.elapsed.map(|d| d.as_millis()),
                        "steps": steps.remove(&Some(scenario.id.as_str())).unwrap_or_default(),
                        "expected": scenario.expected.map(|v| v.to_string()),
                        "actual": scenario.actual.map(|v| v.to_string()),
                        "failing_step": scenario.failing_step.as_ref().map(SafeLabel::as_str),
                        "detail": scenario.detail.map(|detail| detail.to_string()),
                    })
                })
                .collect();
            json!({
                "id": suite.id.as_str(),
                "status": suite.verdict.map_or("excluded", |verdict| status(verdict.into())),
                "cleanup": suite.cleanup,
                "duration_ms": suite.elapsed.map(|d| d.as_millis()),
                "suite_steps": steps.into_values().flatten().collect::<Vec<_>>(),
                "diagnostic": suite.diagnostic.map(|diagnostic| diagnostic.to_string()),
                "scenarios": scenarios,
            })
        })
        .collect();
    let snapshot = json!({
        "version": 1,
        "omitted_steps": evidence.omitted,
        "run_id": run.run_id.as_str(),
        "selector": run.selector.as_str(),
        "status": status(run.verdict.into()),
        "duration_ms": run.elapsed.as_millis() as u64,
        "start_revision": run.start_revision.as_ref().map(revision),
        "end_revision": run.end_revision.as_ref().map(revision),
        "runner_error": run.runner_error.map(|error| error.to_string()),
        "first_issue": first_error(run, Some(evidence), false),
        "suites": suites,
    });
    let bytes = serde_json::to_vec_pretty(&snapshot).map_err(|_| ReportError::WriteReport)?;
    crate::evidence::replace_latest(root, run.run_id.as_str(), &bytes)
}

fn status(status: StepStatus) -> &'static str {
    match status {
        StepStatus::Pass => "pass",
        StepStatus::Fail => "fail",
        StepStatus::Blocked => "blocked",
        StepStatus::NotRun => "not_run",
    }
}

fn elapsed(value: Option<Duration>) -> String {
    value.map_or_else(
        || "unavailable".into(),
        |time| format!("{} ms", time.as_millis()),
    )
}

fn assertion(
    line: &mut String,
    detail: Option<SafeValue>,
    expected: Option<SafeValue>,
    actual: Option<SafeValue>,
) {
    for (key, value) in [
        ("detail", detail),
        ("expected", expected),
        ("actual", actual),
    ] {
        if let Some(value) = value {
            let _ = write!(line, "; {key}: {value}");
        }
    }
}

mod details;
mod overview;
mod step;
pub use overview::{terminal_overview, terminal_progress};
use step::step_line;

fn display_label(label: &SafeLabel, markdown: bool) -> String {
    // SafeLabel allows only ASCII ID characters or the wildcard selector.
    if markdown {
        label.as_str().replace('_', "\\_").replace('*', "\\*")
    } else {
        label.as_str().into()
    }
}

fn scenario_line(scenario: &SafeScenarioResult, markdown: bool) -> String {
    let mut line = format!(
        "Scenario {}: {}",
        display_label(&scenario.id, markdown),
        status(scenario.status)
    );
    if let Some(time) = scenario.elapsed {
        let _ = write!(line, "; {}", elapsed(Some(time)));
    }
    if let Some(step) = &scenario.failing_step {
        let _ = write!(line, "; failing step: {}", display_label(step, markdown));
    }
    assertion(
        &mut line,
        scenario.detail,
        scenario.expected,
        scenario.actual,
    );
    line
}

fn suite_line(suite: &SuiteRow, markdown: bool) -> String {
    let verdict = suite
        .verdict
        .map_or("excluded", |value| status(value.into()));
    let binding = match &suite.binding {
        Some(BindingLabel::Http) => "HTTP target".into(),
        Some(BindingLabel::BrowserOrigin) => "runtime browser origin".into(),
        Some(BindingLabel::BrowserFixture(id)) => {
            format!("browser fixture {}", display_label(id, markdown))
        }
        None => "unavailable".into(),
    };
    let mut line = format!(
        "Suite {}: {verdict}; binding: {binding}; duration: {}; cleanup: {:?}",
        display_label(&suite.id, markdown),
        elapsed(suite.elapsed),
        suite.cleanup
    );
    if let Some(diagnostic) = suite.diagnostic {
        let _ = write!(line, "; {diagnostic}");
    }
    line
}

fn first_error(run: &RunSummary, evidence: Option<&Evidence>, markdown: bool) -> Option<String> {
    for suite in &run.suites {
        if let Some(scenario) = suite
            .scenarios
            .iter()
            .find(|s| matches!(s.status, StepStatus::Fail | StepStatus::Blocked))
        {
            return Some(scenario_line(scenario, markdown));
        }
        if let (Some(Status::Fail | Status::Blocked), Some(diagnostic)) =
            (suite.verdict, suite.diagnostic)
        {
            if diagnostic == Diagnostic::MissingOrigin {
                return Some(format!(
                    "{}: {diagnostic}",
                    display_label(&suite.id, markdown)
                ));
            }
            return Some(
                authentication_issue(suite, evidence, markdown)
                    .unwrap_or_else(|| diagnostic.to_string()),
            );
        }
    }
    if let Some(evidence) = evidence
        && let Some(step) = evidence
            .steps
            .iter()
            .chain(&evidence.first_omitted_error)
            .find(|s| matches!(s.status, StepStatus::Fail | StepStatus::Blocked))
    {
        return Some(step_line(step, evidence, markdown, false));
    }
    if run.diagnostic == Some(Diagnostic::NoEligibleSuites)
        && let Some(suite) = run.suites.iter().find(|suite| suite.diagnostic.is_some())
    {
        return Some(format!(
            "no eligible suites; {}: {}",
            display_label(&suite.id, markdown),
            suite.diagnostic?
        ));
    }
    run.diagnostic.map(|d| d.to_string())
}

fn authentication_issue(
    suite: &SuiteRow,
    evidence: Option<&Evidence>,
    markdown: bool,
) -> Option<String> {
    let evidence = evidence?;
    let step = evidence
        .steps
        .iter()
        .chain(&evidence.first_omitted_error)
        .find(|step| {
            step.key.suite_id == suite.id
                && matches!(step.key.scope, StepScope::Authentication(_))
                && step.status == StepStatus::Blocked
        })?;
    Some(step_line(step, evidence, markdown, false))
}

struct Output {
    text: String,
    markdown: bool,
    omitted: usize,
}

impl Output {
    fn row(&mut self, line: &str) {
        self.append(if self.markdown { "- " } else { "" }, line);
    }

    fn raw(&mut self, line: &str) {
        self.append("", line);
    }

    fn append(&mut self, prefix: &str, line: &str) {
        if self.omitted > 0 || self.text.len() + prefix.len() + line.len() + 1 > TEXT_LIMIT - 256 {
            self.omitted = self.omitted.saturating_add(1);
            return;
        }
        let _ = writeln!(self.text, "{prefix}{line}");
    }
}

fn render(run: &RunSummary, evidence: Option<&Evidence>, markdown: bool) -> String {
    let title = if markdown {
        "# Execution report (version 1)\n\n"
    } else {
        ""
    };
    let mut out = Output {
        text: title.into(),
        markdown,
        omitted: 0,
    };
    let label = |value| display_label(value, markdown);
    out.row(&format!(
        "Run {}: {}; selector: {}; duration: {}",
        label(&run.run_id),
        status(run.verdict.into()),
        label(&run.selector),
        elapsed(Some(run.elapsed))
    ));
    if let Some(error) = run.runner_error {
        out.row(&format!("Runner error: {error}"));
    }
    if let Some(error) = first_error(run, evidence, markdown) {
        out.row(&format!("First issue: {error}"));
    }
    if let Some(diagnostic) = run.diagnostic {
        out.row(&format!("Run diagnostic: {diagnostic}"));
    }
    if markdown {
        overview::markdown(&mut out, run);
        out.raw("\n## Git provenance\n");
    }
    for (when, rev) in [("Start", &run.start_revision), ("End", &run.end_revision)] {
        out.row(&match rev {
            Some(rev) => format!(
                "{when} Git: {}; branch: {}; {}",
                rev.commit().unwrap_or("unavailable"),
                rev.branch.as_ref().map_or_else(|| "detached".into(), label),
                if rev.clean { "clean" } else { "dirty" }
            ),
            None => format!("{when} Git: unavailable"),
        });
    }
    if markdown {
        details::markdown(&mut out, run, evidence);
    } else {
        trace(&mut out, run, evidence);
    }
    let steps = evidence.map_or(0, |e| e.omitted);
    if steps > 0 || out.omitted > 0 {
        let _ = writeln!(
            out.text,
            "\nTruncated: {steps} step records omitted at capture; {} rows omitted at render.",
            out.omitted
        );
    }
    out.text
}

fn trace(out: &mut Output, run: &RunSummary, evidence: Option<&Evidence>) {
    for suite in &run.suites {
        out.row(&suite_line(suite, false));
        for scenario in &suite.scenarios {
            out.row(&scenario_line(scenario, false));
        }
    }
    if let Some(evidence) = evidence {
        for step in &evidence.steps {
            out.row(&step_line(step, evidence, false, true));
        }
    }
}
