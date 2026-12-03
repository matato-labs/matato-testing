use super::{MAX_TIMEOUT_MS, validate_id};
use crate::parallel::RunMode;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use ureq::http::Method;
use url::Url;

pub(crate) mod auth;
pub mod socket;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpSuite {
    version: u32,
    pub id: String,
    kind: Option<String>,
    base_url: Option<String>,
    #[serde(default, deserialize_with = "auth::present")]
    authentication: Option<Vec<auth::Identity>>,
    pub scenarios: Vec<HttpScenario>,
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

    pub(crate) fn as_http(&self) -> Option<&Step> {
        match self {
            Self::Http(step) => Some(step.as_ref()),
            Self::Socket(_) => None,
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
    #[serde(default, deserialize_with = "auth::present")]
    pub(crate) auth: Option<auth::AuthRef>,
    #[serde(default)]
    pub query: Vec<(String, String)>,
    #[serde(default, deserialize_with = "json_body")]
    pub body: Option<Value>,
    pub body_text: Option<String>,
    pub body_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub body_captures: BTreeMap<String, String>,
    pub poll: Option<Poll>,
    pub(crate) repeat: Option<Repeat>,
    pub status: u16,
    pub text: Option<String>,
    #[serde(default, deserialize_with = "json_body")]
    pub expect_body: Option<Value>,
    #[serde(default)]
    pub json: BTreeMap<String, Value>,
    pub capture: Option<Capture>,
    #[serde(default)]
    pub precondition: bool,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
}

const MAX_REPEAT: usize = 100;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Repeat {
    pub count: usize,
    #[serde(default)]
    pub mode: RunMode,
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

pub(super) fn resolve_direct(
    suite: HttpSuite,
    override_url: Option<&str>,
) -> Result<super::Resolved, &'static str> {
    let url = base_url(
        override_url
            .or(suite.base_url.as_deref())
            .unwrap_or_default(),
    )
    .map_err(|_| "invalid HTTP base URL")?;
    Ok(super::Resolved::Http(suite, url))
}

pub(crate) fn validate_suite(suite: &HttpSuite, id: &str, verified: bool) -> Result<(), String> {
    let direct = !verified;
    if suite.id != id || suite.scenarios.is_empty() {
        return Err("HTTP suite must have a matching ID and at least one scenario".into());
    }
    if direct {
        if suite.version != 5 || suite.kind.as_deref() != Some("http") {
            return Err("invalid direct HTTP manifest".into());
        }
        base_url(suite.base_url.as_deref().ok_or("missing base_url")?)?;
    } else if suite.version != 2
        || suite.kind.is_some()
        || suite.base_url.is_some()
        || suite.authentication.is_some()
    {
        return Err("invalid verified HTTP recipe".into());
    }
    let mut identities = BTreeSet::new();
    for identity in suite.authentication.iter().flatten() {
        identity.validate()?;
        if !identities.insert(identity.key()) {
            return Err("duplicate authentication identity".into());
        }
    }
    let mut ids = BTreeSet::new();
    for scenario in &suite.scenarios {
        scenario
            .validate(direct)
            .map_err(|e| format!("scenario {}: {e}", scenario.id))?;
        unique(&mut ids, &scenario.id)?;
        if scenario.auth_keys().any(|key| !identities.contains(&key)) {
            return Err("unknown authentication identity".into());
        }
    }
    Ok(())
}

impl HttpSuite {
    pub(crate) fn authentication(&self) -> &[auth::Identity] {
        self.authentication.as_deref().unwrap_or_default()
    }

    pub(crate) fn is_direct(&self) -> bool {
        self.version == 5 && self.kind.as_deref() == Some("http")
    }

    pub(crate) fn has_authentication_config(&self) -> bool {
        self.authentication.is_some()
            || self
                .scenarios
                .iter()
                .any(|scenario| scenario.auth_keys().next().is_some())
    }

    pub(crate) fn retain_scenario(&mut self, id: &str) -> bool {
        self.scenarios.retain(|scenario| scenario.id == id);
        if let Some(identities) = &mut self.authentication {
            let keys: BTreeSet<_> = self
                .scenarios
                .iter()
                .flat_map(HttpScenario::auth_keys)
                .collect();
            identities.retain(|identity| keys.contains(&identity.key()));
        }
        !self.scenarios.is_empty()
    }
}

impl HttpScenario {
    pub(crate) fn auth_steps(&self) -> impl Iterator<Item = (&Step, &auth::AuthRef)> {
        self.steps
            .iter()
            .filter_map(ScenarioStep::as_http)
            .chain(self.cleanup.iter())
            .filter_map(|step| Some((step, step.auth.as_ref()?)))
    }

    pub(crate) fn auth_keys(&self) -> impl Iterator<Item = auth::IdentityKey<'_>> {
        self.auth_steps().map(|(_, reference)| reference.key())
    }

    fn validate(&self, direct: bool) -> Result<(), String> {
        if self.steps.is_empty() {
            return Err("scenario must contain at least one step".into());
        }
        let mut ids = BTreeSet::new();
        let mut captures = BTreeSet::new();
        let mut sockets = BTreeSet::new();
        for step in &self.steps {
            match step {
                ScenarioStep::Http(step) => step.validate(direct, &captures),
                ScenarioStep::Socket(step) if direct => step.validate(&mut sockets, &captures),
                ScenarioStep::Socket(_) => Err("WebSocket steps require a direct suite".into()),
            }
            .map_err(|e| format!("step {}: {e}", step.id()))?;
            unique(&mut ids, step.id())?;
            if let Some(capture) = step.capture() {
                unique(&mut captures, &capture.name)?;
            }
        }
        let Some(cleanup) = &self.cleanup else {
            return Ok(());
        };
        unique(&mut ids, &cleanup.id)?;
        cleanup.validate(direct, &captures)?;
        if let Some(capture) = &cleanup.capture {
            unique(&mut captures, &capture.name)?;
        }
        cleanup.validate_cleanup(direct)
    }
}

impl Step {
    pub fn segments(&self) -> impl Iterator<Item = &str> {
        segments(&self.path)
    }

