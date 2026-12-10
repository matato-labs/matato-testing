use super::{Run, Status, Suite, graph};
use std::fmt::Write;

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
fn panel(s: &Suite, i: usize) -> String {
    let mut out = format!(
        r#"<section id="suite-{i}"><div class="panelhead"><div><h2>{}</h2><small>{} scenarios</small></div>{}</div>"#,
        esc(&s.id),
        s.cases.len(),
        badge(s.status)
    );
    if s.cases.is_empty() {
        out.push_str("<p>No scenario results or declarations.</p>");
    } else {
        out.push_str(&graph::svg(s));
    }
    if let Some(d) = &s.diagnostic {
        let _ = write!(out, "<p>{}</p>", esc(d));
    }
    let mut issues = String::new();
    for c in &s.cases {
        let mut parts = Vec::new();
        if c.declaration.is_none() {
            parts.push("Not in current catalog");
        }
        if let Some(row) = &c.result {
            parts.extend(row.failing_step.as_deref());
            parts.extend(row.detail.as_deref());
        }
        if !parts.is_empty() {
            let _ = write!(
                issues,
                "<li><strong>{}</strong> · {}</li>",
                esc(&c.id),
                esc(&parts.join(" · "))
            );
        }
    }
    if !issues.is_empty() {
        let _ = write!(
            out,
            "<details><summary>Result details</summary><ul>{issues}</ul></details>"
        );
    }
    out.push_str(
        "<footer>Steps show declarations. Color marks recorded results.</footer></section>",
    );
    out
}
pub(super) fn render(suites: &[Suite], run: Option<&Run>) -> String {
    let mut index = String::new();
    let mut graphs = String::new();
    for (i, s) in suites.iter().enumerate() {
        let _ = write!(
            index,
            r##"<a href="#suite-{i}"><span>{}</span>{}</a>"##,
            esc(&s.id),
            badge(s.status)
        );
        graphs.push_str(&panel(s, i));
    }
    if suites.is_empty() {
        graphs.push_str("<p>No suites found.</p>");
    }
    let provenance = run.map_or_else(
        || "No saved run · current declarations".into(),
        |r| {
            let mut s = format!("{} · Run <code>{}</code>", esc(&r.selector), esc(&r.run_id));
            if let Some(err) = &r.runner_error {
                let _ = write!(s, " · Runner error: {}", esc(err));
            }
            s
        },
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
