use crate::browser_replay::gateway::REQUEST_LIMIT;
use crate::contract::{
    Inputs, RuntimeProfile,
    browser::parse_origin,
    http::literal_path,
    interactive::{Suite, literal_target},
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use url::{Position, Url};

const MAX_BYTES: u64 = 64 * 1024;
const MAX_REQUESTS: usize = 128;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    version: u32,
    fixture: String,
    pub ready_path: String,
    pub runtime: RuntimeProfile,
    get: BTreeSet<String>,
    #[serde(default)]
    offline_websocket: BTreeSet<String>,
    #[serde(default = "default_request_limit")]
    pub request_limit: usize,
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

    pub fn closes_offline(&self, candidate: &str) -> bool {
        let Ok(mut url) = Url::parse(candidate) else {
            return false;
        };
        url.scheme() == "ws"
            && url.set_scheme("http").is_ok()
            && url.origin() == self.origin.origin()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && self.policy.offline_websocket.contains(url.path())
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
            && (1..=MAX_REQUESTS).contains(&self.request_limit)
            && self.fixture == suite.fixture
            && literal_path(&self.ready_path)
            && self
                .get
                .iter()
                .all(|target| valid_read_scope(target) && path_part(target) != self.ready_path)
            && self
                .offline_websocket
                .iter()
                .all(|path| self.valid_path(path))
            && self.write.iter().all(|(method, paths)| {
                matches!(method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE")
                    && paths.iter().all(|path| self.valid_path(path))
            })
            && suite.scenarios.iter().flat_map(|s| &s.steps).all(|step| {
                step.action
                    .path()
                    .is_none_or(|path| self.allows_read_target(path))
            })
    }

    pub fn allows_read(&self, url: &Url) -> bool {
        url.fragment().is_none()
            && self.allows_read_target(&url[Position::BeforePath..Position::AfterQuery])
    }

    fn allows_read_target(&self, target: &str) -> bool {
        path_part(target) != self.ready_path
            && (self.get.contains(target)
                || self
                    .get
                    .iter()
                    .filter(|scope| scope.contains("{id}"))
                    .any(|scope| matches_id_scope(scope, target)))
    }

    fn valid_path(&self, path: &str) -> bool {
        literal_path(path) && path.len() <= 512 && path != self.ready_path
    }
}

fn default_request_limit() -> usize {
    REQUEST_LIMIT
}

fn path_part(target: &str) -> &str {
    target.split_once('?').map_or(target, |(path, _)| path)
}

fn valid_read_scope(scope: &str) -> bool {
    let Some((before, after)) = scope.split_once("{id}") else {
        return literal_target(scope);
    };
    scope.len() <= 512
        && before.len() > 1
        && before.ends_with('/')
        && !before.contains('?')
        && (after.is_empty() || after.starts_with(['/', '?']))
        && literal_target(&format!("{before}id{after}"))
}

fn matches_id_scope(scope: &str, target: &str) -> bool {
    scope
        .split_once("{id}")
        .and_then(|(before, after)| target.strip_prefix(before)?.strip_suffix(after))
        .is_some_and(|id| {
            (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
}
