//! Explicit baseline publication. Use [`revision`] before running commands and
//! after cleanup so the report records the same input policy used at publication.
//!
//! shortcut: V1 has unsigned local reports and endpoint snapshots, not attestation.
//! A fully consistent forged report (or older writer claiming clean snapshots) can
//! pass; transient changes restored between snapshots are invisible. Revisit the
//! evidence format if publication needs a trusted producer or immutable inputs.
//! Opaque recipes can read files outside the declared harness inputs, inherit
//! environment, and contact other processes. This is not a dependency audit.

use crate::{
    contract::{self, Cleanup, Project, Revision, RunReport, RuntimeProfile, Status, Suite},
    report,
};
use std::{collections::HashMap, env, fs, path::Path, process::Command};

const PROJECT: &str = ".matato-testing/project.json";

/// Capture Git provenance and check the selected suite's declared inputs.
/// Dirty checkouts may still run, but do not qualify for publication.
pub fn revision(root: &Path, suite_id: &str, profile_id: &str) -> Result<Revision, String> {
    contract::validate_id(suite_id)?;
    contract::validate_id(profile_id)?;
    let mut revision = report::revision(root)?;
    if revision.clean {
        let root = root.canonicalize().map_err(|error| error.to_string())?;
        revision.clean = committed_inputs(&root, suite_id, profile_id, &revision.commit)?;
    }
    Ok(revision)
}

fn committed_inputs(
    root: &Path,
    suite_id: &str,
    profile_id: &str,
    commit: &str,
) -> Result<bool, String> {
    let directory = format!(".matato-testing/suites/{suite_id}");
    let suite = format!("{directory}/suite.json");
    let plan = format!("{directory}/plan.md");
    // No exclude rules: Git-ignored files are still inputs inside this namespace.
    if !git(
        root,
        &["ls-files", "--others", "-z", "--", PROJECT, &directory],
    )?
    .is_empty()
        || git(root, &["ls-files", "-v", "-z"])?
            .split(|byte| *byte == 0)
            .any(|entry| {
                entry
                    .first()
                    .is_some_and(|tag| *tag == b'S' || tag.is_ascii_lowercase())
            })
    {
        return Ok(false);
    }
    let tree = git(root, &["ls-tree", "-r", "-t", "-z", commit])?;
    let entries: HashMap<_, _> = tree
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let tab = entry.iter().position(|byte| *byte == b'\t')?;
            Some((&entry[tab + 1..], &entry[..tab]))
        })
        .collect();
    let prefix = format!("{directory}/");
    for (path, entry) in &entries {
        if (*path == PROJECT.as_bytes() || path.starts_with(prefix.as_bytes()))
            && !entry.starts_with(b"040000 tree ")
            && !matches_file(root, path, entry)?
        {
            return Ok(false);
        }
    }
    if [PROJECT, &suite, &plan].iter().any(|path| {
        entries
            .get(path.as_bytes())
            .is_none_or(|entry| !entry.starts_with(b"100"))
    }) {
        return Ok(false);
    }
    check_commands(root, &entries, &suite, profile_id)
}

