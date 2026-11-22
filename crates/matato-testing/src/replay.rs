use crate::{
    contract::{Scenario, ScenarioResult, Status, VERSION},
    runtime::execute,
};

const MAX_STDOUT_BYTES: usize = 65_536;

pub fn run(scenario: &Scenario, target: &str, run_id: &str) -> ScenarioResult {
    read_result(scenario, target, run_id).unwrap_or_else(|detail| ScenarioResult {
        version: VERSION,
        scenario_id: scenario.id.clone(),
        status: Status::Blocked,
        detail: Some(detail),
        failing_step: None,
        expected: None,
        actual: None,
    })
}

fn read_result(scenario: &Scenario, target: &str, run_id: &str) -> Result<ScenarioResult, String> {
    let output = execute(&scenario.replay, target, run_id)
        .map_err(|error| format!("replay command could not complete: {error}"))?;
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
