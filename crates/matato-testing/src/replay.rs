use crate::{
    contract::{Scenario, ScenarioResult, Status, VERSION},
    evidence::{
        Diagnostic, Evidence, Phase, SafeLabel, SafeScenarioResult, SafeValue, StepEvidence,
        StepKey, StepPayload, StepStatus,
    },
    runtime::{self, CommandOutput, MAX_STDOUT_BYTES},
};
use std::time::Instant;

pub fn run(scenario: &Scenario, target: &str, run_id: &str) -> ScenarioResult {
    runtime::execute(&scenario.replay, target, run_id)
        .map_err(|error| format!("replay command could not complete: {error}"))
        .and_then(|output| read_result(scenario, output))
        .unwrap_or_else(|detail| ScenarioResult {
            version: VERSION,
            scenario_id: scenario.id.clone(),
            status: Status::Blocked,
            detail: Some(detail),
            failing_step: None,
            expected: None,
            actual: None,
        })
}

/// Observe the process and the verified result envelope, not the recipe internals.
pub fn run_with_evidence(
    suite_id: &str,
    scenario: &Scenario,
    target: &str,
    run_id: &str,
    evidence: &mut Evidence,
) -> SafeScenarioResult {
    observe(suite_id, scenario, (target, run_id, false), evidence)
}

pub(crate) fn observe(
    suite_id: &str,
    scenario: &Scenario,
    (target, run_id, clear_env): (&str, &str, bool),
    evidence: &mut Evidence,
) -> SafeScenarioResult {
    let started = Instant::now();
    let (output, mut observation) =
        runtime::execute_observed(&scenario.replay, target, run_id, clear_env);
    let result = match output {
        Ok(output) if output.exit_code.is_some() => {
            read_result(scenario, output).map_err(|_| Diagnostic::InvalidRecipeResult)
        }
        Ok(_) => Err(Diagnostic::SupervisionFailed),
        Err(_) => Err(runtime::command_diagnostic(
            true,
            Diagnostic::SupervisionFailed,
        )),
    };
    if let Some(process) = &mut observation {
        process.recipe_assertions_verified = result.is_ok();
    }
    let elapsed = Some(started.elapsed());
    let safe = match &result {
        Ok(result) => SafeScenarioResult::from_verified_recipe(result, elapsed),
        Err(diagnostic) => SafeScenarioResult {
            id: SafeLabel::id(&scenario.id),
            status: StepStatus::Blocked,
            elapsed,
            detail: Some(SafeValue::Diagnostic(*diagnostic)),
            failing_step: None,
            expected: None,
            actual: None,
        },
    };
    evidence.record(StepEvidence {
        key: StepKey::new(suite_id, &scenario.id, "process"),
        phase: Phase::Replay,
        elapsed,
        status: safe.status,
        detail: safe.detail,
        expected: safe.expected,
        actual: safe.actual,
        payload: runtime::command_payload(observation),
    });
    if let Ok(result) = result
        && result.status != Status::Pass
        && let Some(step) = &safe.failing_step
    {
        evidence.record(StepEvidence {
            key: StepKey::new(suite_id, &scenario.id, step.as_str()),
            phase: Phase::Replay,
            elapsed: None,
            status: safe.status,
            detail: safe.detail,
            expected: safe.expected,
            actual: safe.actual,
            payload: StepPayload::RecipeReported,
        });
    }
    safe
}

fn read_result(scenario: &Scenario, output: CommandOutput) -> Result<ScenarioResult, String> {
    let code = output
        .exit_code
        .ok_or("replay command terminated without an exit code (possible signal)")?;
    if output.stdout.len() > MAX_STDOUT_BYTES {
        return Err(format!("replay stdout exceeds {MAX_STDOUT_BYTES} bytes"));
    }
    let stdout = std::str::from_utf8(&output.stdout)
        .map_err(|error| format!("replay stdout is not UTF-8: {error}"))?;
    let result: ScenarioResult = serde_json::from_str(stdout)
        .map_err(|error| format!("invalid replay result JSON: {error}"))?;
    result.validate_for(&scenario.id)?;
    let expected = result.status.exit_code();
    if code != i32::from(expected) {
        return Err(format!(
            "replay command exit code {code} does not match result status (expected {expected})"
        ));
    }
    Ok(result)
}
