use super::{
    Approval, CommandSpec, Identity, LoadedSuite, Project, Suite, check_candidate_tree,
    covered_files, identity, is_hex_id, revision_digest, suite_dir, validate_id,
    verification_digest, version::check_version,
};
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

pub fn load(root: &Path, suite_id: &str, profile_id: &str) -> Result<LoadedSuite, String> {
    validate_id(suite_id)?;
    validate_id(profile_id)?;
    let root = project_root(root)?;
    if requires_saved_loader(&root, suite_id)? {
        return match preflight(
            &root,
            suite_id,
            &Bindings {
                profile: Some(profile_id.into()),
                ..Default::default()
            },
        )? {
            Resolved::Command(suite) => Ok(suite),
            _ => Err("expected a command suite".into()),
        };
    }
    let project: Project = json(&root, PROJECT)?;
    let suite: Suite = json(&root, &format!("{}/suite.json", suite_dir(suite_id)))?;
    validate_command(&Inputs::legacy(&root), suite_id, profile_id, suite, project)
        .map(|(suite, _)| suite)
}

fn validate_command(
    inputs: &Inputs<'_>,
    suite_id: &str,
    profile_id: &str,
    mut suite: Suite,
    project: Project,
) -> Result<(LoadedSuite, BTreeSet<String>), String> {
    let plan_path = format!("{}/plan.md", suite_dir(suite_id));
    let mut covered = BTreeSet::from([PROJECT.into(), plan_path.clone()]);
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
        covered.insert(program_name(&scenario.replay)?);
        scenario
            .replay
            .resolve(inputs)
            .map_err(|e| format!("scenario {} replay: {e}", scenario.id))?;
    }
    let plan = inputs.bytes(&plan_path)?;
    validate_plan(
        std::str::from_utf8(&plan).map_err(|_| "plan must be UTF-8")?,
        &ids,
    )?;

    let mut profiles = BTreeSet::new();
    let mut selected = None;
    for mut profile in project.profiles {
        insert_id(&mut profiles, &profile.id, "profile")?;
        let matches = profile.id == profile_id;
        if matches {
            covered.extend(
                profile
                    .runtime
                    .programs()
                    .into_iter()
                    .flatten()
                    .map(program_name)
                    .collect::<Result<Vec<_>, _>>()?,
            );
        }
        if matches || inputs.legacy {
            profile
                .runtime
                .resolve(inputs)
                .map_err(|e| format!("profile {}: {e}", profile.id))?;
        }
        if matches {
            selected = Some(profile.runtime);
        }
    }
    let profile = selected.ok_or_else(|| format!("unknown profile: {profile_id}"))?;
    Ok((
        LoadedSuite {
            root: inputs.root.into(),
            profile_id: profile_id.into(),
            profile,
            suite,
            verified: false,
        },
        covered,
    ))
}

fn insert_id(ids: &mut BTreeSet<String>, id: &str, kind: &str) -> Result<(), String> {
    validate_id(id)?;
    if ids.insert(id.into()) {
        Ok(())
    } else {
        Err(format!("duplicate {kind} ID: {id}"))
    }
}

const PROJECT: &str = ".matato-testing/project.json";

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
    legacy: bool,
}

impl<'a> Inputs<'a> {
    fn saved(root: &'a Path) -> Self {
        Self {
            root,
            staged: None,
            legacy: false,
        }
    }

