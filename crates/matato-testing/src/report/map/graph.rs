use super::{Case, Status, Suite, view::esc};
use serde_json::Value;
use std::fmt::Write;

struct Node<'a> {
    label: String,
    kind: String,
    css: &'static str,
    step: Option<&'a Value>,
    children: Vec<usize>,
    depth: usize,
    x: usize,
}
impl<'a> Node<'a> {
    fn new(label: String, kind: String, css: &'static str, step: Option<&'a Value>) -> Self {
        Self {
            label,
            kind,
            css,
            step,
            children: Vec::new(),
            depth: 0,
            x: 0,
        }
    }
    fn y(&self) -> usize {
        12 + self.depth * 82
    }
    fn svg(&self, out: &mut String) {
        let title = esc(&format!("{} · {}", self.kind, self.label));
        let short = if self.label.chars().count() > 25 {
            format!("{}…", self.label.chars().take(24).collect::<String>())
        } else {
            self.label.clone()
        };
        let _ = write!(
            out,
            r#"<g class="stop {}" transform="translate({},{})" tabindex="0" aria-label="{title}"><title>{title}</title><rect width="198" height="50" rx="8"/><text class="kind" x="12" y="17">{}</text><text x="12" y="37">{}</text></g>"#,
            self.css,
            self.x - 99,
            self.y(),
            esc(&self.kind),
            esc(&short)
        );
    }
}
fn append<'a>(nodes: &mut Vec<Node<'a>>, parent: usize, mut n: Node<'a>) -> usize {
    let idx = nodes.len();
    n.depth = nodes[parent].depth + 1;
    nodes[parent].children.push(idx);
    nodes.push(n);
    idx
}
fn insert<'a>(nodes: &mut Vec<Node<'a>>, case: &'a Case) {
    let mut parent = 0;
    if let Some(decl) = &case.declaration {
        let steps = decl
            .steps
            .iter()
            .map(|s| (s, false))
            .chain(decl.cleanup.iter().map(|s| (s, true)));
        for (step, cleanup) in steps {
            let id = step["id"].as_str().unwrap_or_default();
            let failed = case.status == Status::Fail
                && case.result.as_ref().and_then(|r| r.failing_step.as_deref()) == Some(id);
            let phase = if cleanup {
                "Cleanup"
            } else if step["precondition"] == true {
                "Precondition"
            } else {
                "Step"
            };
            let kind = if failed {
                "×  Failing step".into()
            } else if let Some(status) = step["status"].as_u64() {
                format!("{phase} · expects {status}")
            } else {
                phase.into()
            };
            let shared = nodes[parent]
                .children
                .iter()
                .copied()
                .find(|&i| nodes[i].step == Some(step) && nodes[i].kind == kind);
            parent = shared.unwrap_or_else(|| {
                append(
                    nodes,
                    parent,
                    Node::new(
                        id.replace(['.', '-', '_'], " "),
                        kind,
                        if failed { "fail" } else { "step" },
                        Some(step),
                    ),
                )
            });
        }
    }
    let (css, icon, status) = case.status.label();
    append(
        nodes,
        parent,
        Node::new(case.id.clone(), format!("{icon}  {status}"), css, None),
    );
}
// Give each outcome a lane, then center each branch above its leaves.
fn position(nodes: &mut [Node]) -> (usize, usize) {
    let (mut width, mut depth) = (0, 0);
    let mut pending = vec![0];
    while let Some(i) = pending.pop() {
        let n = &mut nodes[i];
        depth = depth.max(n.depth);
        if n.children.is_empty() {
            n.x = width + 112;
            width += 224;
        } else {
            pending.extend(n.children.iter().rev());
        }
    }
    for i in (0..nodes.len()).rev() {
        if let (Some(a), Some(b)) = (nodes[i].children.first(), nodes[i].children.last()) {
            nodes[i].x = nodes[*a].x.midpoint(nodes[*b].x);
        }
    }
    (width, depth * 82 + 84)
}
pub(super) fn svg(s: &Suite) -> String {
    let mut nodes = vec![Node::new(s.id.clone(), "Suite".into(), "start", None)];
    for c in &s.cases {
        insert(&mut nodes, c);
    }
    let (w, h) = position(&mut nodes);
    let mut out = format!(
        r#"<div class="viewport" tabindex="0" aria-label="{} workflow"><svg role="group" aria-label="Declared steps and observed outcomes" viewBox="0 0 {w} {h}" width="{w}" height="{h}">"#,
        esc(&s.id)
    );
    for n in &nodes {
        for &i in &n.children {
            let child = &nodes[i];
            let _ = write!(
                out,
                r#"<path class="wire {}" d="M{} {} V{} H{} V{}"/>"#,
                child.css,
                n.x,
                n.y() + 50,
                n.y() + 66,
                child.x,
                child.y()
            );
        }
    }
    for n in &nodes {
        n.svg(&mut out);
    }
    out.push_str("</svg></div>");
    out
}
