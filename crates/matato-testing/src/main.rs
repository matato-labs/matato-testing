use matato_testing::{
    baseline,
    contract::{
        self, Cleanup, LoadedSuite, RunReport, RuntimeProfile, ScenarioResult, Status, VERSION,
    },
    replay, report,
    runtime::{self, Runtime},
};
use std::{
    env,
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

const USAGE: &str = "Usage:
  matato-testing validate <root> <suite-id> <profile-id>
  matato-testing run <root> <suite-id> <profile-id>
  matato-testing publish-baseline <root> <suite-id>";

fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let args = args
        .iter()
        .map(|arg| arg.to_str())
        .collect::<Option<Vec<_>>>();
    match cli(args.as_deref().unwrap_or_default()) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(3)
        }
    }
}

fn cli(args: &[&str]) -> Result<u8, String> {
    match args {
        ["--help" | "-h"] => println!("{USAGE}"),
        ["validate", root, suite, profile] => {
            contract::load(Path::new(root), suite, profile)?;
            println!("valid: {suite} ({profile})");
        }
        ["run", root, suite, profile] => {
            return run(contract::load(Path::new(root), suite, profile)?);
        }
        ["publish-baseline", root, suite] => {
            baseline::publish_baseline(Path::new(root), suite)?;
            println!("published baseline: {suite}");
        }
        _ => return Err(USAGE.into()),
    }
    Ok(0)
}

fn run(loaded: LoadedSuite) -> Result<u8, String> {
    let start_revision = baseline::revision(&loaded.root, &loaded.suite.id, &loaded.profile_id)?;
    runtime::install_ctrl_c_handler()?;
    let mut nonce = [0; 16];
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut nonce))
        .map_err(|error| format!("generate run ID: {error}"))?;
    let run_id = format!("{:032x}", u128::from_be_bytes(nonce));
    let (scenarios, cleanup, runtime_error) = execute_suite(&loaded, &run_id);
    let end_revision = baseline::revision(&loaded.root, &loaded.suite.id, &loaded.profile_id)?;
    let report = RunReport {
        version: VERSION,
        suite_id: loaded.suite.id,
        profile_id: loaded.profile_id,
        start_revision,
        end_revision,
        status: report::aggregate(&scenarios, runtime_error.as_deref()),
        runtime_error,
        cleanup,
        scenarios,
    };
    report::write_latest(&loaded.root, &report)?;
    eprintln!("{}", report::terminal_summary(&report));
    io::stdout()
        .write_all(report::json(&report)?.as_bytes())
        .map_err(|error| format!("write report to stdout: {error}"))?;
    Ok(report.status.exit_code())
}

fn execute_suite(
    loaded: &LoadedSuite,
    run_id: &str,
) -> (Vec<ScenarioResult>, Cleanup, Option<String>) {
    let target = match &loaded.profile {
        RuntimeProfile::Managed { target, .. } | RuntimeProfile::External { target, .. } => target,
    };
    let mut runtime = Runtime::new(&loaded.profile, run_id);
    let prepare_error = runtime.prepare().err();
    let scenarios = loaded
        .suite
        .scenarios
        .iter()
        .map(|scenario| {
            let detail = prepare_error
                .as_deref()
                .or_else(|| runtime::is_cancelled().then_some("run cancelled"));
            match detail {
                None => replay::run(scenario, target, run_id),
                Some(detail) => ScenarioResult {
                    version: VERSION,
                    scenario_id: scenario.id.clone(),
                    status: Status::Blocked,
                    detail: Some(detail.into()),
                    failing_step: None,
                    expected: None,
                    actual: None,
                },
            }
        })
        .collect();
    let cleanup_required = runtime.cleanup_required();
    let stop_error = runtime.finish().err();
    let cleanup = match (cleanup_required, &stop_error) {
        (_, Some(_)) => Cleanup::Failed,
        (true, None) => Cleanup::Passed,
        (false, None) => Cleanup::NotRequired,
    };
    let errors = [
        prepare_error,
        runtime::is_cancelled().then(|| "run cancelled".into()),
        stop_error,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("; ");
    (scenarios, cleanup, (!errors.is_empty()).then_some(errors))
}
