use crate::{
    contract::{
        Cleanup, ScenarioResult, Status, VERSION,
        http::{self, HttpScenario, HttpSuite, ScenarioStep, Step},
    },
    evidence::{
        Diagnostic, Evidence, HttpRequest, HttpResponse, Phase, SafeHeaders, SafeLabel,
        SafeScenarioResult, SafeValue, StepEvidence, StepKey, StepPayload, StepStatus,
        SuiteOutcome,
    },
    runtime,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::Read,
    time::{Duration, Instant},
};
use ureq::{
    Agent,
    http::{HeaderMap, Request, header},
};
use url::Url;

mod socket;

const BODY_LIMIT: u64 = 1024 * 1024;

type Captures = BTreeMap<String, Value>;

pub fn run(suite: &HttpSuite, target: &Url) -> (Vec<ScenarioResult>, Cleanup, Option<String>) {
    let mut cleanup = Cleanup::NotRequired;
    let mut errors = Vec::new();
    let scenarios = suite
        .scenarios
        .iter()
        .map(|scenario| {
            let outcome = run_scenario(&suite.id, scenario, target, None);
            fold_cleanup(&mut cleanup, &outcome);
            if let Some(Err((step, error))) = &outcome.cleanup {
                errors.push(format!(
                    "{} cleanup: {step}: {}",
                    scenario.id,
                    error.legacy_detail()
                ));
            }
            outcome.legacy(scenario)
        })
        .collect();
    if runtime::is_cancelled() {
        errors.push("run cancelled".into());
    }
    (
        scenarios,
        cleanup,
        (!errors.is_empty()).then(|| errors.join("; ")),
    )
}

/// Run only the requested scenario when selected; the caller resolves the ID first.
pub fn run_with_evidence(
    suite: &HttpSuite,
    target: &Url,
    scenario_id: Option<&str>,
    evidence: &mut Evidence,
) -> SuiteOutcome {
    let mut cleanup = Cleanup::NotRequired;
    let scenarios: Vec<_> = suite
        .scenarios
        .iter()
        .filter(|scenario| scenario_id.is_none_or(|id| id == scenario.id))
        .map(|scenario| {
            let started = Instant::now();
            let outcome = run_scenario(&suite.id, scenario, target, Some(&mut *evidence));
            fold_cleanup(&mut cleanup, &outcome);
            outcome.safe(scenario, started.elapsed())
        })
        .collect();
    let diagnostic = if cleanup == Cleanup::Failed {
        Some(Diagnostic::CleanupFailed)
    } else if runtime::is_cancelled() {
        Some(Diagnostic::Cancelled)
    } else if scenarios.is_empty() {
        Some(Diagnostic::NoEligibleSuites)
    } else {
        None
    };
    SuiteOutcome {
        scenarios,
        cleanup,
        diagnostic,
    }
}

struct Issue {
    diagnostic: Diagnostic,
    detail: String,
    compared: Option<Comparison>,
}

struct Comparison {
    expected: String,
    actual: String,
    safe: (SafeValue, SafeValue),
}

impl Issue {
    fn blocked(diagnostic: Diagnostic, detail: impl ToString) -> Self {
        Self {
            diagnostic,
            detail: detail.to_string(),
            compared: None,
        }
    }

    fn transport(detail: impl ToString) -> Self {
        Self::blocked(Diagnostic::TransportFailed, detail)
    }

    fn mismatch(detail: impl Into<String>, expected: impl ToString, actual: impl ToString) -> Self {
        let expected = expected.to_string();
        let actual = actual.to_string();
        let safe = (
            SafeValue::unknown(Some(&expected)),
            SafeValue::unknown(Some(&actual)),
        );
        Self {
            diagnostic: Diagnostic::AssertionMismatch,
            detail: detail.into(),
            compared: Some(Comparison {
                expected,
                actual,
                safe,
            }),
        }
    }

    fn safe_values(&self) -> (Option<SafeValue>, Option<SafeValue>) {
        self.compared
            .as_ref()
            .map_or((None, None), |c| (Some(c.safe.0), Some(c.safe.1)))
    }

