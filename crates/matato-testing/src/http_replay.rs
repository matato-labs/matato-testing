use crate::{
    contract::{
        Cleanup,
        http::{self, HttpScenario, HttpSuite, ScenarioStep, Step},
    },
    evidence::{
        Diagnostic, Evidence, HttpRequest, HttpResponse, Phase, SafeHeaders, SafeLabel,
        SafeScenarioResult, SafeValue, ScenarioProgress, StepEvidence, StepKey, StepPayload,
        StepStatus, SuiteOutcome,
    },
    runtime,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use ureq::http::{HeaderMap, Request, header};
use url::Url;

mod auth;
mod exchange;
mod repeat;
mod socket;

use exchange::{BODY_LIMIT, capture_segment, read_body, resolve_endpoint, send};

type Captures = BTreeMap<String, Value>;

/// Run only the requested scenario when selected; the caller resolves the ID first.
pub fn run_with_evidence(
    suite: &HttpSuite,
    target: &Url,
    scenario_id: Option<&str>,
    evidence: &mut Evidence,
) -> SuiteOutcome {
    // Library callers can pass a deserialized suite without CLI preflight.
    let diagnostic = if http::validate_suite(suite, &suite.id, !suite.is_direct()).is_err() {
        Some(Diagnostic::InvalidManifest)
    } else if suite.is_direct() && crate::contract::browser::parse_origin(target.as_str()).is_none()
    {
        Some(Diagnostic::BindingMismatch)
    } else {
        None
    };
    if let Some(diagnostic) = diagnostic {
        return blocked_setup(
            &suite.id,
            &selected_scenarios(suite, scenario_id),
            diagnostic,
            evidence,
            &|_| {},
        );
    }
    run_observed(suite, target, scenario_id, evidence, &|_| {})
}

fn selected_scenarios<'a>(
    suite: &'a HttpSuite,
    scenario_id: Option<&str>,
) -> Vec<&'a HttpScenario> {
    suite
        .scenarios
        .iter()
        .filter(|scenario| scenario_id.is_none_or(|id| id == scenario.id))
        .collect()
}

