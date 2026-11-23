use super::{
    CommandSpec, LoadedSuite, MAX_TIMEOUT_MS, Project, RuntimeProfile, Suite, validate_id,
    version::check_version,
};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};
use serde::de::DeserializeOwned;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

pub fn load(root: &Path, suite_id: &str, profile_id: &str) -> Result<LoadedSuite, String> {
    validate_id(suite_id)?;
    validate_id(profile_id)?;
    let root = project_root(root)?;
    let directory = format!(".matato-testing/suites/{suite_id}");
    let project: Project = json(&root, ".matato-testing/project.json")?;
    let mut suite: Suite = json(&root, &format!("{directory}/suite.json"))?;
    check_version("project", project.version)?;
    check_version("suite", suite.version)?;
    if suite.id != suite_id {
        return Err(format!(
            "suite ID {:?} must match directory {suite_id:?}",
            suite.id
        ));
    }
    if suite.scenarios.is_empty() {
        return Err("suite must contain at least one scenario".into());
    }
    let mut ids = BTreeSet::new();
    for scenario in &mut suite.scenarios {
        insert_id(&mut ids, &scenario.id, "scenario")?;
        scenario
            .replay
            .resolve(&root)
            .map_err(|e| format!("scenario {} replay: {e}", scenario.id))?;
    }
    validate_plan(&read(&root, &format!("{directory}/plan.md"))?, &ids)?;

    let mut profiles = BTreeSet::new();
    let mut selected = None;
    for mut profile in project.profiles {
        insert_id(&mut profiles, &profile.id, "profile")?;
        profile
            .runtime
            .resolve(&root)
            .map_err(|e| format!("profile {}: {e}", profile.id))?;
        if profile.id == profile_id {
            selected = Some(profile.runtime);
        }
    }
    let profile = selected.ok_or_else(|| format!("unknown profile: {profile_id}"))?;
    Ok(LoadedSuite {
        root,
        profile_id: profile_id.into(),
        profile,
        suite,
    })
}

fn insert_id(ids: &mut BTreeSet<String>, id: &str, kind: &str) -> Result<(), String> {
    validate_id(id)?;
    if ids.insert(id.into()) {
        Ok(())
    } else {
        Err(format!("duplicate {kind} ID: {id}"))
    }
}

fn validate_plan(plan: &str, scenarios: &BTreeSet<String>) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    let mut depth = 0;
    for (event, range) in Parser::new(plan).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0
                    && matches!(
                        tag,
                        Tag::Heading {
                            level: HeadingLevel::H2,
                            ..
                        }
                    )
                    && (range.start == 0 || plan[..range.start].ends_with(['\r', '\n']))
                    && let Some(id) = plan[range.start..]
                        .split(['\r', '\n'])
                        .next()
                        .and_then(|line| line.strip_prefix("## Scenario: "))
                {
                    insert_id(&mut ids, id, "plan scenario")?;
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    if &ids != scenarios {
        return Err(format!(
            "plan scenario IDs do not match suite; missing: {:?}; extra: {:?}",
            scenarios.difference(&ids).collect::<Vec<_>>(),
            ids.difference(scenarios).collect::<Vec<_>>()
        ));
    }
    Ok(())
}

pub(super) fn project_root(root: &Path) -> Result<PathBuf, String> {
    let root = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))?;
    if !root.is_dir() {
        return Err("project root must be a directory".into());
    }
    Ok(root)
}

pub(super) fn json<T: DeserializeOwned>(root: &Path, relative: &str) -> Result<T, String> {
    serde_json::from_str(&read(root, relative)?).map_err(|e| format!("{relative}: {e}"))
}

fn read(root: &Path, relative: &str) -> Result<String, String> {
    fs::read_to_string(contained(root, Path::new(relative), false)?)
        .map_err(|e| format!("{relative}: {e}"))
}

fn contained(root: &Path, relative: &Path, directory: bool) -> Result<PathBuf, String> {
    let path = root
        .join(relative)
        .canonicalize()
        .map_err(|e| format!("{}: {e}", relative.display()))?;
    if !path.starts_with(root) {
        return Err(format!("{} escapes project root", relative.display()));
    }
    if !(if directory {
        path.is_dir()
    } else {
        path.is_file()
    }) {
        return Err(format!(
            "{} must be a {}",
            relative.display(),
            if directory {
                "directory"
            } else {
                "regular file"
            }
        ));
    }
    Ok(path)
}

impl CommandSpec {
    fn resolve(&mut self, root: &Path) -> Result<(), String> {
        if !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(format!("timeout_ms must be in 1..={MAX_TIMEOUT_MS}"));
        }
        if self.args.iter().any(|arg| arg.contains('\0')) {
            return Err("args must not contain NUL".into());
        }
        self.program = command_path(root, &self.program, false)?;
        self.cwd = command_path(root, &self.cwd, true)?;
        Ok(())
    }
}

fn command_path(root: &Path, path: &Path, directory: bool) -> Result<PathBuf, String> {
    let value = path.to_str().ok_or("command path must be UTF-8")?;
    if !(directory && value == ".")
        && (value.contains(['\\', ':', '\0'])
            || value.split('/').any(|part| matches!(part, "" | "." | "..")))
    {
        return Err(format!(
            "command path must be normalized and root-relative: {value:?}"
        ));
    }
    let path = contained(root, path, directory)?;
    #[cfg(unix)]
    if !directory {
        use std::os::unix::fs::PermissionsExt;
        let mode = path
            .metadata()
            .map_err(|e| format!("{}: {e}", path.display()))?
            .permissions()
            .mode();
        if mode & 0o111 == 0 {
            return Err(format!("{} is not executable", path.display()));
        }
    }
    Ok(path)
}

impl RuntimeProfile {
    fn resolve(&mut self, root: &Path) -> Result<(), String> {
        let (target, commands) = match self {
            Self::Managed {
                target,
                start,
                readiness,
                stop,
            } => (
                target,
                [
                    Some(("start", start)),
                    Some(("readiness", readiness)),
                    Some(("stop", stop)),
                ],
            ),
            Self::External { target, readiness } => {
                (target, [None, Some(("readiness", readiness)), None])
            }
        };
        if target.trim().is_empty() || target.contains('\0') {
            return Err("target must be nonblank and must not contain NUL".into());
        }
        for (role, command) in commands.into_iter().flatten() {
            command.resolve(root).map_err(|e| format!("{role}: {e}"))?;
        }
        Ok(())
    }
}
