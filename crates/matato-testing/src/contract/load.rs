use super::{
    Approval, Identity,
    catalog::{self, Layout},
    check_candidate_tree, covered_files, identity, is_hex_id, manifest_parts, revision_digest,
    suite_dir, validate_id, verification_digest,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub(crate) fn normalized(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && !path.split('/').any(|part| matches!(part, "" | "." | ".."))
}

pub(super) fn real_path(root: &Path, relative: &str, directory: bool) -> io::Result<PathBuf> {
    if !normalized(relative) {
        return Err(io::Error::other("expected normalized relative path"));
    }
    let mut path = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let meta = fs::symlink_metadata(&path)?;
        if !(if directory || parts.peek().is_some() {
            meta.is_dir()
        } else {
            meta.is_file()
        }) {
            return Err(io::Error::other(
                "expected a real directory or regular file",
            ));
        }
    }
    Ok(path)
}

pub(crate) struct Inputs<'a> {
    root: &'a Path,
    staged: Option<(&'a str, &'a Path)>,
}

impl<'a> Inputs<'a> {
    pub(crate) fn saved(root: &'a Path) -> Self {
        Self { root, staged: None }
    }

    pub(crate) fn candidate(root: &'a Path, suite_dir: &'a str, stage: &'a Path) -> Self {
        Self {
            staged: Some((suite_dir, stage)),
            ..Self::saved(root)
        }
    }

    pub(super) fn path(&self, relative: &str, directory: bool) -> Result<PathBuf, String> {
        if let Some((prefix, stage)) = self.staged {
            if relative == prefix && directory {
                return Ok(stage.into());
            }
            if let Some(path) = relative
                .strip_prefix(prefix)
                .and_then(|path| path.strip_prefix('/'))
            {
                return real_path(stage, path, directory).map_err(|e| e.to_string());
            }
        }
        if relative == "." && directory {
            return Ok(self.root.into());
        }
        real_path(self.root, relative, directory).map_err(|e| e.to_string())
    }

    pub(crate) fn bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        fs::read(self.path(path, false)?).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Http,
    Browser,
    InteractiveBrowser,
}

#[derive(Default)]
pub struct Bindings {
    pub origin: Option<String>,
    pub auth_origin: Option<String>,
    pub url: Option<String>,
    pub fixture: Option<String>,
}

impl Bindings {
    pub(crate) fn supplied(&self, kind: Kind) -> bool {
        match kind {
            Kind::Http => self.url.is_some(),
            Kind::Browser => self.url.is_some() && self.fixture.is_some(),
            Kind::InteractiveBrowser => self.fixture.is_some(),
        }
    }

    pub(crate) fn unused(&self, identity: &Identity) -> bool {
        let direct_origin = self.origin.is_some() || self.auth_origin.is_some();
        match identity.kind {
            Kind::Http => {
                self.fixture.is_some()
                    || if identity.direct_http {
                        self.url.is_some()
                    } else {
                        direct_origin
                    }
            }
            Kind::Browser => direct_origin,
            Kind::InteractiveBrowser => self.auth_origin.is_some() || self.url.is_some(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Binding {
    Http { url: String },
    Browser { url: String, fixture: String },
}

impl Binding {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Http { .. } => Kind::Http,
            Self::Browser { .. } => Kind::Browser,
        }
    }

    pub(crate) fn normalize(&mut self) -> Result<(), &'static str> {
        match self {
            Self::Http { url } => {
                *url = super::http::base_url(url)
                    .map_err(|_| "invalid HTTP base URL")?
                    .into();
                Ok(())
            }
            Self::Browser { url, fixture } => {
                validate_id(fixture).map_err(|_| "invalid browser fixture ID")?;
                *url = super::browser::parse_origin(url)
                    .ok_or("invalid browser origin")?
                    .into();
                Ok(())
            }
        }
    }
}

pub(super) fn manifest(root: &Path, id: &str) -> Result<(Vec<u8>, Layout), &'static str> {
    let invalid = "manifest is not a readable regular file";
    let layout = catalog::locate(root, id)?.ok_or(invalid)?;
    let bytes = Inputs::saved(root)
        .bytes(&format!("{}/suite.json", layout.directory(id)))
        .map_err(|_| invalid)?;
    if layout == Layout::Scenario {
        let (direct_http, _, scenarios) = manifest_parts(&bytes, id)?;
        if !direct_http || scenarios.len() != 1 || scenarios[0]["id"].as_str() != Some(id) {
            return Err("scenario directory requires one matching direct HTTP scenario");
        }
    }
    Ok((bytes, layout))
}

