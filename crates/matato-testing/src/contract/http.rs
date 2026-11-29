use super::{MAX_TIMEOUT_MS, load, validate_id};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use ureq::http::Method;
use url::Url;

pub mod socket;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpSuite {
    version: u32,
    pub id: String,
    kind: Option<String>,
    base_url: Option<String>,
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
    #[serde(default, rename = "description")]
    _description: serde::de::IgnoredAny,
    pub steps: Vec<ScenarioStep>,
    pub cleanup: Option<Step>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum ScenarioStep {
    Http(Box<Step>),
    Socket(socket::SocketStep),
}

impl ScenarioStep {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Http(step) => &step.id,
            Self::Socket(step) => &step.id,
        }
    }

    fn capture(&self) -> Option<&Capture> {
        match self {
            Self::Http(step) => step.capture.as_ref(),
            Self::Socket(step) => step.capture(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    #[serde(default, rename = "description")]
    _description: serde::de::IgnoredAny,
    #[serde(deserialize_with = "method")]
    pub method: Method,
    #[serde(default)]
    pub path: String,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub query: Vec<(String, String)>,
    #[serde(default, deserialize_with = "json_body")]
    pub body: Option<Value>,
    pub body_text: Option<String>,
    pub body_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub body_captures: BTreeMap<String, String>,
    pub poll: Option<Poll>,
    #[serde(skip)]
    pub(crate) direct: bool,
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
pub struct Poll {
    pub timeout_ms: u64,
    pub interval_ms: u64,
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

pub(super) fn direct_suite(
    bytes: &[u8],
    id: &str,
    override_url: Option<&str>,
) -> Result<super::Resolved, &'static str> {
    let suite = serde_json::from_slice(bytes).map_err(|_| "invalid direct HTTP manifest")?;
    let suite = validate_suite(suite, id).map_err(|_| "invalid HTTP scenario or step")?;
    let url = base_url(
        override_url
            .or(suite.base_url.as_deref())
            .unwrap_or_default(),
    )
    .map_err(|_| "invalid HTTP base URL")?;
    Ok(super::Resolved::Http(suite, url))
}

pub(super) fn validate_suite(mut suite: HttpSuite, id: &str) -> Result<HttpSuite, String> {
    let direct = suite.version == 5;
    if suite.id != id || suite.scenarios.is_empty() {
        return Err("HTTP suite must have a matching ID and at least one scenario".into());
    }
    if direct {
        if suite.kind.as_deref() != Some("http") || suite.approval.is_some() {
            return Err("direct HTTP suites require kind http and no approval".into());
        }
        base_url(suite.base_url.as_deref().ok_or("missing base_url")?)?;
    } else if suite.version != 2 || suite.kind.is_some() || suite.base_url.is_some() {
        return Err("invalid legacy HTTP suite".into());
    }
    if let Some(approval) = &suite.approval
        && (approval.revision == 0
            || approval.reference.trim().is_empty()
            || approval.plan.trim().is_empty())
    {
        return Err("approval requires a positive revision, reference, and plan".into());
    }
    let mut ids = BTreeSet::new();
    for scenario in &mut suite.scenarios {
        scenario
            .validate(direct)
            .map_err(|e| format!("scenario {}: {e}", scenario.id))?;
        unique(&mut ids, &scenario.id)?;
    }
    Ok(suite)
}

impl HttpScenario {
    fn validate(&mut self, direct: bool) -> Result<(), String> {
        if self.steps.is_empty() {
            return Err("scenario must contain at least one step".into());
        }
        let mut ids = BTreeSet::new();
        let mut captures = BTreeSet::new();
        let mut sockets = BTreeSet::new();
        for step in &mut self.steps {
            match step {
                ScenarioStep::Http(step) => step.validate_mode(direct, &captures),
                ScenarioStep::Socket(step) if direct => step.validate(&mut sockets, &captures),
                ScenarioStep::Socket(_) => Err("WebSocket steps require version 5".into()),
            }
            .map_err(|e| format!("step {}: {e}", step.id()))?;
            unique(&mut ids, step.id())?;
            if let Some(capture) = step.capture() {
                unique(&mut captures, &capture.name)?;
            }
        }
        let Some(cleanup) = &mut self.cleanup else {
            return Ok(());
        };
        unique(&mut ids, &cleanup.id)?;
        cleanup.validate_mode(direct, &captures)?;
        if let Some(capture) = &cleanup.capture {
            unique(&mut captures, &capture.name)?;
        }
        cleanup.validate_cleanup()
    }
}

impl Step {
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        self.path
            .trim_start_matches('/')
            .split('/')
            .filter(|segment| !segment.is_empty())
    }

    fn validate_mode(&mut self, direct: bool, captures: &BTreeSet<&str>) -> Result<(), String> {
        self.direct = direct;
        if !direct && self.body == Some(Value::Null) {
            self.body = None;
        }
        self.validate(captures)
    }

    fn validate_cleanup(&self) -> Result<(), String> {
        let invalid = if self.direct {
            self.poll.is_some()
        } else {
            self.method != Method::DELETE || !self.segments().any(|part| variable(part).is_some())
        };
        if invalid || self.precondition {
            return Err("invalid cleanup request".into());
        }
        Ok(())
    }

    fn validate(&self, captures: &BTreeSet<&str>) -> Result<(), String> {
        self.validate_target(captures)?;
        if self.direct {
            self.validate_options(captures)?;
        } else if !self.legacy_options() {
            return Err("direct HTTP options require version 5".into());
        }
        if !(200..=599).contains(&self.status) || !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err("invalid HTTP status or timeout_ms".into());
        }
        if !self.direct && self.precondition && (self.method != Method::GET || self.body.is_some())
        {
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

    fn validate_target(&self, captures: &BTreeSet<&str>) -> Result<(), String> {
        if let Some(url) = &self.url {
            if !self.direct || !self.path.is_empty() {
                return Err("absolute url requires version 5 and no path".into());
            }
            let url = Url::parse(url).map_err(|_| "invalid request URL")?;
            base_url(&url[..url::Position::AfterPath])?;
            return if url.fragment().is_none() {
                Ok(())
            } else {
                Err("request URL cannot contain a fragment".into())
            };
        }
        if !self.path.starts_with('/')
            || self.path.contains(['?', '#', '\\', '\r', '\n'])
            || (!self.direct && self.path.contains("//"))
        {
            return Err("invalid HTTP path".into());
        }
        for segment in self.segments() {
            match variable(segment) {
                Some(name) if captures.contains(name) => (),
                None if self.direct || path_segment(segment) => (),
                _ => return Err("path contains an invalid segment or unknown capture".into()),
            }
        }
        Ok(())
    }

    fn validate_options(&self, captures: &BTreeSet<&str>) -> Result<(), String> {
        let bodies = [
            self.body.is_some(),
            self.body_text.is_some(),
            self.body_bytes.is_some(),
        ];
        if bodies.into_iter().filter(|present| *present).count() > 1 {
            return Err("specify one request body".into());
        }
        if self.body_captures.iter().any(|(field, name)| {
            !captures.contains(name.as_str())
                || self
                    .body
                    .as_ref()
                    .and_then(|body| body.pointer(field))
                    .is_none()
        }) {
            return Err(
                "body_captures must point to an existing JSON field and earlier capture".into(),
            );
        }
        if self
            .headers
            .iter()
            .any(|(name, value)| !valid_header(name, value))
        {
            return Err("invalid HTTP request header".into());
        }
        if let Some(poll) = &self.poll
            && (!(1..=MAX_TIMEOUT_MS).contains(&poll.timeout_ms)
                || !(1..=poll.timeout_ms).contains(&poll.interval_ms))
        {
            return Err("invalid poll timeout_ms or interval_ms".into());
        }
        Ok(())
    }

    fn legacy_options(&self) -> bool {
        matches!(
            self.method,
            Method::GET | Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        ) && self.headers.is_empty()
            && self.query.is_empty()
            && self.body_text.is_none()
            && self.body_bytes.is_none()
            && self.body_captures.is_empty()
            && self.poll.is_none()
    }

    fn valid_capture(&self, capture: &Capture) -> bool {
        (self.direct || self.method == Method::POST)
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

fn json_body<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

fn method<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Method, D::Error> {
    String::deserialize(deserializer)?
        .parse()
        .map_err(serde::de::Error::custom)
}

fn valid_header(name: &str, value: &str) -> bool {
    ureq::http::HeaderName::from_bytes(name.as_bytes()).is_ok()
        && ureq::http::HeaderValue::from_str(value).is_ok()
}