    fn legacy_detail(&self) -> String {
        match &self.compared {
            Some(c) => format!("{}; expected {}, got {}", self.detail, c.expected, c.actual),
            None => self.detail.clone(),
        }
    }
}

#[derive(Default)]
struct Outcome<'a> {
    replay: Option<(&'a str, Issue, StepStatus)>,
    cleanup: Option<Result<(), (&'a str, Issue)>>,
    not_run: bool,
}

impl Outcome<'_> {
    fn failure(&self) -> Option<(&str, &Issue, StepStatus)> {
        self.replay
            .as_ref()
            .map(|(id, issue, status)| (*id, issue, *status))
            .or_else(|| {
                self.cleanup
                    .as_ref()?
                    .as_ref()
                    .err()
                    .map(|(id, issue)| (*id, issue, StepStatus::Blocked))
            })
    }

    fn status(&self) -> StepStatus {
        if self.cleanup.as_ref().is_some_and(Result::is_err) {
            StepStatus::Blocked
        } else if self.not_run {
            StepStatus::NotRun
        } else {
            self.replay
                .as_ref()
                .map_or(StepStatus::Pass, |(_, _, status)| *status)
        }
    }

    fn safe(&self, scenario: &HttpScenario, elapsed: Duration) -> SafeScenarioResult {
        let failure = self.failure();
        let (expected, actual) = failure.map_or((None, None), |(_, issue, _)| issue.safe_values());
        SafeScenarioResult {
            id: SafeLabel::id(&scenario.id),
            status: self.status(),
            elapsed: (!self.not_run).then_some(elapsed),
            detail: failure.map(|(_, issue, _)| SafeValue::Diagnostic(issue.diagnostic)),
            failing_step: failure.map(|(step, _, _)| SafeLabel::id(step)),
            expected,
            actual,
        }
    }

    fn legacy(&self, scenario: &HttpScenario) -> ScenarioResult {
        let replay = self.replay.as_ref();
        let mut detail = replay.map(|(_, issue, _)| issue.detail.clone());
        if let Some(Err((id, issue))) = &self.cleanup {
            let cleanup = format!("cleanup: {id}: {}", issue.legacy_detail());
            detail = Some(match detail {
                Some(earlier) => format!("{cleanup}; earlier: {earlier}"),
                None => cleanup,
            });
        }
        let compared = replay.and_then(|(_, issue, _)| issue.compared.as_ref());
        ScenarioResult {
            version: VERSION,
            scenario_id: scenario.id.clone(),
            status: match self.status() {
                StepStatus::Pass => Status::Pass,
                StepStatus::Fail => Status::Fail,
                _ => Status::Blocked,
            },
            detail,
            failing_step: replay.map(|(id, _, _)| (*id).into()),
            expected: compared.map(|c| c.expected.clone()),
            actual: compared.map(|c| c.actual.clone()),
        }
    }
}

fn fold_cleanup(cleanup: &mut Cleanup, outcome: &Outcome<'_>) {
    match &outcome.cleanup {
        Some(Ok(())) if *cleanup == Cleanup::NotRequired => *cleanup = Cleanup::Passed,
        Some(Err(_)) => *cleanup = Cleanup::Failed,
        _ => (),
    }
}

#[derive(Default)]
struct Observation {
    attempted: bool,
    request: Option<HttpRequest>,
    response: Option<HttpResponse>,
}