    fn legacy(root: &'a Path) -> Self {
        Self {
            legacy: true,
            ..Self::saved(root)
        }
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
        if self.legacy {
            return contained(self.root, Path::new(relative), directory);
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
    Command,
    Http,
    Browser,
}

#[derive(Default)]
pub struct Bindings {
    pub profile: Option<String>,
    pub url: Option<String>,
    pub fixture: Option<String>,
}

impl Bindings {
    pub(crate) fn supplied(&self, kind: Kind) -> bool {
        match kind {
            Kind::Command => self.profile.is_some(),
            Kind::Http => self.url.is_some(),
            Kind::Browser => self.url.is_some() && self.fixture.is_some(),
        }
    }

    pub(crate) fn unused(&self, kind: Kind) -> bool {
        match kind {
            Kind::Command => self.url.is_some() || self.fixture.is_some(),
            Kind::Http => self.profile.is_some() || self.fixture.is_some(),
            Kind::Browser => self.profile.is_some(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Binding {
    Command { profile: String },
    Http { url: String },
    Browser { url: String, fixture: String },
}

impl Binding {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Self::Command { .. } => Kind::Command,
            Self::Http { .. } => Kind::Http,
            Self::Browser { .. } => Kind::Browser,
        }
    }

    pub(crate) fn normalize(&mut self) -> Result<(), &'static str> {
        match self {
            Self::Command { profile } => validate_id(profile).map_err(|_| "invalid profile ID"),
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

pub(super) fn manifest(root: &Path, id: &str) -> Result<Vec<u8>, &'static str> {
    Inputs::saved(root)
        .bytes(&format!("{}/suite.json", suite_dir(id)))
        .map_err(|_| "manifest is not a readable regular file")
}

pub(super) fn requires_saved_loader(root: &Path, id: &str) -> Result<bool, String> {
    let directory = match real_path(root, &suite_dir(id), true) {
        Ok(path) => path,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("cannot inspect suite directory".into()),
    };
    match fs::symlink_metadata(directory.join("verification.json")) {
        Ok(_) => return Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(_) => return Err("cannot inspect verification sidecar".into()),
    }
    match fs::symlink_metadata(directory.join("approval.json")) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(manifest(root, id)
            .ok()
            .and_then(|bytes| identity(&bytes, id).ok())
            .is_some_and(|h| h.approved || h.direct_http)),
        Err(_) => Err("cannot inspect approval sidecar".into()),
    }
}

pub(crate) fn saved_identity(root: &Path, id: &str) -> Result<Identity, &'static str> {
    let bytes = manifest(root, id)?;
    let h = identity(&bytes, id)?;
    match h.kind {
        Kind::Command => {
            let suite: Suite = recipe(&bytes, &h, id)?;
            if suite.scenarios.is_empty() {
                return Err("command suite must contain scenarios");
            }
            let mut ids = BTreeSet::new();
            for scenario in suite.scenarios {
                insert_id(&mut ids, &scenario.id, "scenario")
                    .map_err(|_| "invalid or duplicate scenario ID")?;
                scenario
                    .replay
                    .validate()
                    .map_err(|_| "invalid command replay declaration")?;
            }
        }
        Kind::Http => {
            super::http::validate_suite(recipe(&bytes, &h, id)?, id)
                .map_err(|_| "invalid HTTP scenario or step")?;
        }
        Kind::Browser => {
            super::browser::BrowserSuite::parse(&bytes, id)
                .map_err(|_| "invalid browser manifest")?;
        }
    }
    Ok(h)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope<T> {
    version: u32,
    id: String,
    kind: Kind,
    recipe: T,
}

fn recipe<T: DeserializeOwned>(
    bytes: &[u8],
    identity: &Identity,
    id: &str,
) -> Result<T, &'static str> {
    let invalid = "invalid suite recipe";
    if !identity.approved {
        return serde_json::from_slice(bytes).map_err(|_| invalid);
    }
    let envelope: Envelope<T> = serde_json::from_slice(bytes).map_err(|_| invalid)?;
    if envelope.version != if identity.verified { 4 } else { 3 }
        || envelope.kind != identity.kind
        || envelope.id != id
    {
        return Err(invalid);
    }
    Ok(envelope.recipe)
}

pub enum Resolved {
    Command(LoadedSuite),
    Http(super::http::HttpSuite, url::Url),
    Browser(super::browser::BrowserSuite, super::browser::BrowserBinding),
}

fn materialize(
    inputs: &Inputs<'_>,
    id: &str,
    bytes: &[u8],
    h: &Identity,
    binding: &Binding,
) -> Result<(Resolved, BTreeSet<String>), &'static str> {
    if h.kind != binding.kind() {
        return Err("binding does not match suite kind");
    }
    match binding {
        Binding::Command { profile } => {
            let suite = recipe(bytes, h, id)?;
            let project: Project = serde_json::from_slice(
                &inputs
                    .bytes(PROJECT)
                    .map_err(|_| "cannot read project.json")?,
            )
            .map_err(|_| "invalid project.json")?;
            if !project.profiles.iter().any(|p| &p.id == profile) {
                return Err("unknown profile");
            }
            let (mut suite, required) = validate_command(inputs, id, profile, suite, project)
                .map_err(|_| "invalid command suite, plan, profile, or executable input")?;
            if h.verified && !matches!(suite.profile, super::RuntimeProfile::Managed { .. }) {
                return Err("verified command requires a managed profile with cleanup");
            }
            suite.verified = h.verified;
            Ok((Resolved::Command(suite), required))
        }
        Binding::Http { url } => {
            let url = super::http::base_url(url).map_err(|_| "invalid HTTP base URL")?;
            let suite = super::http::validate_suite(recipe(bytes, h, id)?, id)
                .map_err(|_| "invalid HTTP scenario or step")?;
            Ok((Resolved::Http(suite, url), BTreeSet::new()))
        }
        Binding::Browser { url, fixture } => {
            let suite = super::browser::BrowserSuite::parse(bytes, id).map_err(|_| {
                if h.verified {
                    "invalid V4 browser manifest; use literal paths and read-only actions"
                } else {
                    "invalid browser manifest"
                }
            })?;
            let binding = suite
                .resolve_binding(Some(url), Some(fixture))
                .map_err(|_| "browser binding does not match fixture manifest")?;
            Ok((Resolved::Browser(suite, binding), BTreeSet::new()))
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
    if !header.approved {
        return Err("candidate must use a version-3 or version-4 envelope");
    }
    let (_, mut required) = materialize(inputs, id, &bytes, &header, binding)?;
    required.insert(path);
    Ok(required)
}

pub(crate) fn verified_candidate(
    inputs: &Inputs<'_>,
    bytes: &[u8],
    id: &str,
    binding: &Binding,
) -> Result<Resolved, &'static str> {
    let h = identity(bytes, id)?;
    if !h.verified {
        return Err("staged verification requires version 4");
    }
    materialize(inputs, id, bytes, &h, binding).map(|(resolved, _)| resolved)
}

fn sidecar(h: &Identity) -> &'static str {
    if h.verified {
        "verification.json"
    } else {
        "approval.json"
    }
}

fn saved_approval(
    root: &Path,
    id: &str,
    h: &Identity,
    binding: &Binding,
) -> Result<Option<Approval>, &'static str> {
    let directory = suite_dir(id);
    let path = format!("{directory}/{}", sidecar(h));
    let approval = match real_path(root, &path, false) {
        Ok(path) => fs::read(path).map_err(|_| "cannot read approval sidecar")?,
        Err(e) if e.kind() == io::ErrorKind::NotFound && !h.approved => {
            if !matches!(fs::symlink_metadata(root.join(&directory).join("verification.json")), Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                return Err("verification sidecar requires a version-4 manifest");
            }
            return Ok(None);
        }
        Err(_) if h.verified => return Err("missing or unsafe verification sidecar"),
        Err(_) => return Err("missing or unsafe approval sidecar"),
    };
    let approval: Approval =
        serde_json::from_slice(&approval).map_err(|_| "invalid approval sidecar")?;
    if approval.version != 1
        || approval.revision == 0
        || approval.plan.trim().is_empty()
        || approval.reference.trim().is_empty()
        || !valid_receipt(h, &approval)
    {
        return Err("invalid approval version, revision, plan, or reference");
    }
    if &approval.binding != binding {
        return Err("supplied binding does not match the approved binding");
    }
    Ok(Some(approval))
}

fn valid_receipt(h: &Identity, approval: &Approval) -> bool {
    match &approval.fixture_policy {
        Some(policy) => h.verified && is_hex_id(policy, 64) && is_hex_id(&approval.reference, 32),
        None => !h.verified,
    }
}

fn verify_approval(
    inputs: &Inputs<'_>,
    id: &str,
    h: &Identity,
    approval: &Approval,
    (manifest_bytes, mut required): (&[u8], BTreeSet<String>),
) -> Result<(), &'static str> {
    let directory = suite_dir(id);
    let manifest = format!("{directory}/suite.json");
    required.insert(manifest.clone());
    if !required.is_subset(&approval.files) {
        return Err("approval omits required executable or manifest inputs");
    }
    if h.verified
        && approval
            .files
            .contains(&format!("{directory}/verification.json"))
    {
        return Err("verification sidecar cannot cover itself");
    }
    if h.approved {
        check_candidate_tree(
            &inputs.root.join(&directory),
            &directory,
            &approval.files,
            Some(sidecar(h)),
        )?;
    }
    let files = covered_files(inputs, id, &approval.files)?;
    let digest = revision_digest(id, approval, &files);
    let digest = match &approval.fixture_policy {
        Some(policy) => verification_digest(&digest, policy, &approval.reference),
        None => digest,
    };
    if files[&manifest].bytes != manifest_bytes
        || (h.kind == Kind::Command
            && files[&format!("{directory}/plan.md")].bytes != approval.plan.as_bytes())
        || digest != approval.digest
    {
        return Err(if h.verified {
            "suite bytes do not match the verified revision"
        } else {
            "suite bytes do not match the approved revision"
        });
    }
    Ok(())
}