pub(crate) struct SavedManifest {
    bytes: Vec<u8>,
    layout: Layout,
    pub identity: Identity,
}

impl SavedManifest {
    pub(crate) fn read(root: &Path, id: &str) -> Result<Self, &'static str> {
        let (bytes, layout) = manifest(root, id)?;
        let identity = identity(&bytes, id)?;
        Ok(Self {
            bytes,
            layout,
            identity,
        })
    }

    pub(crate) fn validate(&self, id: &str) -> Result<(), &'static str> {
        validate_recipe(&self.bytes, &self.identity, id)
    }
}

fn validate_recipe(bytes: &[u8], h: &Identity, id: &str) -> Result<(), &'static str> {
    match h.kind {
        Kind::Http => {
            load_http(bytes, h, id)?;
        }
        Kind::InteractiveBrowser => {
            super::interactive::Manifest::parse(bytes, id)?;
        }
        Kind::Browser => {
            super::browser::BrowserSuite::parse(bytes, id)
                .map_err(|_| "invalid browser manifest")?;
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    id: String,
    kind: Kind,
    recipe: T,
}

fn recipe<T: DeserializeOwned>(bytes: &[u8], kind: Kind, id: &str) -> Result<T, &'static str> {
    let invalid = "invalid suite recipe";
    let envelope: Envelope<T> = serde_json::from_slice(bytes).map_err(|_| invalid)?;
    if envelope.kind != kind || envelope.id != id {
        return Err(invalid);
    }
    Ok(envelope.recipe)
}

fn load_http(bytes: &[u8], h: &Identity, id: &str) -> Result<super::http::HttpSuite, &'static str> {
    let invalid = "invalid HTTP scenario or step";
    let suite = if h.direct_http {
        serde_json::from_slice(bytes).map_err(|_| invalid)?
    } else {
        recipe(bytes, Kind::Http, id)?
    };
    super::http::validate_suite(&suite, id, !h.direct_http).map_err(|_| invalid)?;
    Ok(suite)
}

pub enum Resolved {
    Http(super::http::HttpSuite, url::Url),
    Browser(super::browser::BrowserSuite, super::browser::BrowserBinding),
    InteractiveBrowser(super::interactive::Suite),
}

fn materialize(
    id: &str,
    bytes: &[u8],
    h: &Identity,
    binding: &Binding,
) -> Result<Resolved, &'static str> {
    if h.direct_http || h.kind != binding.kind() {
        return Err("expected a verified manifest matching the binding");
    }
    match binding {
        Binding::Http { url } => {
            let url = super::http::base_url(url).map_err(|_| "invalid HTTP base URL")?;
            let suite = load_http(bytes, h, id)?;
            Ok(Resolved::Http(suite, url))
        }
        Binding::Browser { url, fixture } => {
            let suite = super::browser::BrowserSuite::parse(bytes, id)
                .map_err(|_| "invalid browser manifest; use literal paths and read-only actions")?;
            let binding = suite
                .resolve_binding(Some(url), Some(fixture))
                .map_err(|_| "browser binding does not match fixture manifest")?;
            Ok(Resolved::Browser(suite, binding))
        }
    }
}

pub(crate) fn validate_candidate(
    inputs: &Inputs<'_>,
    id: &str,
    binding: &Binding,
) -> Result<BTreeSet<String>, &'static str> {
    let path = format!("{}/suite.json", suite_dir(id));
    let bytes = inputs
        .bytes(&path)
        .map_err(|_| "cannot read candidate manifest")?;
    let header = identity(&bytes, id)?;
    materialize(id, &bytes, &header, binding)?;
    Ok(BTreeSet::from([path]))
}

