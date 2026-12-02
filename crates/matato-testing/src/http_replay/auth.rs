use super::{BODY_LIMIT, read_body, resolve_endpoint, send};
use crate::{
    contract::http::{
        HttpScenario, HttpSuite, Step,
        auth::{IdentityKey, Input, Login, Source, json_env},
    },
    evidence::{
        Diagnostic, Evidence, Phase, SafeValue, StepEvidence, StepKey, StepPayload, StepStatus,
    },
    runtime,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    time::{Duration, Instant},
};
use ureq::http::{HeaderValue, Request, header};
use url::{Host, Url, form_urlencoded};

pub(super) struct Context<'a> {
    pub target: &'a Url,
    tokens: BTreeMap<IdentityKey<'a>, HeaderValue>,
}

impl<'a> Context<'a> {
    pub fn prepare(
        suite: &'a HttpSuite,
        target: &'a Url,
        scenarios: &[&HttpScenario],
        single: bool,
        evidence: &mut Evidence,
    ) -> Result<Self, Diagnostic> {
        let declared = suite.authentication();
        let required: BTreeSet<_> = scenarios
            .iter()
            .flat_map(|scenario| scenario.auth_keys())
            .collect();
        if (!declared.is_empty() || !required.is_empty()) && !suite.supports_authentication() {
            return Err(Diagnostic::InvalidManifest);
        }
        let available: BTreeSet<_> = declared.iter().map(|identity| identity.key()).collect();
        if !required.is_subset(&available) {
            return Err(Diagnostic::InvalidManifest);
        }
        let mut context = Self {
            target,
            tokens: BTreeMap::new(),
        };
        context.check_destinations(suite, scenarios, evidence)?;
        let mut plans = Vec::new();
        for identity in declared
            .iter()
            .filter(|identity| !single || required.contains(&identity.key()))
        {
            check_cancelled()?;
            let started = Instant::now();
            match Pending::prepare(&identity.source, target) {
                Ok(plan) => plans.push((identity.key(), plan, started.elapsed())),
                Err(error) => {
                    record(
                        evidence,
                        StepKey::authentication(&suite.id, identity.key()),
                        started.elapsed(),
                        Err(error),
                        None,
                    );
                    return Err(error);
                }
            }
        }
        for (key, plan, preparation_time) in plans {
            check_cancelled()?;
            let mut http_status = None;
            let started = Instant::now();
            let result = match plan {
                Pending::Token(token) => Ok(token),
                Pending::Login(plan) => plan.acquire(&mut http_status),
            };
            record(
                evidence,
                StepKey::authentication(&suite.id, key),
                preparation_time + started.elapsed(),
                result.as_ref().map(|_| ()).map_err(|error| *error),
                http_status,
            );
            context.tokens.insert(key, result?);
        }
        Ok(context)
    }

    fn check_destinations(
        &self,
        suite: &HttpSuite,
        scenarios: &[&HttpScenario],
        evidence: &mut Evidence,
    ) -> Result<(), Diagnostic> {
        for (step, reference) in scenarios.iter().flat_map(|scenario| scenario.auth_steps()) {
            let started = Instant::now();
            // Captures can replace path segments, but they cannot change the URL origin.
            let destination = match step.url.as_deref() {
                Some(absolute) => Url::parse(absolute)
                    .map_err(|_| Diagnostic::AuthDestination)
                    .and_then(|url| self.check_destination(step, &url)),
                None => self.check_destination(step, self.target),
            };
            if let Err(error) = destination {
                record(
                    evidence,
                    StepKey::authentication(&suite.id, reference.key()),
                    started.elapsed(),
                    Err(error),
                    None,
                );
                return Err(error);
            }
        }
        Ok(())
    }

    fn check_destination(&self, step: &Step, url: &Url) -> Result<(), Diagnostic> {
        if !allowed_transport(url)
            || url.origin() != self.target.origin()
            || step.has_auth_header_conflict()
        {
            return Err(Diagnostic::AuthDestination);
        }
        Ok(())
    }

    pub fn bearer<'b>(
        &'b self,
        step: &'b Step,
        url: &Url,
    ) -> Result<Option<&'b HeaderValue>, Diagnostic> {
        let Some(reference) = &step.auth else {
            return Ok(None);
        };
        self.check_destination(step, url)?;
        self.tokens
            .get(&reference.key())
            .map(Some)
            .ok_or(Diagnostic::AuthToken)
    }
}

fn check_cancelled() -> Result<(), Diagnostic> {
    if runtime::is_cancelled() {
        Err(Diagnostic::Cancelled)
    } else {
        Ok(())
    }
}

fn allowed_transport(url: &Url) -> bool {
    url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && match (url.scheme(), url.host()) {
            ("https", _) => true,
            ("http", Some(Host::Ipv4(address))) => address.is_loopback(),
            ("http", Some(Host::Ipv6(address))) => address.is_loopback(),
            _ => false,
        }
}

fn record(
    evidence: &mut Evidence,
    key: StepKey,
    elapsed: Duration,
    result: Result<(), Diagnostic>,
    http_status: Option<u16>,
) {
    evidence.record(StepEvidence {
        key,
        phase: Phase::Setup,
        elapsed: Some(elapsed),
        status: if result.is_ok() {
            StepStatus::Pass
        } else {
            StepStatus::Blocked
        },
        detail: result.err().map(SafeValue::Diagnostic),
        expected: None,
        actual: None,
        payload: StepPayload::Authentication { http_status },
    });
}

enum Pending<'a> {
    Token(HeaderValue),
    Login(Box<LoginPlan<'a>>),
}

