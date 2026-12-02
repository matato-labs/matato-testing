use super::{Output, RunSummary, SuiteRow, display_label, first_error, status};
use crate::{
    evidence::{Evidence, SafeLabel, SafeScenarioResult, StepStatus},
    terminal,
};
use comfy_table::{CellAlignment, Table};
use std::{fmt::Write, time::Duration};

const MAX_TERMINAL_ROWS: usize = 100;

pub fn terminal_overview(run: &RunSummary, evidence: Option<&Evidence>) -> String {
    let mut text = format!(
        "{}  {}  {}",
        run.selector.as_str(),
        outcome(run.verdict.into()),
        time(Some(run.elapsed))
    );
    let (passed, count) = scenario_counts(run);
    if count > 0 {
        let _ = write!(text, "  {passed}/{count} scenarios passed");
    }
    if let Some(error) = run.runner_error {
        let _ = write!(text, "\nRunner error: {error}");
    }
    if !run.suites.is_empty() {
        let _ = write!(text, "\n\n{}", terminal_table(run));
    }
    let omitted = rows(run).count().saturating_sub(MAX_TERMINAL_ROWS);
    if omitted > 0 {
        let _ = write!(text, "\n{omitted} more rows omitted.");
    }
    if let Some(error) = first_error(run, evidence, false) {
        let _ = write!(text, "\n\nFirst issue: {error}");
    }
    text.push('\n');
    text
}

/// Format a single live row without waiting to measure the remaining rows.
pub fn terminal_progress(suite: &SafeLabel, scenario: &SafeScenarioResult, first: bool) -> String {
    let mut text = String::new();
    if first {
        let _ = writeln!(
            text,
            "{:<24} {:<38} {:<8} {:>10}",
            "Suite", "Scenario", "Result", "Time"
        );
        let _ = writeln!(text, "{:-<24} {:-<38} {:-<8} {:-<10}", "", "", "", "");
    }
    let _ = writeln!(
        text,
        "{:<24} {:<38} {:<8} {:>10}",
        suite.as_str(),
        scenario.id.as_str(),
        outcome(scenario.status),
        time(scenario.elapsed),
    );
    text
}

fn terminal_table(run: &RunSummary) -> Table {
    let show_suite = run.suites.len() != 1 || run.suites[0].id.as_str() != run.selector.as_str();
    let first = usize::from(!show_suite);
    let mut table = terminal::table(&["Suite", "Scenario", "Result", "Time"][first..]);
    if let Some(column) = table.column_mut(3 - first) {
        column.set_cell_alignment(CellAlignment::Right);
    }
    for (suite, scenario) in rows(run).take(MAX_TERMINAL_ROWS) {
        table.add_row(
            cells(suite, scenario, false)
                .into_iter()
                .skip(first)
                .collect::<Vec<_>>(),
        );
    }
    table
}

pub(super) fn markdown(out: &mut Output, run: &RunSummary) {
    if run.suites.is_empty() {
        return;
    }
    out.raw("\n## Scenarios\n");
    let (passed, count) = scenario_counts(run);
    if count > 0 {
        out.raw(&format!("{passed}/{count} scenarios passed.\n"));
    }
    out.raw("| Suite | Scenario | Result | Time |");
    out.raw("| --- | --- | --- | ---: |");
    for (suite, scenario) in rows(run) {
        let [suite, scenario, result, duration] = cells(suite, scenario, true);
        out.raw(&format!("| {suite} | {scenario} | {result} | {duration} |"));
    }
}

fn scenario_counts(run: &RunSummary) -> (usize, usize) {
    run.suites.iter().flat_map(|suite| &suite.scenarios).fold(
        (0, 0),
        |(passed, count), scenario| {
            (
                passed + usize::from(scenario.status == StepStatus::Pass),
                count + 1,
            )
        },
    )
}

fn rows(run: &RunSummary) -> impl Iterator<Item = (&SuiteRow, Option<&SafeScenarioResult>)> {
    run.suites.iter().flat_map(|suite| {
        let empty = suite.scenarios.is_empty().then_some(None);
        empty
            .into_iter()
            .chain(suite.scenarios.iter().map(Some))
            .map(move |scenario| (suite, scenario))
    })
}

fn cells(suite: &SuiteRow, scenario: Option<&SafeScenarioResult>, markdown: bool) -> [String; 4] {
    let (name, result, duration) = match scenario {
        Some(scenario) => (
            display_label(&scenario.id, markdown),
            outcome(scenario.status),
            scenario.elapsed,
        ),
        None => (
            "-".into(),
            suite
                .verdict
                .map_or("EXCLUDED".into(), |value| outcome(value.into())),
            suite.elapsed,
        ),
    };
    [
        display_label(&suite.id, markdown),
        name,
        result,
        time(duration),
    ]
}

fn outcome(value: StepStatus) -> String {
    status(value).to_ascii_uppercase().replace('_', " ")
}

fn time(duration: Option<Duration>) -> String {
    duration.map_or_else(
        || "-".into(),
        |duration| format!("{} ms", duration.as_millis()),
    )
}
