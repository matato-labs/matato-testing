//! A read-only view of saved scenario descriptions. Never resolves a target.

use crate::{
    contract::{self, Selector, review},
    evidence::SafeLabel,
    terminal,
};
use comfy_table::Table;
use std::{fmt::Write, path::Path};

pub enum Request {
    Suites,
    Scenarios(Selector),
    Details(Selector),
}

pub fn run(root: &Path, request: Request) -> Result<String, &'static str> {
    let root = contract::project_root(root)?;
    let mut output = String::new();
    let (selector, ids_only) = match request {
        Request::Suites => {
            for id in contract::suite_ids(&root)? {
                let _ = writeln!(output, "{id}");
            }
            return Ok(output);
        }
        Request::Scenarios(selector) => (selector, true),
        Request::Details(selector) => (selector, false),
    };
    for selection in contract::lookup(&root, &selector)? {
        let review = review::read(&root, selection)?;
        if ids_only {
            for scenario in review.scenarios {
                let _ = writeln!(output, "{}", scenario.id);
            }
        } else {
            if !output.is_empty() {
                output.push('\n');
            }
            details(&mut output, &review);
        }
    }
    Ok(output)
}

fn details(output: &mut String, review: &review::Review) {
    let _ = writeln!(output, "Suite: {}", SafeLabel::id(&review.suite).as_str());
    for scenario in &review.scenarios {
        let title = SafeLabel::id(&scenario.id);
        let description = plain(scenario.description.as_deref(), "No description.");
        let _ = write!(output, "\nScenario: {}\n{description}\n\n", title.as_str());
        if scenario.steps.is_empty() && scenario.cleanup.is_none() {
            output.push_str("No steps declared.\n");
        } else {
            let _ = writeln!(output, "{}", step_table(scenario));
        }
    }
}

fn step_table(scenario: &review::Scenario) -> Table {
    let mut table = terminal::table(&["#", "Step", "Description"]);
    for (index, step) in scenario.steps.iter().enumerate() {
        table.add_row([
            (index + 1).to_string(),
            SafeLabel::id(&step.id).as_str().into(),
            match step.action {
                Some(action) => format!("{action}: {}", plain(step.description.as_deref(), "-")),
                None => plain(step.description.as_deref(), "-"),
            },
        ]);
    }
    if let Some(step) = &scenario.cleanup {
        table.add_row([
            "-".into(),
            format!("{} (cleanup)", SafeLabel::id(&step.id).as_str()),
            plain(step.description.as_deref(), "-"),
        ]);
    }
    table
}

fn plain(value: Option<&str>, missing: &str) -> String {
    const MAX_CHARS: usize = 2048;
    let value = value.unwrap_or_default();
    let end = value
        .char_indices()
        .nth(MAX_CHARS)
        .map_or(value.len(), |(index, _)| index);
    let safe: String = value[..end].chars().map(|ch| {
        if ch.is_control() || matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            ' '
        } else {
            ch
        }
    }).collect();
    let mut text = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        text.push_str(missing);
    } else if end < value.len() {
        text.push_str("...");
    }
    text
}
