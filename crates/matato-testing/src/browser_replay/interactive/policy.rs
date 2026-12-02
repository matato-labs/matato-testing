use crate::contract::{
    Inputs, RuntimeProfile, browser::parse_origin, http::literal_path, interactive::Suite,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use url::Url;

const MAX_BYTES: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    version: u32,
    fixture: String,
    pub ready_path: String,
    pub runtime: RuntimeProfile,
    pub get: BTreeSet<String>,
    #[serde(default)]
    pub write: BTreeMap<String, BTreeSet<String>>,
}

pub(super) struct Target {
    pub policy: Policy,
    pub origin: Url,
    marker: PathBuf,
}

impl Target {
    pub fn load(path: &Path, suite: &Suite) -> Option<Self> {
        if !path.is_absolute() {
            return None;
        }
        let path = path.canonicalize().ok()?;
        if !path.is_file() {
            return None;
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .ok()?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        if bytes.len() as u64 > MAX_BYTES {
            return None;
        }
        let mut policy: Policy = serde_json::from_slice(&bytes).ok()?;
        let RuntimeProfile::Managed { target, .. } = &policy.runtime;
        let origin = parse_origin(target)?;
        if origin.scheme() != "http"
            || !super::super::loopback(&origin)
            || origin.port().is_none()
            || !policy.allows_suite(suite)
        {
            return None;
        }
        policy
            .runtime
            .resolve(&Inputs::saved(path.parent()?))
            .ok()?;
        let marker = path.with_extension("interactive-active");
        Some(Self {
            policy,
            origin,
            marker,
        })
    }

    /// Remains on disk after failed teardown or uncatchable termination. Do not auto-recover.
    pub fn reserve(&self, run_id: &str) -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&self.marker)?;
        writeln!(file, "{run_id}")
    }

    pub fn release(&self) -> std::io::Result<()> {
        fs::remove_file(&self.marker)
    }
}

impl Policy {
    fn allows_suite(&self, suite: &Suite) -> bool {
        self.version == 1
            && self.fixture == suite.fixture
            && literal_path(&self.ready_path)
            && self.get.iter().all(|path| self.valid_path(path))
            && self.write.iter().all(|(method, paths)| {
                matches!(method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE")
                    && paths.iter().all(|path| self.valid_path(path))
            })
            && suite.scenarios.iter().flat_map(|s| &s.steps).all(|step| {
                step.action
                    .path()
                    .is_none_or(|path| self.get.contains(path))
            })
    }

    fn valid_path(&self, path: &str) -> bool {
        literal_path(path) && path.len() <= 512 && path != self.ready_path
    }
}