pub(crate) fn run_observed(
    suite: &HttpSuite,
    target: &Url,
    scenario_id: Option<&str>,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    let selected = selected_scenarios(suite, scenario_id);
    let auth =
        match auth::Context::prepare(suite, target, &selected, scenario_id.is_some(), evidence) {
            Ok(auth) => auth,
            Err(diagnostic) => {
                return blocked_setup(&suite.id, &selected, diagnostic, evidence, progress);
            }
        };
    let mut cleanup = Cleanup::NotRequired;
    let scenarios: Vec<_> = selected
        .into_iter()
        .map(|scenario| {
            let started = Instant::now();
            let outcome = run_scenario(&suite.id, scenario, &auth, evidence);
            fold_cleanup(&mut cleanup, &outcome);
            let result = outcome.safe(scenario, started.elapsed());
            progress(&result);
            result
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

fn blocked_setup(
    suite: &str,
    selected: &[&HttpScenario],
    diagnostic: Diagnostic,
    evidence: &mut Evidence,
    progress: ScenarioProgress<'_>,
) -> SuiteOutcome {
    let scenarios = selected
        .iter()
        .map(|scenario| {
            for step in &scenario.steps {
                let request = step.as_http();
                repeat::not_run(
                    evidence,
                    StepKey::new(suite, &scenario.id, step.id()),
                    replay_phase(request),
                    request.and_then(|step| step.repeat.as_ref()),
                );
            }
            if let Some(step) = &scenario.cleanup {
                evidence.record(StepEvidence::not_run(
                    StepKey::new(suite, &scenario.id, &step.id),
                    Phase::Cleanup,
                ));
            }
            let result = Outcome {
                not_run: true,
                ..Outcome::default()
            }
            .safe(scenario, Duration::ZERO);
            progress(&result);
            result
        })
        .collect();
    SuiteOutcome {
        scenarios,
        cleanup: Cleanup::NotRequired,
        diagnostic: Some(diagnostic),
    }
}

fn replay_phase(step: Option<&Step>) -> Phase {
    if step.is_some_and(|step| step.precondition) {
        Phase::Setup
    } else {
        Phase::Replay
    }
}

struct Issue {
    diagnostic: Diagnostic,
    compared: Option<(SafeValue, SafeValue)>,
}

impl Issue {
    fn blocked(diagnostic: Diagnostic) -> Self {
        Self {
            diagnostic,
            compared: None,
        }
    }

    fn transport() -> Self {
        Self::blocked(Diagnostic::TransportFailed)
    }

    fn mismatch(expected: SafeValue, actual: SafeValue) -> Self {
        Self {
            diagnostic: Diagnostic::AssertionMismatch,
            compared: Some((expected, actual)),
        }
    }

    fn safe_values(&self) -> (Option<SafeValue>, Option<SafeValue>) {
        self.compared.map_or((None, None), |(expected, actual)| {
            (Some(expected), Some(actual))
        })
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
    capture: Option<Value>,
    request: Option<HttpRequest>,
    response: Option<HttpResponse>,
}

fn run_scenario<'a>(
    suite_id: &str,
    scenario: &'a HttpScenario,
    auth: &auth::Context<'_>,
    evidence: &mut Evidence,
) -> Outcome<'a> {
    let mut captured = Captures::new();
    let mut sockets = socket::Sessions::default();
    let mut outcome = Outcome {
        not_run: runtime::is_cancelled(),
        ..Outcome::default()
    };
    let mut lost_id = None;
    for step in &scenario.steps {
        let id = step.id();
        let http = step.as_http();
        let repeat = http.and_then(|step| step.repeat.as_ref().map(|repeat| (step, repeat)));
        let precondition = http.is_some_and(|step| step.precondition);
        let phase = replay_phase(http);
        let key = StepKey::new(suite_id, &scenario.id, id);
        if outcome.replay.is_some() || outcome.not_run || runtime::is_cancelled() {
            if outcome.replay.is_none() && !outcome.not_run {
                outcome.replay = Some((
                    id,
                    Issue::blocked(Diagnostic::Cancelled),
                    StepStatus::Blocked,
                ));
            }
            repeat::not_run(evidence, key, phase, repeat.map(|(_, repeat)| repeat));
            continue;
        }
        if let Some(request) = repeat {
            outcome.replay = repeat::run(request, auth, &captured, (key, phase), evidence)
                .map(|(issue, status)| (id, issue, status));
            continue;
        }
        let started = Instant::now();
        let (result, payload) = replay_step(step, auth, &mut captured, &mut sockets, &mut lost_id);
        let status = classify(precondition, &result);
        evidence.record(step_evidence(
            key,
            phase,
            started,
            status,
            (&result, payload),
        ));
        if let Err(issue) = result {
            outcome.replay = Some((id, issue, status));
        }
    }
    if !outcome.not_run {
        outcome.cleanup = cleanup(suite_id, scenario, auth, &mut captured, evidence);
    }
    note_lost_capture(&mut outcome, lost_id);
    outcome
}

fn replay_step<'a>(
    step: &'a ScenarioStep,
    auth: &auth::Context<'_>,
    captured: &mut Captures,
    sockets: &mut socket::Sessions<'a>,
    lost_id: &mut Option<&'a str>,
) -> (Result<(), Issue>, StepPayload) {
    if runtime::is_cancelled() {
        return (
            Err(Issue::blocked(Diagnostic::Cancelled)),
            StepPayload::None(crate::evidence::MissingReason::NotAttempted),
        );
    }
    let step = match step {
        ScenarioStep::Http(step) => step,
        ScenarioStep::Socket(step) => return sockets.run(step, auth.target, captured),
    };
    let mut observation = Observation::default();
    let result = execute(step, auth, captured, &mut observation);
    if let Some(capture) = &step.capture
        && !auth.direct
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
        let issue = Issue::blocked(Diagnostic::CleanupFailed);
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
    auth: &auth::Context<'_>,
    captured: &mut Captures,
    evidence: &mut Evidence,
) -> Option<Result<(), (&'a str, Issue)>> {
    let step = scenario.cleanup.as_ref()?;
    let key = StepKey::new(suite_id, &scenario.id, &step.id);
    if endpoint(step, auth.target, captured).is_none() {
        evidence.record(StepEvidence::not_run(key, Phase::Cleanup));
        return None;
    }
    let started = Instant::now();
    let mut observation = Observation::default();
    let result = execute(step, auth, captured, &mut observation).map_err(|mut issue| {
        issue.diagnostic = Diagnostic::CleanupFailed;
        issue
    });
    let status = if result.is_ok() {
        StepStatus::Pass
    } else {
        StepStatus::Blocked
    };
    evidence.record(step_evidence(
        key,
        Phase::Cleanup,
        started,
        status,
        (&result, observation.payload()),
    ));
    Some(result.map_err(|issue| (step.id.as_str(), issue)))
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
    resolve_endpoint(target, &step.path, &step.query, captured)
}

fn safe_headers(headers: &HeaderMap) -> SafeHeaders {
    SafeHeaders {
        content_type_present: headers.contains_key(header::CONTENT_TYPE),
        content_length_present: headers.contains_key(header::CONTENT_LENGTH),
    }
}

fn execute(
    step: &Step,
    auth: &auth::Context<'_>,
    captured: &mut Captures,
    observation: &mut Observation,
) -> Result<(), Issue> {
    let timeout = Duration::from_millis(step.timeout_ms);
    let result = match &step.poll {
        Some(poll) => poll_until(step, auth, captured, observation, poll),
        None => execute_capturing(step, auth, captured, observation, timeout),
    };
    result.map_err(|issue| precondition_issue(step, issue))
}

fn precondition_issue(step: &Step, mut issue: Issue) -> Issue {
    if step.precondition && issue.compared.is_some() {
        issue.diagnostic = Diagnostic::PreconditionFailed;
    }
    issue
}

fn execute_capturing(
    step: &Step,
    auth: &auth::Context<'_>,
    captured: &mut Captures,
    observation: &mut Observation,
    timeout: Duration,
) -> Result<(), Issue> {
    let result = execute_inner(step, auth, captured, observation, timeout);
    if let (Some(capture), Some(value)) = (&step.capture, observation.capture.take()) {
        captured.insert(capture.name.clone(), value);
    }
    result
}

fn poll_until(
    step: &Step,
    auth: &auth::Context<'_>,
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
        let result = execute_capturing(step, auth, captured, observation, timeout.min(remaining));
        if !result.as_ref().is_err_and(|issue| issue.compared.is_some()) {
            return result;
        }
        wait_until((Instant::now() + interval).min(deadline));
        if runtime::is_cancelled() {
            return Err(Issue::blocked(Diagnostic::Cancelled));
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
    auth: &auth::Context<'_>,
    captured: &Captures,
    observation: &mut Observation,
    timeout: Duration,
) -> Result<(), Issue> {
    let url = endpoint(step, auth.target, captured).ok_or_else(Issue::transport)?;
    let mut request = request(step, &url, captured)?;
    if let Some(bearer) = auth.bearer(step, &url).map_err(Issue::blocked)? {
        request
            .headers_mut()
            .insert(header::AUTHORIZATION, bearer.clone());
    }
    let headers = safe_headers(request.headers());
    let body_len = request.body().len();
    observation.attempted = true;
    let mut response = send(request, timeout)?;
    // A response confirms the exchange. A transport error does not prove a send.
    let mut observed_request = HttpRequest::observed(
        step.method.as_str(),
        url.path(),
        headers,
        SafeValue::bytes(Some(body_len), body_len as u64 > BODY_LIMIT),
    );
    observed_request.expectation = Some((
        step.status,
        crate::evidence::Checks {
            text: step.text.is_some(),
            body: step.expect_body.is_some(),
            json: step.json.len(),
            capture: step.capture.is_some(),
            ..Default::default()
        },
    ));
    observation.request = Some(observed_request);
    let status = response.status().as_u16();
    let observed = observation.response.insert(HttpResponse {
        status,
        headers: safe_headers(response.headers()),
        body: SafeValue::Unavailable,
    });
    if status != step.status {
        return Err(Issue::mismatch(
            SafeValue::Number(step.status.into()),
            SafeValue::Number(status.into()),
        ));
    }
    if step.text.is_none()
        && step.json.is_empty()
        && step.capture.is_none()
        && step.expect_body.is_none()
    {
        return Ok(());
    }
    let body = read_body(&mut response)?;
    let truncated = body.len() as u64 > BODY_LIMIT;
    observed.body = SafeValue::bytes(Some(body.len()), truncated);
    if truncated {
        return Err(Issue::transport());
    }
    assert_body(step, auth.direct, &body, &mut observation.capture)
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
        .map_err(|_| Issue::transport())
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
        let value = captures.get(name).ok_or_else(Issue::transport)?;
        let field = body.pointer_mut(pointer).ok_or_else(Issue::transport)?;
        *field = value.clone();
    }
    serde_json::to_vec(&body).map_err(|_| Issue::transport())
}

fn assert_body(
    step: &Step,
    direct: bool,
    body: &[u8],
    capture_value: &mut Option<Value>,
) -> Result<(), Issue> {
    if let Some(expected) = &step.text {
        return if body == expected.as_bytes() {
            Ok(())
        } else {
            Err(Issue::mismatch(
                SafeValue::unknown(Some(expected)),
                SafeValue::bytes(Some(body.len()), false),
            ))
        };
    }
    let json: Value = serde_json::from_slice(body).map_err(|_| {
        if step.capture.is_some() {
            Issue::transport()
        } else {
            Issue::mismatch(SafeValue::Redacted, SafeValue::Redacted)
        }
    })?;
    if let Some(capture) = &step.capture {
        let value = json
            .pointer(&capture.pointer)
            .filter(|value| direct || capture_segment(value).is_some())
            .ok_or_else(Issue::transport)?;
        *capture_value = Some(value.clone());
    }
    if let Some(expected) = &step.expect_body
        && !matches_body(expected, &json)
    {
        return Err(Issue::mismatch(SafeValue::Redacted, SafeValue::Redacted));
    }
    for (pointer, expected) in &step.json {
        let actual = json.pointer(pointer);
        if actual != Some(expected) {
            return Err(Issue::mismatch(
                SafeValue::unknown(Some(&expected.to_string())),
                SafeValue::unknown(actual.map(Value::to_string).as_deref()),
            ));
        }
    }
    Ok(())
}

fn matches_body(expected: &Value, actual: &Value) -> bool {
    match expected {
        Value::String(value) => match value.as_str() {
            "{{any}}" => true,
            "{{string}}" => actual.is_string(),
            "{{number}}" => actual.is_number(),
            "{{boolean}}" => actual.is_boolean(),
            _ => expected == actual,
        },
        Value::Array(values) => actual.as_array().is_some_and(|items| {
            values.len() == items.len()
                && values
                    .iter()
                    .zip(items)
                    .all(|(value, item)| matches_body(value, item))
        }),
        Value::Object(values) => actual.as_object().is_some_and(|items| {
            values.len() == items.len()
                && values.iter().all(|(key, value)| {
                    items.get(key).is_some_and(|item| matches_body(value, item))
                })
        }),
        _ => expected == actual,
    }
}
