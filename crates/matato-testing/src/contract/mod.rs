mod load;
mod result;

use serde::Deserialize;
use std::path::PathBuf;

pub use load::load;
pub use result::{Cleanup, Revision, RunReport, ScenarioResult, Status};

pub const VERSION: u32 = 1;
pub const MAX_TIMEOUT_MS: u64 = 300_000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: u32,
    pub profiles: Vec<NamedProfile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedProfile {
    pub id: String,
    pub runtime: RuntimeProfile,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeProfile {
    Managed {
        target: String,
        start: CommandSpec,
        readiness: CommandSpec,
        stop: CommandSpec,
    },
    External {
        target: String,
        readiness: CommandSpec,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub version: u32,
    pub id: String,
    pub scenarios: Vec<Scenario>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub id: String,
    pub replay: CommandSpec,
}

// Wire paths are relative. load returns these paths canonicalized.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub timeout_ms: u64,
}

#[derive(Debug)]
pub struct LoadedSuite {
    pub root: PathBuf,
    pub profile_id: String,
    pub profile: RuntimeProfile,
    pub suite: Suite,
}

pub fn validate_id(id: &str) -> Result<(), String> {
    if id.split(['.', '-']).all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    }) {
        Ok(())
    } else {
        Err(format!("invalid ID: {id:?}"))
    }
}

fn check_version(kind: &str, version: u32) -> Result<(), String> {
    if version == VERSION {
        Ok(())
    } else {
        Err(format!(
            "unsupported {kind} version {version}; expected {VERSION}"
        ))
    }
}