fn run_scenario<'a>(
    suite_id: &str,
    scenario: &'a HttpScenario,
    target: &Url,
    mut evidence: Option<&mut Evidence>,
) -> Outcome<'a> {
    let mut captured = Captures::new();
    let mut sockets = socket::Sessions::default();
    let mut outcome = Outcome {
        not_run: evidence.is_some() && runtime::is_cancelled(),
        ..Outcome::default()
    };
    let mut lost_id = None;
    for step in &scenario.steps {
        let id = step.id();
        let precondition = matches!(step, ScenarioStep::Http(step) if step.precondition);
        let phase = if precondition {
            Phase::Setup
        } else {
            Phase::Replay
        };
        let key = StepKey::new(suite_id, &scenario.id, id);
        if evidence.is_some()
            && (outcome.replay.is_some() || outcome.not_run || runtime::is_cancelled())
        {
            if outcome.replay.is_none() && !outcome.not_run {
                outcome.replay = Some((
                    id,
                    Issue::blocked(Diagnostic::Cancelled, "run cancelled"),
                    StepStatus::Blocked,
                ));
            }
            record(&mut evidence, StepEvidence::not_run(key, phase));
            continue;
        }
        let started = Instant::now();
        let (result, payload) =
            replay_step(step, target, &mut captured, &mut sockets, &mut lost_id);
        let status = classify(precondition, &result);
        record(
            &mut evidence,
            step_evidence(key, phase, started, status, (&result, payload)),
        );
        if let Err(issue) = result {
            outcome.replay = Some((id, issue, status));
            if evidence.is_none() {
                break;
            }
        }
    }
    outcome.cleanup = cleanup(suite_id, scenario, target, &mut captured, &mut evidence);
    if evidence.is_some() {
        note_lost_capture(&mut outcome, lost_id);
    }
    outcome
}

fn replay_step<'a>(
    step: &'a ScenarioStep,
    target: &Url,
    captured: &mut Captures,
    sockets: &mut socket::Sessions<'a>,
    lost_id: &mut Option<&'a str>,
) -> (Result<(), Issue>, StepPayload) {
    if runtime::is_cancelled() {
        return (
            Err(Issue::blocked(Diagnostic::Cancelled, "run cancelled")),
            StepPayload::None(crate::evidence::MissingReason::NotAttempted),
        );
    }
    let step = match step {
        ScenarioStep::Http(step) => step,
        ScenarioStep::Socket(step) => return sockets.run(step, captured),
    };
    let mut observation = Observation::default();
    let result = execute(step, target, captured, &mut observation);
    if let Some(capture) = &step.capture
        && !step.direct
        && observation.attempted
        && !captured.contains_key(&capture.name)
    {
        *lost_id = Some(&step.id);
    }
    (result, observation.payload())
}

impl Observation {
    fn payload(self) -> StepPayload {
        StepPayload::Http {
            request: self.request,
            response: self.response,
        }
    }
}

fn note_lost_capture<'a>(outcome: &mut Outcome<'a>, lost_id: Option<&'a str>) {
    if let Some(step) = lost_id {
        let issue = Issue::blocked(Diagnostic::CleanupFailed, "created resource ID unavailable");
        // A different known resource may have been deleted, but this one cannot be addressed.
        if !outcome.cleanup.as_ref().is_some_and(Result::is_err) {
            outcome.cleanup = Some(Err((step, issue)));
        }
    }
}

fn classify(precondition: bool, result: &Result<(), Issue>) -> StepStatus {
    match result {
        Ok(()) => StepStatus::Pass,
        Err(issue) if !precondition && issue.compared.is_some() => StepStatus::Fail,
        Err(_) => StepStatus::Blocked,
    }
}

fn cleanup<'a>(
    suite_id: &str,
    scenario: &'a HttpScenario,
    target: &Url,
    captured: &mut Captures,
    evidence: &mut Option<&mut Evidence>,
) -> Option<Result<(), (&'a str, Issue)>> {
    let step = scenario.cleanup.as_ref()?;
    let key = StepKey::new(suite_id, &scenario.id, &step.id);
    if endpoint(step, target, captured).is_none() {
        record(evidence, StepEvidence::not_run(key, Phase::Cleanup));
        return None;
    }
    let started = Instant::now();
    let mut observation = Observation::default();
    let result = execute(step, target, captured, &mut observation).map_err(|mut issue| {
        issue.diagnostic = Diagnostic::CleanupFailed;
        issue
    });
    let status = if result.is_ok() {
        StepStatus::Pass
    } else {
        StepStatus::Blocked
    };
    record(
        evidence,
        step_evidence(
            key,
            Phase::Cleanup,
            started,
            status,
            (&result, observation.payload()),
        ),
    );
    Some(result.map_err(|issue| (step.id.as_str(), issue)))
}

fn record(evidence: &mut Option<&mut Evidence>, step: StepEvidence) {
    if let Some(evidence) = evidence.as_deref_mut() {
        evidence.record(step);
    }
}

