use super::{Case, Run, Status, Step, Suite, graph};
use crate::evidence;
use base64::prelude::*;
use std::{collections::BTreeSet, fmt::Write, path::Path};

pub(super) fn esc(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn badge(status: Status) -> String {
    let (css, icon, label) = status.label();
    format!(r#"<span class="badge {css}"><b aria-hidden="true">{icon}</b> {label}</span>"#)
}
fn time(ms: Option<u64>) -> String {
    ms.map_or(String::new(), |n| format!("<small>{n} ms</small>"))
}

struct Images<'a> {
    root: &'a Path,
    run: &'a str,
    remaining: usize,
    seen: BTreeSet<u64>,
}
impl Images<'_> {
    fn load(&mut self, number: u64, step: &Step) -> Option<Vec<u8>> {
        if self.remaining == 0 || !self.seen.insert(number) {
            return None;
        }
        let bytes = evidence::read_artifact(self.root, self.run, Some(number))?;
        if bytes.len() > self.remaining || !evidence::png(&bytes) {
            return None;
        }
        if !step.legacy && step.screenshot_sha256 != Some(evidence::screenshot_digest(&bytes)) {
            return None;
        }
        self.remaining -= bytes.len();
        Some(bytes)
    }
}

fn steps(out: &mut String, rows: &[Step], images: &mut Images<'_>) {
    out.push_str("<ol>");
    for (i, step) in rows.iter().enumerate() {
        let iteration = step
            .iteration
            .map_or(String::new(), |n| format!(" · iteration {n}"));
        let _ = write!(
            out,
            r#"<li class="{}"><div class="line"><small>{:02}</small><strong>{}</strong>{}{}</div><div class="observation"><div><p>{}</p><small>{}{iteration}</small><dl>"#,
            step.status.label().0,
            i + 1,
            esc(&step.id),
            time(step.duration_ms),
            badge(step.status),
            esc(&step.action),
            esc(&step.phase)
        );
        for (label, value) in &step.facts {
            let _ = write!(out, "<dt>{}</dt><dd>{}</dd>", esc(label), esc(value));
        }
        out.push_str("</dl></div>");
        if let Some(number) = step.screenshot {
            if let Some(bytes) = images.load(number, step) {
                let _ = write!(
                    out,
                    r#"<button class="preview" aria-label="Enlarge screenshot for {}"><img loading="lazy" alt="Step screenshot" src="data:image/png;base64,"#,
                    esc(&step.id)
                );
                BASE64_STANDARD.encode_string(bytes, out);
                out.push_str("\"><span>Enlarge screenshot</span></button>");
            } else {
                out.push_str("<small>Screenshot unavailable or invalid</small>");
            }
        }
        out.push_str("</div></li>");
    }
    out.push_str("</ol>");
}

fn scenario(out: &mut String, case: &Case, images: &mut Images<'_>) {
    let row = case.result.as_ref();
    let trace = row.and_then(|r| r.steps.as_deref()).unwrap_or_default();
    let open = if matches!(case.status, Status::Fail | Status::Blocked) {
        " open"
    } else {
        ""
    };
    let _ = write!(
        out,
        r#"<details{open}><summary><span class="line"><strong>{}</strong>{}{}</span></summary>"#,
        esc(&case.id),
        time(row.and_then(|r| r.duration_ms)),
        badge(case.status)
    );
    if case.declaration.is_none() {
        out.push_str("<p>Not in current catalog</p>");
    }
    if let Some(row) = row {
        for (label, value) in [
            ("Failing step", &row.failing_step),
            ("Detail", &row.detail),
            ("Expected", &row.expected),
            ("Actual", &row.actual),
        ] {
            if let Some(value) = value {
                let _ = write!(out, "<p>{label}: {}</p>", esc(value));
            }
        }
        if row.legacy {
            out.push_str(
                "<p>Only recognized browser steps from the saved Markdown report are shown.</p>",
            );
        }
    }
    if trace.is_empty() {
        out.push_str("<p>No recorded steps for this scenario.</p>");
        if let Some(decl) = &case.declaration {
            out.push_str("<p>Current declaration only:</p><ul>");
            for step in decl.steps.iter().chain(&decl.cleanup) {
                let _ = write!(
                    out,
                    "<li>{}</li>",
                    esc(step["id"].as_str().unwrap_or_default())
                );
            }
            out.push_str("</ul>");
        }
    } else {
        steps(out, trace, images);
    }
    out.push_str("</details>");
}

