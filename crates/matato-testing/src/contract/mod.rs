pub mod browser;
mod catalog;
mod command;
pub mod http;
pub mod interactive;
mod load;
mod result;
pub(crate) mod review;
mod version;

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub use catalog::Selection;
pub(crate) use catalog::{lookup, suite_dir, suite_ids};
pub(crate) use load::{
    Binding, Inputs, Kind, SavedManifest, normalized, preflight, validate_candidate,
    verified_candidate,
};
pub use load::{Bindings, Resolved};
pub use result::{Cleanup, Revision, ScenarioResult, Status};

pub use version::VERSION;
pub const MAX_TIMEOUT_MS: u64 = 300_000;
pub(crate) const UNUSED_BINDING: &str = "unused binding option for selected suite";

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
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suite {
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

pub(crate) fn nonce() -> Result<String, &'static str> {
    let mut bytes = [0; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "cannot generate a local identifier")?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

pub(crate) fn project_root(root: &Path) -> Result<PathBuf, &'static str> {
    let error = "expected a project directory";
    let root = root.canonicalize().map_err(|_| error)?;
    if !root.is_dir() {
        return Err(error);
    }
    Ok(root)
}

#[derive(Deserialize)]
struct Header {
    #[serde(default, rename = "version", deserialize_with = "reject_version")]
    _version: (),
    id: String,
    kind: Kind,
    scenarios: Option<Vec<serde_json::Value>>,
    recipe: Option<RecipeHeader>,
}

#[derive(Deserialize)]
struct RecipeHeader {
    #[serde(default, rename = "version", deserialize_with = "reject_version")]
    _version: (),
    id: String,
    scenarios: Vec<serde_json::Value>,
}

fn reject_version<'de, D: serde::Deserializer<'de>>(_: D) -> Result<(), D::Error> {
    Err(serde::de::Error::custom(
        "suite manifests and recipes do not use version",
    ))
}

pub(crate) struct Identity {
    pub kind: Kind,
    pub scenarios: Vec<String>,
    pub(crate) direct_http: bool,
}

pub(crate) fn identity(bytes: &[u8], id: &str) -> Result<Identity, &'static str> {
    let (direct_http, kind, scenarios) = manifest_parts(bytes, id)?;
    let scenarios = scenarios
        .iter()
        .filter_map(|s| s.get("id")?.as_str())
        .filter(|id| validate_id(id).is_ok())
        .map(str::to_owned)
        .collect();
    Ok(Identity {
        kind,
        scenarios,
        direct_http,
    })
}

fn manifest_parts(
    bytes: &[u8],
    id: &str,
) -> Result<(bool, Kind, Vec<serde_json::Value>), &'static str> {
    let h: Header = serde_json::from_slice(bytes).map_err(|_| "malformed suite manifest")?;
    if h.id != id {
        return Err("manifest ID does not match directory");
    }
    let (direct_http, scenarios) = match (h.kind, h.recipe, h.scenarios) {
        (Kind::Http, None, Some(s)) => (true, s),
        (Kind::InteractiveBrowser | Kind::Browser, None, Some(s)) => (false, s),
        (Kind::Command | Kind::Http, Some(r), None) if r.id == id => (false, r.scenarios),
        _ => return Err("unsupported suite manifest"),
    };
    Ok((direct_http, h.kind, scenarios))
}

pub enum Selector {
    All,
    Id(String),
}

impl Selector {
    pub fn id(value: &str) -> Result<Self, &'static str> {
        validate_id(value).map_err(|_| "expected a valid suite or scenario ID")?;
        Ok(Self::Id(value.into()))
    }

    pub fn label(&self) -> &str {
        match self {
            Self::All => "--all",
            Self::Id(id) => id,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Approval {
    pub version: u32,
    pub revision: u32,
    pub digest: String,
    pub binding: Binding,
    pub plan: String,
    pub files: BTreeSet<String>,
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_policy: Option<String>,
}

pub(crate) struct CoveredFile {
    pub bytes: Vec<u8>,
    pub executable: bool,
}

pub(crate) fn covered_files(
    inputs: &Inputs<'_>,
    id: &str,
    files: &BTreeSet<String>,
) -> Result<BTreeMap<String, CoveredFile>, &'static str> {
    let receipt = format!("{}/verification.json", suite_dir(id));
    let mut covered = BTreeMap::new();
    for name in files {
        if !normalized(name) || name == &receipt {
            return Err("invalid covered file path");
        }
        let path = inputs
            .path(name, false)
            .map_err(|_| "covered file unavailable")?;
        let bytes = fs::read(&path).map_err(|_| "cannot read covered file")?;
        #[cfg(unix)]
        let executable = {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(path)
                .map_err(|_| "cannot inspect covered file")?
                .permissions()
                .mode()
                & 0o111
                != 0
        };
        #[cfg(not(unix))]
        let executable = false;
        covered.insert(name.clone(), CoveredFile { bytes, executable });
    }
    Ok(covered)
}

pub(crate) fn revision_digest(
    id: &str,
    approval: &Approval,
    files: &BTreeMap<String, CoveredFile>,
) -> String {
    use ring::digest::{Context, SHA256};
    let mut hash = Context::new(&SHA256);
    let mut field = |bytes: &[u8]| {
        hash.update(&(bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    };
    field(b"matato-testing approval v1");
    field(id.as_bytes());
    field(&approval.revision.to_be_bytes());
    field(approval.plan.as_bytes());
    match &approval.binding {
        Binding::Command { profile } => {
            field(b"command");
            field(profile.as_bytes());
        }
        Binding::Http { url } => {
            field(b"http");
            field(url.as_bytes());
        }
        Binding::Browser { url, fixture } => {
            field(b"browser");
            field(url.as_bytes());
            field(fixture.as_bytes());
        }
    }
    for (name, file) in files {
        field(name.as_bytes());
        field(&[u8::from(file.executable)]);
        field(&file.bytes);
    }
    hash.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn verification_digest(candidate: &str, policy: &str, run_id: &str) -> String {
    use ring::digest::{Context, SHA256};
    let mut hash = Context::new(&SHA256);
    hash.update(b"matato-testing verification v1\0");
    hash.update(candidate.as_bytes());
    hash.update(policy.as_bytes());
    hash.update(run_id.as_bytes());
    hash.finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn is_hex_id(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn check_candidate_tree(
    tree: &Path,
    prefix: &str,
    covered: &BTreeSet<String>,
    sidecar: Option<&str>,
) -> Result<(), &'static str> {
    let mut dirs = vec![(tree.to_owned(), prefix.to_owned())];
    while let Some((dir, prefix)) = dirs.pop() {
        for entry in fs::read_dir(&dir).map_err(|_| "cannot inspect candidate directory")? {
            let entry = entry.map_err(|_| "cannot inspect candidate entry")?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "invalid candidate file path")?;
            let path = format!("{prefix}/{name}");
            let kind = entry
                .file_type()
                .map_err(|_| "cannot inspect candidate entry")?;
            if dir.as_path() == tree && sidecar == Some(name.as_str()) && kind.is_file() {
                continue;
            }
            if kind.is_dir()
                && covered
                    .iter()
                    .any(|file| file.starts_with(&format!("{path}/")))
            {
                dirs.push((entry.path(), path));
            } else if !kind.is_file() || !covered.contains(&path) {
                return Err("candidate includes an unreviewed file or directory");
            }
        }
    }
    Ok(())
}

pub fn validate_id(id: &str) -> Result<(), String> {
    if id.split(['.', '-', '_']).all(|part| {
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