pub(crate) fn preflight(
    root: &Path,
    id: &str,
    bindings: &Bindings,
) -> Result<Resolved, &'static str> {
    validate_id(id).map_err(|_| "invalid suite ID")?;
    let bytes = manifest(root, id)?;
    let h = identity(&bytes, id)?;
    if h.direct_http {
        let directory = root.join(suite_dir(id));
        if ["approval.json", "verification.json"].iter().any(|name| {
            !matches!(fs::symlink_metadata(directory.join(name)), Err(e) if e.kind() == io::ErrorKind::NotFound)
        }) {
            return Err("direct HTTP suites do not use a sidecar");
        }
        return super::http::direct_suite(&bytes, id, bindings.url.as_deref());
    }
    let mut binding = match h.kind {
        Kind::Command => Binding::Command {
            profile: bindings
                .profile
                .clone()
                .ok_or("command suite requires --profile")?,
        },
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
    let approval = saved_approval(root, id, &h, &binding)?;
    let inputs = if approval.is_none() {
        Inputs::legacy(root)
    } else {
        Inputs::saved(root)
    };
    let (resolved, required) = materialize(&inputs, id, &bytes, &h, &binding)?;
    if let Some(approval) = approval {
        verify_approval(&inputs, id, &h, &approval, (&bytes, required))?;
    }
    Ok(resolved)
}

fn program_name(command: &CommandSpec) -> Result<String, String> {
    command
        .program
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| "command path must be UTF-8".into())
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
