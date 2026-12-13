//! Project only safe observations. Never serialize a request, manifest or raw assertion.
use super::Status;
use crate::evidence::{
    Artifact, BrowserAction, Checks, Evidence, Phase, StepEvidence, StepPayload, StepScope,
    WebSocketAction,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
pub(in crate::report) struct Step {
    pub id: String,
    pub phase: String,
    pub(super) status: Status,
    pub duration_ms: Option<u64>,
    pub iteration: Option<usize>,
    pub action: String,
    pub facts: Vec<(String, String)>,
    pub screenshot: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_sha256: Option<[u8; 32]>,
    #[serde(skip)]
    pub legacy: bool,
}

type Groups<'a> = BTreeMap<&'a str, BTreeMap<Option<&'a str>, Vec<Step>>>;
pub(in crate::report) fn traces(evidence: &Evidence) -> Groups<'_> {
    let mut groups = Groups::new();
    for row in &evidence.steps {
        let scenario = match &row.key.scope {
            StepScope::Scenario(id) => Some(id.as_str()),
            StepScope::Authentication(_) => None,
        };
        groups
            .entry(row.key.suite_id.as_str())
            .or_default()
            .entry(scenario)
            .or_default()
            .push(project(row, evidence));
    }
    groups
}

pub(super) fn browser(action: BrowserAction) -> String {
    use BrowserAction::*;
    match action {
        Navigate => "Navigate",
        FreshContext => "Start a fresh browser context",
        Reload => "Reload",
        Click => "Click",
        Fill => "Fill field",
        Select => "Select option",
        Check => "Check",
        Uncheck => "Uncheck",
        AssertVisible => "Expect visible element",
        AssertAbsent => "Expect absent element",
        AssertText => "Expect matching text",
        AssertValue => "Expect matching value",
        AssertUrl => "Expect matching URL",
    }
    .into()
}

impl Step {
    pub fn fact(&mut self, label: &str, value: impl ToString) {
        self.facts.push((label.into(), value.to_string()));
    }
    fn checks(&mut self, checks: Checks) {
        let mut names = Vec::new();
        if checks.text {
            names.push("text equality".into());
        }
        if checks.bytes {
            names.push("binary equality".into());
        }
        if checks.body {
            names.push("body pattern".into());
        }
        if checks.json > 0 {
            names.push(format!("JSON values: {}", checks.json));
        }
        if checks.captured_values > 0 {
            names.push(format!(
                "captured value comparisons: {}",
                checks.captured_values
            ));
        }
        if checks.capture {
            names.push("capture value".into());
        }
        if !names.is_empty() {
            self.fact("Checks configured", names.join(", "));
        }
    }
}

fn project(row: &StepEvidence, evidence: &Evidence) -> Step {
    let mut step = Step {
        id: row.key.step_id.as_str().into(),
        phase: match row.phase {
            Phase::Setup => "Setup",
            Phase::Replay => "Replay",
            Phase::Cleanup => "Cleanup",
        }
        .into(),
        status: row.status.into(),
        iteration: row.key.iteration,
        duration_ms: row.elapsed.map(|d| d.as_millis() as u64),
        action: String::new(),
        facts: Vec::new(),
        screenshot: None,
        screenshot_sha256: None,
        legacy: false,
    };
    for (name, value) in [
        ("Detail", row.detail),
        ("Expected", row.expected),
        ("Actual", row.actual),
    ] {
        if let Some(value) = value {
            step.fact(name, value);
        }
    }
    step.action = action(&mut step, row, evidence);
    step
}

fn websocket(action: &WebSocketAction) -> String {
    match action {
        WebSocketAction::Connect => "WebSocket connect",
        WebSocketAction::Close => "WebSocket close",
        WebSocketAction::Send => "WebSocket send · client to server",
        WebSocketAction::Receive => "WebSocket receive · server to client",
    }
    .into()
}

fn record_screenshot(
    step: &mut Step,
    screenshot: &Artifact,
    row: &StepEvidence,
    evidence: &Evidence,
) {
    match screenshot {
        Artifact::Link(link) if evidence.link(&row.key, link).is_some() => {
            step.screenshot = Some(link.number);
            step.screenshot_sha256 = Some(link.sha256);
        }
        Artifact::Link(_) => step.fact("Screenshot", "unavailable"),
        Artifact::Missing(reason) => step.fact("Screenshot", reason),
    }
}

fn action(step: &mut Step, row: &StepEvidence, evidence: &Evidence) -> String {
    match &row.payload {
        StepPayload::Browser { action, screenshot } => {
            record_screenshot(step, screenshot, row, evidence);
            browser(*action)
        }
        StepPayload::Http { request, response } => {
            if let Some(req) = request {
                step.fact(
                    "Path",
                    format!("masked ({} segments)", req.masked_segments()),
                );
                if let Some((code, checks)) = req.expectation {
                    step.fact("Expected status", code);
                    step.checks(checks);
                }
                step.fact("Request body", req.body);
            }
            if let Some(res) = response {
                step.fact("Actual status", res.status);
                step.fact("Response body", res.body);
            } else {
                step.fact("Response", "unavailable");
            }
            format!(
                "HTTP {}",
                request
                    .as_ref()
                    .map_or("request unavailable", |r| r.method())
            )
        }
        StepPayload::WebSocket {
            action,
            message,
            checks,
        } => {
            if let Some(size) = message {
                step.fact("Message", size);
            }
            if let Some(c) = checks {
                step.checks(*c);
            }
            websocket(action)
        }
        StepPayload::FixtureProcess(p) => {
            if let Some(code) = p.exit_code {
                step.fact("Exit code", code);
            }
            if let Some(signal) = p.signal {
                step.fact("Signal", signal);
            }
            step.fact("Standard output", p.stdout);
            step.fact("Standard error", p.stderr);
            "Fixture process".into()
        }
        StepPayload::Authentication { http_status } => {
            if let Some(code) = http_status {
                step.fact("HTTP status", code);
            }
            "Authentication".into()
        }
        StepPayload::None(reason) => format!("Evidence missing: {reason}"),
    }
}

pub(super) fn screenshot_number(name: &str) -> Option<u64> {
    let n = name
        .strip_prefix("screenshot-")?
        .strip_suffix(".png")?
        .parse()
        .ok()?;
    (n > 0 && crate::evidence::attachment_name(n) == name).then_some(n)
}