fn step_evidence(
    key: StepKey,
    phase: Phase,
    started: Instant,
    status: StepStatus,
    (result, payload): (&Result<(), Issue>, StepPayload),
) -> StepEvidence {
    let (expected, actual) = result
        .as_ref()
        .err()
        .map_or((None, None), Issue::safe_values);
    StepEvidence {
        key,
        phase,
        elapsed: Some(started.elapsed()),
        status,
        detail: result
            .as_ref()
            .err()
            .map(|issue| SafeValue::Diagnostic(issue.diagnostic)),
        expected,
        actual,
        payload,
    }
}

fn endpoint(step: &Step, target: &Url, captured: &Captures) -> Option<Url> {
    let mut url = if let Some(url) = &step.url {
        Url::parse(url).ok()?
    } else {
        let mut url = target.clone();
        url.set_path(&request_path(step, target, captured)?);
        url
    };
    if !step.query.is_empty() {
        url.query_pairs_mut().extend_pairs(&step.query);
    }
    Some(url)
}

fn request_path(step: &Step, target: &Url, captured: &Captures) -> Option<String> {
    let mut path = target.path().trim_end_matches('/').to_owned();
    for segment in step.path[1..].split('/') {
        path.push('/');
        if let Some(name) = http::variable(segment) {
            path.push_str(&capture_segment(captured.get(name)?)?);
        } else {
            path.push_str(segment);
        }
    }
    Some(path)
}

fn capture_segment(value: &Value) -> Option<String> {
    let id = match value {
        Value::String(id) => id.clone(),
        Value::Number(id) if id.is_u64() => id.to_string(),
        _ => return None,
    };
    http::path_segment(&id).then_some(id)
}

fn safe_headers(headers: &HeaderMap) -> SafeHeaders {
    SafeHeaders {
        content_type_present: headers.contains_key(header::CONTENT_TYPE),
        content_length_present: headers.contains_key(header::CONTENT_LENGTH),
    }
}

fn execute(
    step: &Step,
    target: &Url,
    captured: &mut Captures,
    observation: &mut Observation,
) -> Result<(), Issue> {
    let timeout = Duration::from_millis(step.timeout_ms);
    let result = match &step.poll {
        Some(poll) => poll_until(step, target, captured, observation, poll),
        None => execute_inner(step, target, captured, observation, timeout),
    };
    result.map_err(|mut issue| {
        if step.precondition && issue.compared.is_some() {
            issue.diagnostic = Diagnostic::PreconditionFailed;
        }
        issue
    })
}

fn poll_until(
    step: &Step,
    target: &Url,
    captured: &mut Captures,
    observation: &mut Observation,
    poll: &http::Poll,
) -> Result<(), Issue> {
    let deadline = Instant::now() + Duration::from_millis(poll.timeout_ms);
    let interval = Duration::from_millis(poll.interval_ms);
    let timeout = Duration::from_millis(step.timeout_ms);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        *observation = Observation::default();
        let result = execute_inner(step, target, captured, observation, timeout.min(remaining));
        if !result.as_ref().is_err_and(|issue| issue.compared.is_some()) {
            return result;
        }
        wait_until((Instant::now() + interval).min(deadline));
        if runtime::is_cancelled() {
            return Err(Issue::blocked(Diagnostic::Cancelled, "run cancelled"));
        }
        if Instant::now() >= deadline {
            return result;
        }
    }
}

fn wait_until(ready: Instant) {
    while !runtime::is_cancelled() && Instant::now() < ready {
        std::thread::sleep(
            ready
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(25)),
        );
    }
}

