use super::{
    CommandSpec, MAX_TIMEOUT_MS, RuntimeProfile,
    load::{Inputs, normalized},
};
use std::path::{Path, PathBuf};

impl CommandSpec {
    pub(super) fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err(format!("timeout_ms must be in 1..={MAX_TIMEOUT_MS}"));
        }
        if self.args.iter().any(|arg| arg.contains('\0')) {
            return Err("args must not contain NUL".into());
        }
        command_path(&self.program, false)?;
        command_path(&self.cwd, true)?;
        Ok(())
    }

    pub(super) fn resolve(&mut self, inputs: &Inputs<'_>) -> Result<(), String> {
        self.validate()?;
        self.program = resolve_path(inputs, &self.program, false)?;
        self.cwd = resolve_path(inputs, &self.cwd, true)?;
        Ok(())
    }
}

fn command_path(path: &Path, directory: bool) -> Result<&str, String> {
    let value = path.to_str().ok_or("command path must be UTF-8")?;
    if !(normalized(value) || directory && value == ".") {
        return Err(format!(
            "command path must be normalized and root-relative: {value:?}"
        ));
    }
    Ok(value)
}

fn resolve_path(inputs: &Inputs<'_>, path: &Path, directory: bool) -> Result<PathBuf, String> {
    let path = inputs.path(command_path(path, directory)?, directory)?;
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
    pub(super) fn programs(&self) -> [Option<&CommandSpec>; 3] {
        match self {
            Self::Managed {
                start,
                readiness,
                stop,
                ..
            } => [Some(start), Some(readiness), Some(stop)],
            Self::External { readiness, .. } => [None, Some(readiness), None],
        }
    }

    pub(super) fn resolve(&mut self, inputs: &Inputs<'_>) -> Result<(), String> {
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
            command
                .resolve(inputs)
                .map_err(|e| format!("{role}: {e}"))?;
        }
        Ok(())
    }
}
