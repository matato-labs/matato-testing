use crate::{
    contract::{
        Cleanup, ScenarioResult, Status, VERSION,
        http::{self, HttpScenario, HttpSuite, Step},
    },
    runtime,
};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};
use ureq::{Agent, http::Request};
use url::Url;

const BODY_LIMIT: u64 = 1024 * 1024;

pub fn run(suite: &HttpSuite, target: &Url) -> (Vec<ScenarioResult>, Cleanup, Option<String>) {
    let mut cleanup = Cleanup::NotRequired;
    let mut errors = Vec::new();
    let scenarios = suite
        .scenarios
        .iter()
        .map(|scenario| {
            let (result, stop) = run_scenario(scenario, target);
            match stop {
                Some(Ok(())) if cleanup == Cleanup::NotRequired => cleanup = Cleanup::Passed,
                Some(Err(error)) => {
                    cleanup = Cleanup::Failed;
                    errors.push(format!("{} cleanup: {error}", scenario.id));
                }
                _ => (),
            }
            result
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

type Captures = BTreeMap<String, String>;

struct Issue {
    detail: String,
    expected: Option<String>,
    actual: Option<String>,
}

impl Issue {
    fn blocked(detail: impl ToString) -> Self {
        Self {
            detail: detail.to_string(),
            expected: None,
            actual: None,
        }
    }

    fn mismatch(detail: impl Into<String>, expected: impl ToString, actual: impl ToString) -> Self {
        Self {
            detail: detail.into(),
            expected: Some(expected.to_string()),
            actual: Some(actual.to_string()),
        }
    }
}

fn run_scenario(
    scenario: &HttpScenario,
    target: &Url,
) -> (ScenarioResult, Option<Result<(), String>>) {
    let mut captured = Captures::new();
    let mut result = ScenarioResult {
        version: VERSION,
        scenario_id: scenario.id.clone(),
        status: Status::Pass,
        detail: None,
        failing_step: None,
        expected: None,
        actual: None,
    };
    for step in &scenario.steps {
        let outcome = if runtime::is_cancelled() {
            Err(Issue::blocked("run cancelled"))
        } else {
            execute(step, target, &mut captured)
        };
        if let Err(issue) = outcome {
            result.status = if step.precondition || issue.expected.is_none() {
                Status::Blocked
            } else {
                Status::Fail
            };
            result.detail = Some(issue.detail);
            result.failing_step = Some(step.id.clone());
            result.expected = issue.expected;
            result.actual = issue.actual;
            break;
        }
    }
    let stop = scenario.cleanup.as_ref().and_then(|step| {
        endpoint(step, target, &captured)?;
        Some(execute(step, target, &mut captured).map_err(|issue| {
            match (issue.expected, issue.actual) {
                (Some(expected), Some(actual)) => format!(
                    "{}: {}; expected {expected}, got {actual}",
                    step.id, issue.detail
                ),
                _ => format!("{}: {}", step.id, issue.detail),
            }
        }))
    });
    if let Some(Err(error)) = &stop {
        result.status = Status::Blocked;
        result.detail = Some(match result.detail.take() {
            Some(earlier) => format!("cleanup: {error}; earlier: {earlier}"),
            None => format!("cleanup: {error}"),
        });
    }
    (result, stop)
}

fn endpoint(step: &Step, target: &Url, captured: &Captures) -> Option<Url> {
    let mut url = target.clone();
    let mut path = target.path().trim_end_matches('/').to_owned();
    for segment in step.path[1..].split('/') {
        path.push('/');
        path.push_str(match http::variable(segment) {
            Some(name) => captured.get(name)?,
            None => segment,
        });
    }
    url.set_path(&path);
    Some(url)
}

fn execute(step: &Step, target: &Url, captured: &mut Captures) -> Result<(), Issue> {
    let url =
        endpoint(step, target, captured).ok_or_else(|| Issue::blocked("missing captured ID"))?;
    let agent: Agent = Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(step.timeout_ms)))
        .max_redirects(0)
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into();
    let mut request = Request::builder().method(&step.method).uri(url.as_str());
    if step.body.is_some() {
        request = request.header("Content-Type", "application/json");
    }
    let body = step.body.as_ref().map(Value::to_string).unwrap_or_default();
    let request = request.body(body.as_bytes()).map_err(Issue::blocked)?;
    let mut response = agent.run(request).map_err(Issue::blocked)?;
    if response.status() != step.status {
        return Err(Issue::mismatch(
            "HTTP status differs",
            step.status,
            response.status().as_u16(),
        ));
    }
    if step.text.is_none() && step.json.is_empty() && step.capture.is_none() {
        return Ok(());
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(BODY_LIMIT)
        .read_to_vec()
        .map_err(Issue::blocked)?;
    if let Some(expected) = &step.text {
        return if body == expected.as_bytes() {
            Ok(())
        } else {
            Err(Issue::mismatch(
                "HTTP response text differs",
                expected,
                "different response text",
            ))
        };
    }
    let json: Value = serde_json::from_slice(&body).map_err(|_| {
        if step.capture.is_some() {
            Issue::blocked("could not read created resource ID; cleanup may be required")
        } else {
            Issue::mismatch("HTTP response body differs", "valid JSON", "invalid JSON")
        }
    })?;
    if let Some(capture) = &step.capture {
        let id = json
            .pointer(&capture.pointer)
            .and_then(|value| match value {
                Value::String(id) => Some(id.clone()),
                Value::Number(id) if id.is_u64() => Some(id.to_string()),
                _ => None,
            })
            .filter(|id| http::path_segment(id))
            .ok_or_else(|| {
                Issue::blocked("could not read created resource ID; cleanup may be required")
            })?;
        captured.insert(capture.name.clone(), id);
    }
    for (pointer, expected) in &step.json {
        if json.pointer(pointer) != Some(expected) {
            return Err(Issue::mismatch(
                format!("JSON differs at {pointer:?}"),
                expected,
                if json.pointer(pointer).is_some() {
                    "different JSON value"
                } else {
                    "missing value"
                },
            ));
        }
    }
    Ok(())
}
