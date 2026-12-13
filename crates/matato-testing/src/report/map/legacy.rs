//! Older screenshot runs have no JSON trace. Recognize only our versioned browser rows.
//! Do not render Markdown, copy arbitrary text or follow Markdown URLs.
use super::{Run, Status, Step, trace};
use crate::{contract, evidence};

pub(super) fn recover(root: &std::path::Path, run: &mut Run) {
    let Some(bytes) = evidence::read_artifact(root, &run.run_id, None) else {
        return;
    };
    let Ok(report) = std::str::from_utf8(&bytes) else {
        return;
    };
    let header = format!(
        "# Execution report (version 1)\n\n- Run {}: {}; selector: {}; duration: ",
        run.run_id,
        run.status.label().0,
        run.selector.replace('_', "\\_")
    );
    if !report.starts_with(&header) {
        return;
    }
    let mut suite = None;
    let mut scenario = None;
    for line in report.lines() {
        if line.starts_with('#') {
            scenario = None;
        }
        if let Some(id) = line.strip_prefix("## ") {
            suite = run
                .suites
                .iter()
                .position(|s| s.id == id.replace("\\_", "_"));
        } else if let Some((id, status)) = line
            .strip_prefix("### Scenario ")
            .and_then(|s| s.split_once(": "))
        {
            scenario = suite.and_then(|i| {
                run.suites[i]
                    .scenarios
                    .iter()
                    .position(|r| {
                        r.id == id.replace("\\_", "_")
                            && r.status.label().0 == status
                            && r.steps.is_none()
                    })
                    .map(|j| (i, j))
            });
        } else if let Some((i, j)) = scenario
            && let Some(step) = browser_step(line)
        {
            let row = &mut run.suites[i].scenarios[j];
            row.legacy = true;
            row.steps.get_or_insert_with(Vec::new).push(step);
        }
    }
}

fn browser_step(line: &str) -> Option<Step> {
    let (id, rest) = line.strip_prefix("- Step ")?.split_once(" (replay): ")?;
    let id = id.replace("\\_", "_");
    contract::validate_id(&id).ok()?;
    let (status, rest) = rest.split_once("; ")?;
    let status = match status {
        "pass" => Status::Pass,
        "fail" => Status::Fail,
        "blocked" => Status::Blocked,
        _ => return None,
    };
    let (duration, rest) = rest.split_once(" ms; ")?;
    let browser = rest
        .strip_prefix("browser: ")
        .or_else(|| rest.split_once("; browser: ").map(|(_, b)| b))?;
    let (action, link) = browser.split_once("; screenshot: ")?;
    let action =
        trace::browser(serde_json::from_value(serde_json::Value::String(action.into())).ok()?);
    let screenshot = link
        .strip_prefix('[')
        .and_then(|s| s.split_once("]("))
        .filter(|(name, target)| target.strip_suffix(')') == Some(*name))
        .and_then(|(name, _)| trace::screenshot_number(name));
    let mut step = Step {
        id,
        phase: "Replay".into(),
        status,
        duration_ms: Some(duration.parse().ok()?),
        iteration: None,
        action,
        facts: Vec::new(),
        screenshot,
        screenshot_sha256: None,
        legacy: true,
    };
    if screenshot.is_none() {
        step.fact("Screenshot", "unavailable");
    }
    Some(step)
}