    fn validate_cleanup(&self, direct: bool) -> Result<(), String> {
        let invalid = if direct {
            self.poll.is_some() || self.repeat.is_some()
        } else {
            self.method != Method::DELETE || !self.segments().any(|part| variable(part).is_some())
        };
        if invalid || self.precondition {
            return Err("invalid cleanup request".into());
        }
        Ok(())
    }

    fn validate(&self, direct: bool, captures: &BTreeSet<&str>) -> Result<(), String> {
        self.validate_target(direct, captures)?;
        if direct {
            self.validate_options(captures)?;
        } else if !self.verified_options() {
            return Err("HTTP option is not allowed in a verified recipe".into());
        }
        if !(200..=599).contains(&self.status) || !(1..=MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            return Err("invalid HTTP status or timeout_ms".into());
        }
        if !direct && self.precondition && (self.method != Method::GET || self.body.is_some()) {
            return Err("preconditions must use GET without a body".into());
        }
        if self.text.is_some()
            && (!self.json.is_empty() || self.expect_body.is_some() || self.capture.is_some())
        {
            return Err("text cannot be combined with JSON checks or a capture".into());
        }
        if !self
            .capture
            .as_ref()
            .is_none_or(|capture| self.valid_capture(direct, capture))
        {
            return Err("captures require a JSON Pointer and a successful POST".into());
        }
        if !self.json.keys().all(|key| pointer(key)) {
            return Err("json keys must be JSON Pointers".into());
        }
        Ok(())
    }

    fn validate_target(&self, direct: bool, captures: &BTreeSet<&str>) -> Result<(), String> {
        if let Some(url) = &self.url {
            if !direct || !self.path.is_empty() {
                return Err("absolute url requires a direct suite and no path".into());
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
            || (!direct && self.path.contains("//"))
        {
            return Err("invalid HTTP path".into());
        }
        for segment in self.segments() {
            match variable(segment) {
                Some(name) if captures.contains(name) => (),
                None if direct || path_segment(segment) => (),
                _ => return Err("path contains an invalid segment or unknown capture".into()),
            }
        }
        Ok(())
    }

    fn validate_options(&self, captures: &BTreeSet<&str>) -> Result<(), String> {
        if let Some(repeat) = &self.repeat
            && (!(1..=MAX_REPEAT).contains(&repeat.count)
                || self.capture.is_some()
                || self.poll.is_some())
        {
            return Err("repeat requires count 1–100 and cannot use capture or poll".into());
        }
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
        if self.auth.is_some() && self.has_auth_header_conflict() {
            return Err("auth cannot be combined with Authorization or Host headers".into());
        }
        if let Some(poll) = &self.poll
            && (!(1..=MAX_TIMEOUT_MS).contains(&poll.timeout_ms)
                || !(1..=poll.timeout_ms).contains(&poll.interval_ms))
        {
            return Err("invalid poll timeout_ms or interval_ms".into());
        }
        Ok(())
    }

    pub(crate) fn has_auth_header_conflict(&self) -> bool {
        self.headers.iter().any(|(name, _)| {
            name.eq_ignore_ascii_case("authorization") || name.eq_ignore_ascii_case("host")
        })
    }

    fn verified_options(&self) -> bool {
        self.auth.is_none()
            && matches!(
                self.method,
                Method::GET | Method::POST | Method::PUT | Method::PATCH | Method::DELETE
            )
            && self.headers.is_empty()
            && self.query.is_empty()
            && self.body_text.is_none()
            && self.body_bytes.is_none()
            && self.body_captures.is_empty()
            && self.poll.is_none()
            && self.repeat.is_none()
            && self.expect_body.is_none()
    }

    fn valid_capture(&self, direct: bool, capture: &Capture) -> bool {
        (direct || self.method == Method::POST)
            && (200..300).contains(&self.status)
            && pointer(&capture.pointer)
    }
}

fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.trim_start_matches('/')
        .split('/')
        .filter(|segment| !segment.is_empty())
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
