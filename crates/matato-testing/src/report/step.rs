use super::{assertion, display_label, elapsed, status};
use crate::evidence::{
    Artifact, CommandEvidence, Evidence, HttpRequest, HttpResponse, MissingReason, Phase,
    SafeHeaders, StdinMode, StepEvidence, StepKey, StepPayload, StepScope,
};
use std::fmt::Write;

pub(super) fn step_line(
    step: &StepEvidence,
    evidence: &Evidence,
    markdown: bool,
    links: bool,
) -> String {
    render(step, evidence, markdown, links, false)
}

pub(super) fn scenario_step_line(step: &StepEvidence, evidence: &Evidence) -> String {
    render(step, evidence, true, true, true)
}

fn render(
    step: &StepEvidence,
    evidence: &Evidence,
    markdown: bool,
    links: bool,
    step_id_only: bool,
) -> String {
    let key = &step.key;
    let phase = match step.phase {
        Phase::Setup => "setup",
        Phase::Replay => "replay",
        Phase::Cleanup => "cleanup",
    };
    let name = step_name(key, markdown, step_id_only);
    let mut line = format!("{name} ({phase}): {}", status(step.status));
    if let Some(time) = step.elapsed {
        let _ = write!(line, "; {}", elapsed(Some(time)));
    }
    assertion(&mut line, step.detail, step.expected, step.actual);
    match &step.payload {
        StepPayload::Authentication { http_status } => {
            if let Some(code) = http_status {
                let _ = write!(line, "; login HTTP status: {code}");
            }
        }
        StepPayload::None(reason) => {
            let _ = write!(line, "; evidence missing: {reason}");
        }
        StepPayload::RecipeReported => line.push_str("; recipe-reported (not observed directly)"),
        StepPayload::Command(cmd) => command_line(&mut line, cmd),
        StepPayload::Http { request, response } => {
            http_line(&mut line, request.as_ref(), response.as_ref())
        }
        StepPayload::WebSocket { action, message } => {
            let _ = write!(line, "; websocket: {action:?}");
            if let Some(message) = message {
                let _ = write!(line, "; message: {message}");
            }
        }
        StepPayload::Browser { action, screenshot } => {
            let _ = write!(line, "; browser: {action:?}; screenshot: ");
            screenshot_line(&mut line, screenshot, evidence, key, markdown && links);
        }
    }
    line
}

fn step_name(key: &StepKey, markdown: bool, step_id_only: bool) -> String {
    let label = |value| display_label(value, markdown);
    let mut step_id = label(&key.step_id);
    if let Some(iteration) = key.iteration {
        let _ = write!(step_id, " [iteration {iteration}]");
    }
    let suite_id = label(&key.suite_id);
    match &key.scope {
        StepScope::Scenario(_) if step_id_only => format!("Step {step_id}"),
        StepScope::Scenario(id) => format!("Step {suite_id}/{}/{step_id}", label(id)),
        StepScope::Authentication(primitive) => {
            format!("Authentication {suite_id}/{}/{step_id}", label(primitive))
        }
    }
}

fn command_line(line: &mut String, cmd: &CommandEvidence) {
    let stdin = match cmd.stdin {
        StdinMode::Closed => "closed",
    };
    let _ = write!(
        line,
        "; command spawned; args: {} (values redacted); stdin: {stdin}; stdout: {}; stderr: {}",
        cmd.argument_count, cmd.stdout, cmd.stderr
    );
    for (label, value) in [("exit code", cmd.exit_code), ("signal", cmd.signal)] {
        if let Some(value) = value {
            let _ = write!(line, "; {label}: {value}");
        }
    }
    if cmd.recipe_assertions_verified {
        line.push_str("; recipe result envelope and exit agreement verified");
    }
}

fn http_line(line: &mut String, request: Option<&HttpRequest>, response: Option<&HttpResponse>) {
    if let Some(req) = request {
        let _ = write!(
            line,
            "; request: {} (path masked, {} segments); body: {}",
            req.method(),
            req.masked_segments(),
            req.body
        );
        headers(line, req.headers);
    } else {
        line.push_str("; request unavailable");
    }
    if let Some(res) = response {
        let _ = write!(line, "; response: {}; body: {}", res.status, res.body);
        headers(line, res.headers);
    } else {
        line.push_str("; response unavailable");
    }
}

fn screenshot_line(
    line: &mut String,
    screenshot: &Artifact,
    evidence: &Evidence,
    key: &StepKey,
    linked: bool,
) {
    match screenshot {
        Artifact::Missing(reason) => {
            let _ = write!(line, "missing ({reason})");
        }
        Artifact::Link(link) => match evidence.link(key, link) {
            Some(name) if linked => {
                let _ = write!(line, "[{name}]({name})");
            }
            Some(_) => line.push_str("captured locally"),
            None => {
                let _ = write!(line, "missing ({})", MissingReason::StorageUnavailable);
            }
        },
    }
}

fn headers(line: &mut String, headers: SafeHeaders) {
    if headers.content_type_present {
        line.push_str("; Content-Type present");
    }
    if headers.content_length_present {
        line.push_str("; Content-Length present");
    }
}
