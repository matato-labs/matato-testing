//! Local execution reports and Git provenance.
//!
//! Legacy V1 helpers retain their original behavior, including unredacted output.
//! They are not part of `execute`. Git snapshots follow Git status, not a lock or
//! an attestation. Local report writes do not promise power-loss durability.

use crate::contract::{Cleanup, Revision, RunReport, ScenarioResult, Status, VERSION, validate_id};
use std::{
    collections::HashSet,
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Output as GitOutput},
};

/// Infrastructure errors take precedence over failed assertions.
pub fn aggregate(scenarios: &[ScenarioResult], runtime_error: Option<&str>) -> Status {
    if runtime_error.is_some()
        || scenarios
            .iter()
            .any(|result| result.status == Status::Blocked)
    {
        Status::Blocked
    } else if scenarios.iter().any(|result| result.status == Status::Fail) {
        Status::Fail
    } else {
        Status::Pass
    }
}

/// Validate a report independently of any current suite definition or Git state.
pub fn validate(report: &RunReport, suite_id: &str) -> Result<(), String> {
    if report.version != VERSION {
        return Err(format!("unsupported report version {}", report.version));
    }
    validate_id(&report.suite_id)?;
    validate_id(&report.profile_id)?;
    if report.suite_id != suite_id {
        return Err(format!("report suite ID must be {suite_id:?}"));
    }
    for revision in [&report.start_revision, &report.end_revision] {
        if !matches!(revision.commit.len(), 40 | 64)
            || !revision
                .commit
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        {
            return Err("revision commit must be a full Git object ID".into());
        }
        if revision.branch.as_ref().is_some_and(|name| name.is_empty()) {
            return Err("revision branch must not be empty".into());
        }
    }
    if report
        .runtime_error
        .as_ref()
        .is_some_and(|error| error.trim().is_empty())
    {
        return Err("runtime_error must not be blank".into());
    }
    if report.cleanup == Cleanup::Failed && report.runtime_error.is_none() {
        return Err("failed cleanup requires runtime_error".into());
    }
    if report.scenarios.is_empty() {
        return Err("report must contain scenario results".into());
    }
    let mut ids = HashSet::new();
    for result in &report.scenarios {
        let id = &result.scenario_id;
        validate_id(id)?;
        if !ids.insert(id) {
            return Err(format!("duplicate report scenario ID {id:?}"));
        }
        result.validate_for(id)?;
    }
    if report.status != aggregate(&report.scenarios, report.runtime_error.as_deref()) {
        return Err("report status does not match its aggregate verdict".into());
    }
    Ok(())
}

/// Exact JSON representation for latest.json and CLI stdout.
pub fn json(report: &RunReport) -> Result<String, String> {
    validate(report, &report.suite_id)?;
    serde_json::to_string_pretty(report)
        .map(|json| json + "\n")
        .map_err(|error| error.to_string())
}