struct LoginPlan<'a> {
    request: Request<Vec<u8>>,
    status: u16,
    timeout: Duration,
    pointer: &'a str,
}

impl<'a> Pending<'a> {
    fn prepare(source: &'a Source, target: &Url) -> Result<Self, Diagnostic> {
        match source {
            Source::Env { var } => bearer_value(&read_env(var)?).map(Self::Token),
            Source::Endpoint {
                request,
                token_pointer,
            } => Ok(Self::Login(Box::new(LoginPlan {
                request: login_request(request, target)?,
                status: request.status,
                timeout: Duration::from_millis(request.timeout_ms),
                pointer: token_pointer,
            }))),
        }
    }
}

impl LoginPlan<'_> {
    fn acquire(self, http_status: &mut Option<u16>) -> Result<HeaderValue, Diagnostic> {
        let response = send(self.request, self.timeout);
        check_cancelled()?;
        let mut response = response.map_err(|_| Diagnostic::AuthLoginTransport)?;
        let status = response.status().as_u16();
        *http_status = Some(status);
        if status != self.status || !response.status().is_success() {
            return Err(Diagnostic::AuthLoginStatus);
        }
        let body = read_body(&mut response);
        check_cancelled()?;
        let body = body.map_err(|_| Diagnostic::AuthLoginTransport)?;
        if body.len() as u64 > BODY_LIMIT {
            return Err(Diagnostic::AuthToken);
        }
        let json: Value = serde_json::from_slice(&body).map_err(|_| Diagnostic::AuthToken)?;
        bearer_value(
            json.pointer(self.pointer)
                .and_then(Value::as_str)
                .ok_or(Diagnostic::AuthToken)?,
        )
    }
}

fn bearer_value(token: &str) -> Result<HeaderValue, Diagnostic> {
    let base = token.trim_end_matches('=');
    if base.is_empty()
        || !base
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~+/".contains(&byte))
    {
        return Err(Diagnostic::AuthToken);
    }
    let mut value =
        HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| Diagnostic::AuthToken)?;
    value.set_sensitive(true);
    Ok(value)
}

fn login_request(login: &Login, target: &Url) -> Result<Request<Vec<u8>>, Diagnostic> {
    let url = resolve_endpoint(
        target,
        login.path.as_deref().unwrap_or_default(),
        login.url.as_deref(),
        &login.query,
        &BTreeMap::new(),
    )
    .filter(allowed_transport)
    .ok_or(Diagnostic::AuthDestination)?;
    let mut request = Request::builder().method(&login.method).uri(url.as_str());
    for (name, value) in &login.headers {
        if name.eq_ignore_ascii_case(header::HOST.as_str()) {
            return Err(Diagnostic::AuthDestination);
        }
        let mut header = HeaderValue::from_str(&resolve_input(value)?)
            .map_err(|_| Diagnostic::AuthEnvironment)?;
        header.set_sensitive(true);
        request = request.header(name, header);
    }
    let (body, content_type) = login_body(login)?;
    if let Some(content_type) = content_type
        && let Some(headers) = request.headers_mut()
    {
        if login.form.is_some()
            && headers
                .get_all(header::CONTENT_TYPE)
                .iter()
                .any(|value| !matches_media_type(value, content_type))
        {
            return Err(Diagnostic::InvalidManifest);
        }
        headers
            .entry(header::CONTENT_TYPE)
            .or_insert(HeaderValue::from_static(content_type));
    }
    request.body(body).map_err(|_| Diagnostic::InvalidManifest)
}

fn matches_media_type(header: &HeaderValue, expected: &str) -> bool {
    header.to_str().is_ok_and(|value| {
        let media_type = value
            .split_once(';')
            .map_or(value, |(media_type, _)| media_type);
        media_type.trim().eq_ignore_ascii_case(expected)
    })
}

fn login_body(login: &Login) -> Result<(Vec<u8>, Option<&'static str>), Diagnostic> {
    if let Some(fields) = &login.form {
        let mut encoded = form_urlencoded::Serializer::new(String::new());
        for (key, value) in fields {
            encoded.append_pair(key, &resolve_input(value)?);
        }
        return Ok((
            encoded.finish().into_bytes(),
            Some("application/x-www-form-urlencoded"),
        ));
    }
    if let Some(body) = &login.body {
        let mut body = body.clone();
        resolve_json(&mut body)?;
        let bytes = serde_json::to_vec(&body).map_err(|_| Diagnostic::InvalidManifest)?;
        return Ok((bytes, Some("application/json")));
    }
    Ok((
        login.body_bytes.clone().unwrap_or_else(|| {
            login
                .body_text
                .as_deref()
                .unwrap_or_default()
                .as_bytes()
                .to_vec()
        }),
        None,
    ))
}

fn resolve_json(value: &mut Value) -> Result<(), Diagnostic> {
    if let Some(var) = json_env(value) {
        *value = Value::String(read_env(var.as_str().ok_or(Diagnostic::InvalidManifest)?)?);
        return Ok(());
    }
    match value {
        Value::Array(values) => values.iter_mut().try_for_each(resolve_json),
        Value::Object(fields) => fields.values_mut().try_for_each(resolve_json),
        _ => Ok(()),
    }
}

fn resolve_input(input: &Input) -> Result<String, Diagnostic> {
    match input {
        Input::Literal(value) => Ok(value.clone()),
        Input::Env(reference) => read_env(&reference.env),
    }
}

fn read_env(name: &str) -> Result<String, Diagnostic> {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or(Diagnostic::AuthEnvironment)
}