fn check_commands(
    root: &Path,
    entries: &HashMap<&[u8], &[u8]>,
    suite: &str,
    profile_id: &str,
) -> Result<bool, String> {
    // Use the wire paths, not the loader's canonical paths: an ignored symlink
    // that points to a committed executable is not a committed entry point.
    let Some(project): Option<Project> = read_config(root, PROJECT) else {
        return Ok(false);
    };
    let Some(suite): Option<Suite> = read_config(root, suite) else {
        return Ok(false);
    };
    let Some(profile) = project
        .profiles
        .iter()
        .find(|profile| profile.id == profile_id)
    else {
        return Ok(false);
    };
    let lifecycle = match &profile.runtime {
        RuntimeProfile::Managed {
            start,
            readiness,
            stop,
            ..
        } => [Some(start), Some(readiness), Some(stop)],
        RuntimeProfile::External { readiness, .. } => [None, Some(readiness), None],
    };
    for command in lifecycle
        .into_iter()
        .flatten()
        .chain(suite.scenarios.iter().map(|scenario| &scenario.replay))
    {
        let Some(program) = command.program.to_str() else {
            return Ok(false);
        };
        let Some(entry) = entries.get(program.as_bytes()) else {
            return Ok(false);
        };
        if (cfg!(unix) && !entry.starts_with(b"100755"))
            || !matches_file(root, program.as_bytes(), entry)?
        {
            return Ok(false);
        }
        if command.cwd != Path::new(".")
            && !command.cwd.to_str().is_some_and(|cwd| {
                let path = root.join(cwd);
                entries
                    .get(cwd.as_bytes())
                    .is_some_and(|entry| entry.starts_with(b"040000 tree "))
                    && path.is_dir()
                    && path.canonicalize().is_ok_and(|resolved| resolved == path)
            })
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn read_config<T: serde::de::DeserializeOwned>(root: &Path, path: &str) -> Option<T> {
    serde_json::from_slice(&fs::read(root.join(path)).ok()?).ok()
}

fn matches_file(root: &Path, path: &[u8], entry: &[u8]) -> Result<bool, String> {
    let Some(oid) = entry
        .strip_prefix(b"100644 blob ")
        .or_else(|| entry.strip_prefix(b"100755 blob "))
    else {
        return Ok(false);
    };
    let Ok(path) = str::from_utf8(path) else {
        return Ok(false);
    };
    let file = root.join(path);
    if !file.canonicalize().is_ok_and(|resolved| resolved == file) {
        return Ok(false);
    }
    let Ok(metadata) = fs::symlink_metadata(&file) else {
        return Ok(false);
    };
    if !metadata.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (metadata.permissions().mode() & 0o111 != 0) != entry.starts_with(b"100755") {
            return Ok(false);
        }
    }
    // Compare raw bytes, even when local Git filters would report a clean file.
    let hash = git(root, &["hash-object", "--no-filters", "--", path])?;
    Ok(hash.strip_suffix(b"\n") == Some(oid))
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command
        .current_dir(root)
        .args([
            "--no-replace-objects",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args);
    for (key, _) in env::vars_os().filter(|(key, _)| key.to_string_lossy().starts_with("GIT_")) {
        command.env_remove(key);
    }
    let output = command
        .output()
        .map_err(|error| format!("git {}: {error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

/// Atomically replace only this suite's baseline, using its fixed latest report.
pub fn publish_baseline(root: &Path, suite_id: &str) -> Result<(), String> {
    let run = report::read_latest(root, suite_id)?;
    if run.target_url.is_some() {
        return Err("URL runs are not eligible for baseline publication".into());
    }
    if !clean_main(&run.start_revision) || run.start_revision != run.end_revision {
        return Err("recorded revisions must match on clean main".into());
    }
    let selected = contract::load(root, suite_id, &run.profile_id)?;
    if run
        .scenarios
        .iter()
        .map(|result| &result.scenario_id)
        .ne(selected.suite.scenarios.iter().map(|scenario| &scenario.id))
    {
        return Err("report scenario IDs and order must match the suite".into());
    }
    validate_cleanup(&run, &selected.profile)?;
    let current = revision(&selected.root, suite_id, &run.profile_id)?;
    if current != run.start_revision {
        return Err("current revision must match the recorded clean main revision (including committed harness inputs)".into());
    }
    let json = report::json(&run)?;
    let dir = report::artifact_dir(&selected.root, suite_id, false)?.join("baseline");
    report::check_directory(&dir, true)?;
    report::write_atomic(&dir.join("main.json"), json.as_bytes())
}

fn validate_cleanup(run: &RunReport, profile: &RuntimeProfile) -> Result<(), String> {
    let valid = match profile {
        RuntimeProfile::External { .. } => run.cleanup == Cleanup::NotRequired,
        RuntimeProfile::Managed { .. } => matches!(run.cleanup, Cleanup::Passed | Cleanup::Failed),
    };
    if !valid {
        return Err("report cleanup state does not match the selected profile".into());
    }
    if run.runtime_error.is_some()
        && run.cleanup != Cleanup::Failed
        && run
            .scenarios
            .iter()
            .any(|scenario| scenario.status != Status::Blocked)
    {
        return Err("report runtime preparation error requires all scenarios to be blocked".into());
    }
    Ok(())
}

fn clean_main(revision: &Revision) -> bool {
    revision.clean && revision.branch.as_deref() == Some("main")
}

/// `None` means unknown; `Some(true)` means a prior pass became a failure.
/// Only compare assertions at the same clean, stable commit and profile.
pub fn is_regression(baseline: &RunReport, current: &RunReport, scenario_id: &str) -> Option<bool> {
    if report::validate(baseline, &current.suite_id).is_err()
        || report::validate(current, &current.suite_id).is_err()
        || baseline.profile_id != current.profile_id
        || !clean_main(&baseline.start_revision)
        || baseline.start_revision != baseline.end_revision
        || !current.start_revision.clean
        || current.start_revision != current.end_revision
        || baseline.start_revision.commit != current.start_revision.commit
        || baseline.runtime_error.is_some()
        || current.runtime_error.is_some()
    {
        return None;
    }
    let prior = baseline
        .scenarios
        .iter()
        .find(|result| result.scenario_id == scenario_id)?
        .status;
    let observed = current
        .scenarios
        .iter()
        .find(|result| result.scenario_id == scenario_id)?
        .status;
    match (prior, observed) {
        (Status::Blocked, _) | (_, Status::Blocked) => None,
        _ => Some(prior == Status::Pass && observed == Status::Fail),
    }
}