/// Human-readable summary for stderr. Use JSON when consuming results in code.
pub fn terminal_summary(report: &RunReport) -> String {
    let mut counts = [0; 3];
    for result in &report.scenarios {
        counts[usize::from(result.status.exit_code())] += 1;
    }
    let [passed, failed, blocked] = counts;
    let mut lines = vec![format!(
        "{} @ {}: {:?} ({passed} passed, {failed} failed, {blocked} blocked); cleanup: {}",
        report.suite_id,
        report.start_revision.commit,
        report.status,
        match report.cleanup {
            Cleanup::NotRequired => "not required",
            Cleanup::Passed => "passed",
            Cleanup::Failed => "failed",
        }
    )];
    if let Some(error) = &report.runtime_error {
        lines.push(format!("  runtime: {error:?}"));
    }
    for result in report
        .scenarios
        .iter()
        .filter(|result| result.status != Status::Pass)
    {
        let mut line = format!("  {}: {:?}", result.scenario_id, result.status);
        for (label, value) in [
            ("step", &result.failing_step),
            ("expected", &result.expected),
            ("actual", &result.actual),
            ("detail", &result.detail),
        ] {
            if let Some(value) = value {
                line.push_str(&format!("; {label}={value:?}"));
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// Replace only the suite's fixed latest report path.
pub fn write_latest(root: &Path, report: &RunReport) -> Result<(), String> {
    let json = json(report)?;
    let dir = artifact_dir(root, &report.suite_id, true)?;
    write_atomic(&dir.join("latest.json"), json.as_bytes())
}

/// Read and validate the suite's fixed latest report path.
pub fn read_latest(root: &Path, suite_id: &str) -> Result<RunReport, String> {
    let path = artifact_dir(root, suite_id, false)?.join("latest.json");
    check_artifact(&path, false)?;
    let bytes = fs::read(&path).map_err(|error| path_error(&path, error))?;
    let report = serde_json::from_slice(&bytes).map_err(|error| path_error(&path, error))?;
    validate(&report, suite_id)?;
    Ok(report)
}

pub(crate) fn artifact_dir(root: &Path, suite_id: &str, create: bool) -> Result<PathBuf, String> {
    validate_id(suite_id)?;
    let mut path = root
        .canonicalize()
        .map_err(|error| path_error(root, error))?;
    for part in [".matato-testing", "results", suite_id] {
        path.push(part);
        check_directory(&path, create)?;
    }
    Ok(path)
}

pub(crate) fn check_directory(path: &Path, create: bool) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(format!(
            "{}: expected a real directory (no symlinks)",
            path.display()
        )),
        Err(error) if create && error.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|error| path_error(path, error))
        }
        Err(error) => Err(path_error(path, error)),
    }
}

fn check_artifact(path: &Path, allow_missing: bool) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(()),
        Ok(_) => Err(format!(
            "{}: expected a regular file (no symlinks)",
            path.display()
        )),
        Err(error) if allow_missing && error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(path_error(path, error)),
    }
}

/// Caller must first verify every parent directory under the canonical root.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    check_artifact(path, true)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    for attempt in 0..100 {
        let temp = path.with_extension(format!("tmp-{}-{attempt}", std::process::id()));
        let mut file = match options.open(&temp) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(path_error(&temp, error)),
        };
        let result = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        let result = result.and_then(|()| fs::rename(&temp, path));
        if let Err(error) = result {
            let message = path_error(path, error);
            return match fs::remove_file(&temp) {
                Ok(()) => Err(message),
                Err(error) => Err(format!(
                    "{message}; temporary file cleanup: {}",
                    path_error(&temp, error)
                )),
            };
        }
        return Ok(());
    }
    Err(format!(
        "{}: no available temporary file name",
        path.display()
    ))
}

/// Probe the explicit Git worktree root without caller Git environment overrides.
pub fn revision(root: &Path) -> Result<Revision, String> {
    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    if !git_text(&prefix)?.is_empty() {
        return Err(format!(
            "{}: expected the Git worktree root",
            root.display()
        ));
    }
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

fn path_error(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}

// The execute path uses only safe projections. It never uses the legacy report store.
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
    Artifact, Diagnostic, Evidence, MissingReason, Phase, SafeLabel, SafeRevision,
    SafeScenarioResult, SafeValue, StepEvidence, StepPayload, StepStatus, TEXT_LIMIT,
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
    Profile(SafeLabel),
    Http,
    BrowserFixture(SafeLabel),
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
    /// A runner error, such as missing end provenance, does not replace the verdict.
    pub runner_error: Option<Diagnostic>,
}

pub fn safe_revision(root: &Path) -> Result<SafeRevision, Diagnostic> {
    revision(root)
        .map(|rev| SafeRevision::from(&rev))
        .map_err(|_| Diagnostic::ProvenanceUnavailable)
}

/// Render before calling `finish`, so even a commit failure keeps the observed verdict and steps.
/// Pass `None` when evidence could not be opened.
pub fn terminal_run(run: &RunSummary, evidence: Option<&Evidence>) -> String {
    render(run, evidence, false)
}

/// Pass the result of `finish` (or the open error). Never look up a previous report.
pub fn terminal_report(result: Result<&Path, &ReportError>) -> String {
    match result {
        Ok(path) => {
            let path = format!("{path:?}");
            if path.len() > 4096 {
                "Report saved (display path truncated)\n".into()
            } else {
                format!("Report: {path}\n")
            }
        }
        Err(error) => format!("Report error: {error}; no fresh report path\n"),
    }
}

