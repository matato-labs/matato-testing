//! V1 run report validation, presentation, storage, and Git provenance.
//!
//! Integration (E): probe [`revision`] before recipes and again after cleanup.
//! Record one scenario result per selected scenario, in suite order. Copy only
//! the assertion details supplied by the recipe. Record `not_required` when no
//! managed stop was due, `passed` when the required stop succeeded, and `failed`
//! when it did not. Keep both preparation and stop diagnostics in `runtime_error`
//! when both fail, and include the phase in each diagnostic. A failed start still
//! requires a stop attempt; an external target must never be stopped. A no-op
//! `finish` is not proof that stop ran. Use lifecycle state to distinguish it
//! from successful managed cleanup.
//!
//! Compute `status` with [`aggregate`], persist with [`write_latest`], then emit
//! [`json`] on stdout and [`terminal_summary`] on stderr. Use
//! `Status::exit_code()` for the verdict (0 pass, 1 fail, 2 blocked). Preflight,
//! provenance, and report I/O errors are CLI errors (3), not assertion verdicts.
//! Ignore `.matato-testing/results/` in the consuming repo. [`read_latest`] and
//! [`validate`] enforce the V1 envelope, not publication eligibility.
//!
//! Evidence limits: recipes supply the assertions; `passed` cleanup means the
//! required stop command succeeded, not that resources were inspected. Git
//! probes record snapshots, not a lock or proof that files stayed unchanged in
//! between. `clean` follows Git status, which does not inspect ignored files or
//! files Git is told to omit. Artifacts are trusted local output, not attestations.
//! Atomic replacement protects readers from partial JSON; this does not promise
//! power-loss durability or protection from concurrent filesystem mutation. Do
//! not run multiple writers in one checkout. The report does not redact secrets.

use crate::contract::{Cleanup, Revision, RunReport, ScenarioResult, Status, VERSION, validate_id};
use std::{
    collections::HashSet,
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Output},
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

fn git(root: &Path, args: &[&str]) -> Result<Output, String> {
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

fn check_git(output: &Output) -> Result<(), String> {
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

fn git_text(output: &Output) -> Result<&str, String> {
    check_git(output)?;
    std::str::from_utf8(&output.stdout)
        .map(|text| text.trim_end_matches(['\r', '\n']))
        .map_err(|error| format!("Git returned non-UTF-8 provenance: {error}"))
}

fn path_error(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{}: {error}", path.display())
}
