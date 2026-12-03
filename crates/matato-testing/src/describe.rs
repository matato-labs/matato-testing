//! A read-only view of saved scenario descriptions. Never resolves a target.

use crate::{contract::review, evidence::SafeLabel, terminal};
use comfy_table::Table;
use std::{fmt::Write, path::Path};

pub fn run(root: &Path, id: &str) -> Result<String, &'static str> {
    let review = review::read(root, id)?;
    let mut output = format!("Suite: {}\n", SafeLabel::id(&review.suite).as_str());
    if let Some(origin) = review.origin {
        let _ = writeln!(output, "Saved browser origin: {origin}");
    }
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
    Ok(output)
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