fn execute_inner(
    step: &Step,
    target: &Url,
    captured: &mut Captures,
    observation: &mut Observation,
    timeout: Duration,
) -> Result<(), Issue> {
    let url =
        endpoint(step, target, captured).ok_or_else(|| Issue::transport("missing captured ID"))?;
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into();
    let request = request(step, &url, captured)?;
    let headers = safe_headers(request.headers());
    let body_len = request.body().len();
    observation.attempted = true;
    let mut response = agent.run(request).map_err(Issue::transport)?;
    // A response confirms the exchange. A transport error does not prove a send.
    observation.request = Some(HttpRequest::observed(
        step.method.as_str(),
        url.path(),
        headers,
        SafeValue::bytes(Some(body_len), body_len as u64 > BODY_LIMIT),
    ));
    let status = response.status().as_u16();
    let observed = observation.response.insert(HttpResponse {
        status,
        headers: safe_headers(response.headers()),
        body: SafeValue::Unavailable,
    });
    if status != step.status {
        let mut issue = Issue::mismatch("HTTP status differs", step.status, status);
        issue.compared.as_mut().unwrap().safe = (
            SafeValue::Number(step.status.into()),
            SafeValue::Number(status.into()),
        );
        return Err(issue);
    }
    if step.text.is_none() && step.json.is_empty() && step.capture.is_none() {
        return Ok(());
    }
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(BODY_LIMIT + 1)
        .read_to_end(&mut body)
        .map_err(Issue::transport)?;
    let truncated = body.len() as u64 > BODY_LIMIT;
    observed.body = SafeValue::bytes(Some(body.len()), truncated);
    if truncated {
        return Err(Issue::transport("HTTP response body exceeds limit"));
    }
    assert_body(step, &body, captured)
}

fn request(step: &Step, url: &Url, captures: &Captures) -> Result<Request<Vec<u8>>, Issue> {
    let mut request = Request::builder().method(&step.method).uri(url.as_str());
    for (name, value) in &step.headers {
        request = request.header(name, value);
    }
    if step.body.is_some()
        && request
            .headers_ref()
            .is_some_and(|h| !h.contains_key(header::CONTENT_TYPE))
    {
        request = request.header(header::CONTENT_TYPE, "application/json");
    }
    request
        .body(request_body(step, captures)?)
        .map_err(Issue::transport)
}

fn request_body(step: &Step, captures: &Captures) -> Result<Vec<u8>, Issue> {
    let Some(mut body) = step.body.clone() else {
        return Ok(step.body_bytes.clone().unwrap_or_else(|| {
            step.body_text
                .as_deref()
                .unwrap_or_default()
                .as_bytes()
                .to_vec()
        }));
    };
    for (pointer, name) in &step.body_captures {
        let value = captures
            .get(name)
            .ok_or_else(|| Issue::transport("missing captured value"))?;
        let field = body
            .pointer_mut(pointer)
            .ok_or_else(|| Issue::transport("invalid body capture pointer"))?;
        *field = value.clone();
    }
    serde_json::to_vec(&body).map_err(Issue::transport)
}

fn assert_body(step: &Step, body: &[u8], captured: &mut Captures) -> Result<(), Issue> {
    if let Some(expected) = &step.text {
        return if body == expected.as_bytes() {
            Ok(())
        } else {
            let mut issue = Issue::mismatch(
                "HTTP response text differs",
                expected,
                "different response text",
            );
            issue.compared.as_mut().unwrap().safe.1 = SafeValue::bytes(Some(body.len()), false);
            Err(issue)
        };
    }
    let json: Value = serde_json::from_slice(body).map_err(|_| {
        if step.capture.is_some() {
            Issue::transport("could not read created resource ID; cleanup may be required")
        } else {
            Issue::mismatch("HTTP response body differs", "valid JSON", "invalid JSON")
        }
    })?;
    if let Some(capture) = &step.capture {
        let value = json
            .pointer(&capture.pointer)
            .filter(|value| step.direct || capture_segment(value).is_some())
            .ok_or_else(|| {
                Issue::transport("could not read created resource ID; cleanup may be required")
            })?;
        captured.insert(capture.name.clone(), value.clone());
    }
    for (pointer, expected) in &step.json {
        if json.pointer(pointer) != Some(expected) {
            let actual = json.pointer(pointer);
            let mut issue = Issue::mismatch(
                format!("JSON differs at {pointer:?}"),
                expected,
                if actual.is_some() {
                    "different JSON value"
                } else {
                    "missing value"
                },
            );
            issue.compared.as_mut().unwrap().safe.1 =
                SafeValue::unknown(actual.map(Value::to_string).as_deref());
            return Err(issue);
        }
    }
    Ok(())
}
