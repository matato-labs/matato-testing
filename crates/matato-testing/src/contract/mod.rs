pub mod browser;
mod command;
pub mod http;
mod load;
mod result;
pub(crate) mod review;
mod version;

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Output},
};

pub(crate) use load::{
    Binding, Inputs, Kind, normalized, preflight, saved_identity, validate_candidate,
    verified_candidate,
};
pub use load::{Bindings, Resolved, load};
pub use result::{Cleanup, Revision, RunReport, ScenarioResult, Status};

pub use version::VERSION;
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
    pub(crate) verified: bool,
}

const SUITES: &str = ".matato-testing/suites";

pub(crate) fn suite_dir(id: &str) -> String {
    format!("{SUITES}/{id}")
}

pub(crate) fn nonce() -> Result<String, &'static str> {
    let mut bytes = [0; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "cannot generate a local identifier")?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

pub(crate) fn git_root(root: &Path) -> Result<PathBuf, &'static str> {
    let error = "expected a Git worktree root with HEAD";
    let root = load::project_root(root).map_err(|_| error)?;
    let probe = git(
        &root,
        &["rev-parse", "--is-inside-work-tree", "--show-prefix"],
    )
    .map_err(|_| error)?;
    if probe.stdout != b"true\n\n" {
        return Err(error);
    }
    git(&root, &["rev-parse", "--verify", "HEAD^{commit}"]).map_err(|_| error)?;
    Ok(root)
}

fn git(root: &Path, args: &[&str]) -> io::Result<Output> {
    let mut command = Command::new("git");
    command.current_dir(root).args(args);
    for (name, _) in
        std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("GIT_"))
    {
        command.env_remove(name);
    }
    let output = command.output()?;
    if !output.status.success() {
        return Err(io::Error::other("Git probe failed"));
    }
    Ok(output)
}

#[derive(Deserialize)]
struct Header {
    version: u32,
    id: String,
    kind: Option<Kind>,
    scenarios: Option<Vec<serde_json::Value>>,
    recipe: Option<RecipeHeader>,
}

#[derive(Deserialize)]
struct RecipeHeader {
    id: String,
    version: u32,
    scenarios: Vec<serde_json::Value>,
}

pub(crate) struct Identity {
    pub kind: Kind,
    pub scenarios: Vec<String>,
    pub(crate) direct_http: bool,
    pub(super) approved: bool,
    pub(super) verified: bool,
}

pub(crate) fn identity(bytes: &[u8], id: &str) -> Result<Identity, &'static str> {
    let (version, kind, scenarios) = manifest_parts(bytes, id)?;
    let scenarios = scenarios
        .iter()
        .filter_map(|s| s.get("id")?.as_str())
        .filter(|id| validate_id(id).is_ok())
        .map(str::to_owned)
        .collect();
    Ok(Identity {
        kind,
        scenarios,
        direct_http: version == 5,
        approved: matches!(version, 3 | 4),
        verified: version == 4,
    })
}

fn manifest_parts(
    bytes: &[u8],
    id: &str,
) -> Result<(u32, Kind, Vec<serde_json::Value>), &'static str> {
    let h: Header = serde_json::from_slice(bytes).map_err(|_| "malformed suite manifest")?;
    if h.id != id {
        return Err("manifest ID does not match directory");
    }
    let (kind, scenarios) = match (h.version, h.kind, h.recipe, h.scenarios) {
        (1, None, None, Some(s)) => (Kind::Command, s),
        (2, None, None, Some(s)) | (5, Some(Kind::Http), None, Some(s)) => (Kind::Http, s),
        (3 | 4, Some(Kind::Browser), None, Some(s)) => (Kind::Browser, s),
        (3 | 4, Some(kind @ (Kind::Command | Kind::Http)), Some(r), None) => {
            if r.id != id || r.version != if kind == Kind::Command { 1 } else { 2 } {
                return Err("unsupported suite recipe");
            }
            (kind, r.scenarios)
        }
        _ => return Err("unsupported suite manifest"),
    };
    Ok((h.version, kind, scenarios))
}

pub(crate) fn discover(root: &Path) -> Result<Vec<String>, &'static str> {
    let path = match load::real_path(root, SUITES, true) {
        Ok(path) => path,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("cannot read suite directory"),
    };
    let mut ids = Vec::new();
    for entry in fs::read_dir(path).map_err(|_| "cannot read suite directory")? {
        let entry = entry.map_err(|_| "cannot read suite entry")?;
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if validate_id(&id).is_err()
            || !entry
                .file_type()
                .map_err(|_| "cannot inspect suite entry")?
                .is_dir()
        {
            continue;
        }
        match fs::symlink_metadata(entry.path().join("suite.json")) {
            Ok(_) => ids.push(id),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(_) => ids.push(id),
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

pub enum Selector {
    All,
    Id(String),
}

impl Selector {
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "*" => Ok(Self::All),
            id if validate_id(id).is_ok() => Ok(Self::Id(id.into())),
            _ => Err("expected one suite or scenario ID, or *"),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::All => "*",
            Self::Id(id) => id,
        }
    }
}

pub struct Selection {
    pub suite: String,
    pub scenario: Option<String>,
}

pub(crate) fn lookup(root: &Path, selector: &Selector) -> Result<Vec<Selection>, &'static str> {
    if let Selector::Id(id) = selector {
        if validate_id(id).is_err() {
            return Err("invalid selector ID");
        }
        // An explicit directory, even with no readable manifest, wins.
        let exact = match load::real_path(root, SUITES, true) {
            Ok(parent) => match fs::symlink_metadata(parent.join(id)) {
                Ok(meta) => meta.is_dir() || meta.is_symlink(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(_) => return Err("cannot inspect selected suite directory"),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => false,
            Err(_) => return Err("cannot inspect suite directory"),
        };
        if exact {
            return Ok(vec![Selection {
                suite: id.clone(),
                scenario: None,
            }]);
        }
    }
    let ids = discover(root)?;
    match selector {
        Selector::All => Ok(ids
            .into_iter()
            .map(|suite| Selection {
                suite,
                scenario: None,
            })
            .collect()),
        Selector::Id(id) => {
            let mut hits = ids.into_iter().filter(|suite| {
                load::manifest(root, suite)
                    .ok()
                    .and_then(|b| identity(&b, suite).ok())
                    .is_some_and(|h| h.scenarios.contains(id))
            });
            let suite = hits.next().ok_or("unknown suite or scenario ID")?;
            if hits.next().is_some() {
                return Err("ambiguous scenario ID");
            }
            Ok(vec![Selection {
                suite,
                scenario: Some(id.clone()),
            }])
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
    let approval = format!("{}/approval.json", suite_dir(id));
    let mut covered = BTreeMap::new();
    for name in files {
        if !normalized(name) || name == &approval {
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