pub(crate) fn verified_candidate(
    bytes: &[u8],
    id: &str,
    binding: &Binding,
) -> Result<Resolved, &'static str> {
    let h = identity(bytes, id)?;
    materialize(id, bytes, &h, binding)
}

const RECEIPT: &str = "verification.json";

fn saved_verification(root: &Path, id: &str) -> Result<(Approval, String), &'static str> {
    let path = real_path(root, &format!("{}/{RECEIPT}", suite_dir(id)), false)
        .map_err(|_| "missing or unsafe verification sidecar")?;
    let bytes = fs::read(path).map_err(|_| "cannot read verification sidecar")?;
    let approval: Approval =
        serde_json::from_slice(&bytes).map_err(|_| "invalid verification sidecar")?;
    let policy = approval
        .fixture_policy
        .as_ref()
        .filter(|policy| is_hex_id(policy, 64));
    if approval.version != 1
        || approval.revision == 0
        || approval.plan.trim().is_empty()
        || !is_hex_id(&approval.reference, 32)
    {
        return Err("invalid verification version, revision, plan, or reference");
    }
    let policy = policy.ok_or("invalid verification policy digest")?.clone();
    Ok((approval, policy))
}

fn verify_receipt(
    inputs: &Inputs<'_>,
    id: &str,
    approval: &Approval,
    policy: &str,
    manifest_bytes: &[u8],
) -> Result<(), &'static str> {
    let directory = suite_dir(id);
    let manifest = format!("{directory}/suite.json");
    if !approval.files.contains(&manifest) {
        return Err("verification omits the suite manifest");
    }
    check_candidate_tree(
        &inputs.root.join(&directory),
        &directory,
        &approval.files,
        Some(RECEIPT),
    )?;
    let files = covered_files(inputs, id, &approval.files)?;
    let digest = revision_digest(id, approval, &files);
    if files[&manifest].bytes != manifest_bytes
        || verification_digest(&digest, policy, &approval.reference) != approval.digest
    {
        return Err("suite bytes do not match the verified revision");
    }
    Ok(())
}

pub(crate) fn preflight(
    root: &Path,
    id: &str,
    bindings: &Bindings,
    saved: &SavedManifest,
) -> Result<Resolved, &'static str> {
    let (current, layout) = manifest(root, id)?;
    if saved.bytes != current || saved.layout != layout {
        return Err("suite manifest changed during execution");
    }
    let bytes = saved.bytes.as_slice();
    let h = &saved.identity;
    if h.direct_http {
        if !matches!(fs::symlink_metadata(root.join(layout.directory(id)).join(RECEIPT)),
            Err(e) if e.kind() == io::ErrorKind::NotFound)
        {
            return Err("direct HTTP suites do not use a sidecar");
        }
        let suite = load_http(bytes, h, id)?;
        return super::http::resolve_direct(suite, bindings);
    }
    if h.kind == Kind::InteractiveBrowser {
        let manifest = super::interactive::Manifest::parse(bytes, id)?;
        return manifest.bind(bindings).map(Resolved::InteractiveBrowser);
    }
    let mut binding = match h.kind {
        Kind::InteractiveBrowser => unreachable!(),
        Kind::Http => Binding::Http {
            url: bindings.url.clone().ok_or("HTTP suite requires --url")?,
        },
        Kind::Browser => Binding::Browser {
            url: bindings.url.clone().ok_or("browser suite requires --url")?,
            fixture: bindings
                .fixture
                .clone()
                .ok_or("browser suite requires --fixture")?,
        },
    };
    binding.normalize()?;
    let (approval, policy) = saved_verification(root, id)?;
    if approval.binding != binding {
        return Err("supplied binding does not match the verified binding");
    }
    let inputs = Inputs::saved(root);
    let resolved = materialize(id, bytes, h, &binding)?;
    verify_receipt(&inputs, id, &approval, &policy, bytes)?;
    Ok(resolved)
}
