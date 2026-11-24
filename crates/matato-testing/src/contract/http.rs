use super::{MAX_TIMEOUT_MS, load, validate_id};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use ureq::http::Method;
use url::Url;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpSuite {
    version: u32,
    pub id: String,
    pub scenarios: Vec<HttpScenario>,
    approval: Option<Approval>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    revision: u32,
    reference: String,
    plan: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpScenario {
    pub id: String,
    pub steps: Vec<Step>,
    pub cleanup: Option<Step>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    #[serde(deserialize_with = "method")]
    pub method: Method,
    pub path: String,
    pub body: Option<Value>,
    pub status: u16,
    pub text: Option<String>,
    #[serde(default)]
    pub json: BTreeMap<String, Value>,
    pub capture: Option<Capture>,
    #[serde(default)]
    pub precondition: bool,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub name: String,
    pub pointer: String,
}

pub fn load_suite(
    root: &Path,
    id: &str,
    target: &str,
) -> Result<(PathBuf, HttpSuite, Url), String> {
    validate_id(id)?;
    let url = base_url(target)?;
    let root = load::project_root(root)?;
    if load::requires_saved_loader(&root, id)? {
        return match load::preflight(
            &root,
            id,
            &super::Bindings {
                url: Some(target.into()),
                ..Default::default()
            },
        )? {
            super::Resolved::Http(suite, url) => Ok((root, suite, url)),
            _ => Err("expected an HTTP suite".into()),
        };
    }
    let suite: HttpSuite = load::json(&root, &format!(".matato-testing/suites/{id}/suite.json"))?;
    Ok((root, validate_suite(suite, id)?, url))
}

pub(super) fn base_url(target: &str) -> Result<Url, String> {
    let url = Url::parse(target).map_err(|_| "target must be an absolute HTTP(S) URL")?;
    if !matches!(url.scheme(), "http" | "https")
        || !target.starts_with(&format!("{}://", url.scheme()))
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || target.contains(['\\', ' ', '\n', '\r', '\t'])
    {
        return Err(
            "target must be an HTTP(S) base URL without credentials, query, or fragment".into(),
        );
    }
    Ok(url)
}

pub(super) fn validate_suite(suite: HttpSuite, id: &str) -> Result<HttpSuite, String> {
    if suite.version != 2 || suite.id != id || suite.scenarios.is_empty() {
        return Err(
            "HTTP suite must have version 2, a matching ID, and at least one scenario".into(),
        );
    }
    if let Some(approval) = &suite.approval
        && (approval.revision == 0
            || approval.reference.trim().is_empty()
            || approval.plan.trim().is_empty())
    {
        return Err("approval requires a positive revision, reference, and plan".into());
    }
    let mut ids = BTreeSet::new();
    for scenario in &suite.scenarios {
        unique(&mut ids, &scenario.id)?;
        scenario
            .validate()
            .map_err(|e| format!("scenario {}: {e}", scenario.id))?;
    }
    Ok(suite)
}

impl HttpScenario {
    fn validate(&self) -> Result<(), String> {
        if self.steps.is_empty() {
            return Err("scenario must contain at least one step".into());
        }
        let mut ids = BTreeSet::new();
        let mut captures = BTreeSet::new();
        for step in self.steps.iter().chain(self.cleanup.iter()) {
            unique(&mut ids, &step.id)?;
            step.validate(&captures)
                .map_err(|e| format!("step {}: {e}", step.id))?;
            if let Some(capture) = &step.capture {
                unique(&mut captures, &capture.name)?;
            }
        }
        if let Some(cleanup) = &self.cleanup
            && (cleanup.method != Method::DELETE
                || cleanup.precondition
                || !cleanup
                    .segments()
                    .any(|segment| variable(segment).is_some()))
        {
            return Err("cleanup must DELETE a resource using a captured ID".into());
        }
        Ok(())
    }
}

impl Step {
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.path[1..]
            .split('/')
            .filter(|segment| !segment.is_empty())
    }

    fn validate(&self, captures: &BTreeSet<&str>) -> Result<(), String> {
        if !self.path.starts_with('/') || self.path.contains("//") {
            return Err("path must start with one slash and have no empty segments".into());
        }
        for segment in self.segments() {
            match variable(segment) {
                Some(name) if captures.contains(name) => (),
                None if path_segment(segment) => (),
                _ => return Err("path contains an invalid segment or unknown capture".into()),
            }
        }
        if !(200..=599).contains(&self.status) || !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err("invalid HTTP status or timeout_ms".into());
        }
        if self.precondition && (self.method != Method::GET || self.body.is_some()) {
            return Err("preconditions must use GET without a body".into());
        }
        if self.text.is_some() && (!self.json.is_empty() || self.capture.is_some()) {
            return Err("text cannot be combined with JSON checks or a capture".into());
        }
        if !self
            .capture
            .as_ref()
            .is_none_or(|capture| self.valid_capture(capture))
        {
            return Err("captures require a JSON Pointer and a successful POST".into());
        }
        if !self.json.keys().all(|key| pointer(key)) {
            return Err("json keys must be JSON Pointers".into());
        }
        Ok(())
    }

    fn valid_capture(&self, capture: &Capture) -> bool {
        self.method == Method::POST
            && (200..300).contains(&self.status)
            && pointer(&capture.pointer)
    }
}

pub fn variable(segment: &str) -> Option<&str> {
    segment.strip_prefix('{')?.strip_suffix('}')
}

pub(crate) fn literal_path(path: &str) -> bool {
    path == "/"
        || path
            .strip_prefix('/')
            .is_some_and(|rest| rest.split('/').all(path_segment))
}

pub fn path_segment(segment: &str) -> bool {
    !matches!(segment, "" | "." | "..")
        && segment
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

fn unique<'a>(ids: &mut BTreeSet<&'a str>, id: &'a str) -> Result<(), String> {
    validate_id(id)?;
    ids.insert(id)
        .then_some(())
        .ok_or_else(|| format!("duplicate ID: {id}"))
}

fn pointer(value: &str) -> bool {
    (value.is_empty() || value.starts_with('/'))
        && value
            .split('~')
            .skip(1)
            .all(|suffix| suffix.starts_with(['0', '1']))
}

fn default_timeout() -> u64 {
    5_000
}

fn method<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Method, D::Error> {
    match String::deserialize(deserializer)?.as_str() {
        "GET" => Ok(Method::GET),
        "POST" => Ok(Method::POST),
        "PUT" => Ok(Method::PUT),
        "PATCH" => Ok(Method::PATCH),
        "DELETE" => Ok(Method::DELETE),
        _ => Err(serde::de::Error::custom("unsupported HTTP method")),
    }
}