pub fn finish(evidence: Evidence, run: &RunSummary) -> Result<PathBuf, ReportError> {
    if evidence.run_id != run.run_id.as_str() {
        return Err(ReportError::RunMismatch);
    }
    let text = render(run, Some(&evidence), true);
    evidence.commit(&text)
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

fn step_line(step: &StepEvidence, evidence: &Evidence, markdown: bool, links: bool) -> String {
    let label = |value| display_label(value, markdown);
    let key = &step.key;
    let phase = match step.phase {
        Phase::Setup => "setup",
        Phase::Replay => "replay",
        Phase::Cleanup => "cleanup",
    };
    let mut line = format!(
        "Step {}/{}/{} ({phase}): {}",
        label(&key.suite_id),
        label(&key.scenario_id),
        label(&key.step_id),
        status(step.status)
    );
    if let Some(time) = step.elapsed {
        let _ = write!(line, "; {}", elapsed(Some(time)));
    }
    assertion(&mut line, step.detail, step.expected, step.actual);
    match &step.payload {
        StepPayload::None(reason) => {
            let _ = write!(line, "; evidence missing: {reason}");
        }
        StepPayload::RecipeReported => line.push_str("; recipe-reported (not observed directly)"),
        StepPayload::Command(cmd) => {
            let stdin = match cmd.stdin {
                crate::evidence::StdinMode::Closed => "closed",
            };
            let _ = write!(
                line,
                "; command spawned; args: {} (values redacted); stdin: {stdin}; stdout: {}; stderr: {}",
                cmd.argument_count, cmd.stdout, cmd.stderr
            );
            for (label, value) in [("exit code", cmd.exit_code), ("signal", cmd.signal)] {
                if let Some(value) = value {
                    let _ = write!(line, "; {label}: {value}");
                }
            }
            if cmd.recipe_assertions_verified {
                line.push_str("; recipe result envelope and exit agreement verified");
            }
        }
        StepPayload::Http { request, response } => {
            if let Some(req) = request {
                let _ = write!(
                    line,
                    "; request: {} (path masked, {} segments); body: {}",
                    req.method(),
                    req.masked_segments(),
                    req.body
                );
                headers(&mut line, req.headers);
            } else {
                line.push_str("; request unavailable");
            }
            if let Some(res) = response {
                let _ = write!(line, "; response: {}; body: {}", res.status, res.body);
                headers(&mut line, res.headers);
            } else {
                line.push_str("; response unavailable");
            }
        }
        StepPayload::Browser { action, screenshot } => {
            let _ = write!(line, "; browser: {action:?}; screenshot: ");
            match screenshot {
                Artifact::Missing(reason) => {
                    let _ = write!(line, "missing ({reason})");
                }
                Artifact::Link(link) => match evidence.link(key, link) {
                    Some(name) if markdown && links => {
                        let _ = write!(line, "[{name}]({name})");
                    }
                    Some(_) => line.push_str("captured locally"),
                    None => {
                        let _ = write!(line, "missing ({})", MissingReason::StorageUnavailable);
                    }
                },
            }
        }
    }
    line
}

fn headers(line: &mut String, headers: crate::evidence::SafeHeaders) {
    if headers.content_type_present {
        line.push_str("; Content-Type present");
    }
    if headers.content_length_present {
        line.push_str("; Content-Length present");
    }
}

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
        Some(BindingLabel::Profile(id)) => format!("profile {}", display_label(id, markdown)),
        Some(BindingLabel::Http) => "HTTP target".into(),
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
            return Some(diagnostic.to_string());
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
    run.diagnostic.map(|d| d.to_string())
}

struct Output {
    text: String,
    markdown: bool,
    omitted: usize,
}

impl Output {
    fn row(&mut self, line: &str) {
        let prefix = if self.markdown { "- " } else { "" };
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
    for suite in &run.suites {
        out.row(&suite_line(suite, markdown));
        for scenario in &suite.scenarios {
            out.row(&scenario_line(scenario, markdown));
        }
    }
    if let Some(evidence) = evidence {
        for step in &evidence.steps {
            out.row(&step_line(step, evidence, markdown, true));
        }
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
