use super::{Output, RunSummary, SuiteRow, assertion, display_label, status, step, suite_line};
use crate::evidence::{Evidence, SafeScenarioResult, StepEvidence, StepScope};
use std::{collections::BTreeMap, fmt::Write};

// None is suite-level authentication setup, not a scenario ID.
type SuiteSteps<'a> = BTreeMap<Option<&'a str>, Vec<&'a StepEvidence>>;

pub(super) fn markdown(out: &mut Output, run: &RunSummary, evidence: Option<&Evidence>) {
    let mut by_suite = BTreeMap::<&str, SuiteSteps<'_>>::new();
    if let Some(evidence) = evidence {
        for step in &evidence.steps {
            by_suite
                .entry(step.key.suite_id.as_str())
                .or_default()
                .entry(match &step.key.scope {
                    StepScope::Scenario(id) => Some(id.as_str()),
                    StepScope::Authentication(_) => None,
                })
                .or_default()
                .push(step);
        }
    }

    for suite in &run.suites {
        let steps = by_suite.remove(suite.id.as_str()).unwrap_or_default();
        suite_details(out, suite, evidence, steps);
    }

    if let Some(evidence) = evidence
        && !by_suite.is_empty()
    {
        out.raw("\n## Other steps\n");
        for steps in by_suite.into_values() {
            ungrouped(out, evidence, steps);
        }
    }
}

fn suite_details<'a>(
    out: &mut Output,
    suite: &'a SuiteRow,
    evidence: Option<&Evidence>,
    mut steps: SuiteSteps<'a>,
) {
    out.raw(&format!("\n## {}\n", display_label(&suite.id, true)));
    out.row(&suite_line(suite, true));
    if let (Some(evidence), Some(rows)) = (evidence, steps.remove(&None)) {
        out.raw("\n### Authentication setup\n");
        for row in rows {
            out.row(&step::step_line(row, evidence, true, true));
        }
    }
    for scenario in &suite.scenarios {
        scenario_heading(out, scenario);
        if let (Some(evidence), Some(rows)) = (evidence, steps.remove(&Some(scenario.id.as_str())))
        {
            scenario_steps(out, evidence, rows);
        }
    }
    if let Some(evidence) = evidence
        && !steps.is_empty()
    {
        out.raw("\n### Other suite steps\n");
        ungrouped(out, evidence, steps);
    }
}

fn scenario_steps(out: &mut Output, evidence: &Evidence, rows: Vec<&StepEvidence>) {
    for row in rows {
        out.row(&step::scenario_step_line(row, evidence));
    }
}

fn scenario_heading(out: &mut Output, scenario: &SafeScenarioResult) {
    out.raw(&format!(
        "\n### Scenario {}: {}\n",
        display_label(&scenario.id, true),
        status(scenario.status)
    ));
    let mut detail = String::new();
    if let Some(step) = &scenario.failing_step {
        let _ = write!(detail, "Failing step: {}", display_label(step, true));
    }
    assertion(
        &mut detail,
        scenario.detail,
        scenario.expected,
        scenario.actual,
    );
    if !detail.is_empty() {
        out.row(detail.trim_start_matches("; "));
    }
}

fn ungrouped(out: &mut Output, evidence: &Evidence, steps: SuiteSteps<'_>) {
    for row in steps.into_values().flatten() {
        out.row(&step::step_line(row, evidence, true, true));
    }
}