fn panel(out: &mut String, s: &Suite, i: usize, images: &mut Images<'_>) {
    let _ = write!(
        out,
        r#"<section id="suite-{i}"><div class="panelhead"><div><h2>{}</h2><small>Scenarios: {}</small>"#,
        esc(&s.id),
        s.cases.len()
    );
    if let Some(cleanup) = &s.cleanup {
        let _ = write!(
            out,
            "<small> · Cleanup: {}</small>",
            esc(&cleanup.replace('_', " "))
        );
    }
    let _ = write!(
        out,
        "</div>{}{}</div>",
        time(s.duration_ms),
        badge(s.status)
    );
    if let Some(d) = &s.diagnostic {
        let _ = write!(out, "<p>{}</p>", esc(d));
    }
    if !s.suite_steps.is_empty() {
        out.push_str("<details><summary>Suite setup and other steps</summary>");
        steps(out, &s.suite_steps, images);
        out.push_str("</details>");
    }
    for case in &s.cases {
        scenario(out, case, images);
    }
    if s.cases.is_empty() {
        out.push_str("<p>No scenario results or declarations.</p>");
    } else if s.cases.iter().any(|c| c.declaration.is_some()) {
        out.push_str("<details><summary>Workflow map</summary><p>Steps reflect current declarations. Outcomes come from the saved run.</p>");
        out.push_str(&graph::svg(s));
        out.push_str("</details>");
    }
    out.push_str("</section>");
}

fn overview(run: &Run, suites: &[Suite]) -> String {
    let mut out = format!(
        "<p>{} · Run <code>{}</code> {}</p>",
        esc(&run.selector),
        esc(&run.run_id),
        time(run.duration_ms)
    );
    let rows: Vec<_> = suites
        .iter()
        .flat_map(|s| &s.cases)
        .filter_map(|c| c.result.as_ref())
        .collect();
    let _ = write!(
        out,
        "<div class=\"counts\">Recorded scenarios: <strong>{}</strong>",
        rows.len()
    );
    for status in [
        Status::Pass,
        Status::Fail,
        Status::Blocked,
        Status::NotRun,
        Status::Skipped,
        Status::Excluded,
    ] {
        let count = rows.iter().filter(|r| r.status == status).count();
        if count > 0 {
            let _ = write!(
                out,
                "<span>{count} {}</span>",
                status.label().2.to_lowercase()
            );
        }
    }
    out.push_str("</div>");
    for (label, value) in [
        ("Runner error", &run.runner_error),
        ("First issue", &run.first_issue),
    ] {
        if let Some(msg) = value {
            let _ = write!(out, "<p class=\"issue\">{label}: {}</p>", esc(msg));
        }
    }
    if let Some(n @ 1..) = run.omitted_steps {
        let _ = write!(out, "<p>Evidence limit reached. Omitted steps: {n}.</p>");
    }
    out
}

pub(super) fn render(root: &Path, suites: &[Suite], run: Option<&Run>) -> String {
    let mut images = Images {
        root,
        run: run.map_or("", |r| &r.run_id),
        remaining: evidence::SCREENSHOT_TOTAL,
        seen: BTreeSet::new(),
    };
    let mut index = String::new();
    let mut graphs = String::new();
    for (i, s) in suites.iter().enumerate() {
        let _ = write!(
            index,
            r##"<a href="#suite-{i}"><span>{}</span>{}</a>"##,
            esc(&s.id),
            badge(s.status)
        );
        panel(&mut graphs, s, i, &mut images);
    }
    if suites.is_empty() {
        graphs.push_str("<p>No suites found.</p>");
    }
    let provenance = run.map_or_else(
        || "<p>No saved run · current declarations</p>".into(),
        |r| overview(r, suites),
    );
    let verdict = badge(run.map_or(Status::NoRun, |r| r.status));
    let count = suites.len().to_string();
    let mut out = String::new();
    let mut rest = include_str!("template.html");
    while let Some((before, tail)) = rest.split_once("{{") {
        let (key, after) = tail.split_once("}}").expect("valid embedded template");
        out.push_str(before);
        out.push_str(match key {
            "css" => include_str!("report.css"),
            "index" => &index,
            "graphs" => &graphs,
            "provenance" => &provenance,
            "verdict" => &verdict,
            "count" => &count,
            _ => unreachable!("unknown template key"),
        });
        rest = after;
    }
    out.push_str(rest);
    out
}
