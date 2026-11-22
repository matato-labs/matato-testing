#![cfg(unix)]

use matato_testing::{
    contract::{CommandSpec, RuntimeProfile, Scenario, Status, load},
    replay,
};
use serde_json::json;
use std::{fs, path::Path, process::Command};

const RECIPE: &str = "recipes/replay.sh";
const TARGET: &str = "disposable fixture";
const RUN_ID: &str = "replay-test";

fn disposable() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("recipes")).unwrap();
    fs::create_dir(root.path().join("work")).unwrap();
    fs::write(root.path().join("work/cwd-marker"), "").unwrap();
    // Keep the writable descriptor out of sibling test forks.
    assert!(
        Command::new("cp")
            .arg("-p")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/replay/recipe.sh"))
            .arg(root.path().join(RECIPE))
            .status()
            .unwrap()
            .success()
    );
    root
}

#[test]
fn replays_selected_saved_commands_with_independent_fixtures() {
    let root = disposable();
    let config = root.path().join(".matato-testing");
    let suite = config.join("suites/checkout");
    fs::create_dir_all(&suite).unwrap();
    let command =
        |args| json!({"program": RECIPE, "args": args, "cwd": "work", "timeout_ms": 5000});
    fs::write(
        config.join("project.json"),
        json!({"version": 1, "profiles": [{"id": "local", "runtime": {
            "kind": "external", "target": TARGET, "readiness": command(Vec::<&str>::new())
        }}]})
        .to_string(),
    )
    .unwrap();
    let scenarios = [
        ("payment-declined", "fail"),
        ("fixture-unavailable", "blocked"),
        ("order-placed", "pass"),
    ];
    fs::write(
        suite.join("suite.json"),
        json!({"version": 1, "id": "checkout", "scenarios": scenarios.map(|(id, mode)| json!({
            "id": id, "replay": command(vec![id, mode, "literal $HOME; echo split", ""])
        }))})
        .to_string(),
    )
    .unwrap();
    fs::write(
        suite.join("plan.md"),
        "## Scenario: order-placed\n## Scenario: fixture-unavailable\n## Scenario: payment-declined\n",
    )
    .unwrap();

    let loaded = load(root.path(), "checkout", "local").unwrap();
    let RuntimeProfile::External { target, .. } = &loaded.profile else {
        panic!("expected local external fixture profile");
    };
    let saved = &loaded.suite.scenarios;
    let work = root.path().join("work");
    assert!(!work.join("invocations").exists());

    // Run the last scenario alone, then exercise the full sequence on the same target.
    assert_eq!(replay::run(&saved[2], target, RUN_ID).status, Status::Pass);
    for (scenario, status) in saved
        .iter()
        .zip([Status::Fail, Status::Blocked, Status::Pass])
    {
        let result = replay::run(scenario, target, RUN_ID);
        assert_eq!(result.scenario_id, scenario.id);
        assert_eq!(result.status, status, "{result:?}");
        assert!(!work.join("owned-fixture").exists(), "{result:?}");
        if status == Status::Fail {
            assert_eq!(result.failing_step.as_deref(), Some("verify-rejection"));
            assert_eq!(result.expected.as_deref(), Some("declined"));
            assert_eq!(result.actual.as_deref(), Some("confirmed"));
        }
        if status == Status::Blocked {
            assert_eq!(result.detail.as_deref(), Some("Missing payment fixture"));
        }
    }
    assert_eq!(
        fs::read_to_string(work.join("invocations")).unwrap(),
        "order-placed\npayment-declined\nfixture-unavailable\norder-placed\n"
    );
}

#[test]
fn invalid_or_interrupted_commands_never_report_an_assertion_verdict() {
    let root = disposable();
    let mut scenario = Scenario {
        id: "order-placed".into(),
        replay: CommandSpec {
            program: root.path().join(RECIPE),
            args: vec!["order-placed".into(), "limit".into()],
            cwd: root.path().join("work"),
            timeout_ms: 5000,
        },
    };
    assert_eq!(replay::run(&scenario, TARGET, RUN_ID).status, Status::Pass);
    for (mode, diagnostic) in [
        ("empty", "JSON"),
        ("malformed", "JSON"),
        ("non-utf8", "UTF-8"),
        ("extra", "JSON"),
        ("wrong-id", "scenario ID"),
        ("wrong-version", "version"),
        ("missing-detail", "requires detail"),
        ("overflow", "65536"),
        ("mismatch", "exit code 1"),
        ("signal", "signal"),
        ("timeout", "time"),
        ("missing-program", "command"),
    ] {
        scenario.replay.args[1] = mode.into();
        scenario.replay.timeout_ms = if mode == "timeout" { 50 } else { 5000 };
        if mode == "missing-program" {
            fs::remove_file(&scenario.replay.program).unwrap();
        }
        let result = replay::run(&scenario, TARGET, RUN_ID);
        assert_eq!(result.status, Status::Blocked, "{mode}: {result:?}");
        assert!(
            result.validate_for(&scenario.id).is_ok(),
            "{mode}: {result:?}"
        );
        assert!(
            result.detail.as_deref().unwrap().contains(diagnostic),
            "{mode}: {result:?}"
        );
        assert!(result.failing_step.is_none(), "{mode}: {result:?}");
    }
}
