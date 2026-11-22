use matato_testing::contract::{ScenarioResult, Status, load};
use std::{fs, path::Path, process::Command};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/contract");
const PROJECT: &str = ".matato-testing/project.json";
const SUITE: &str = ".matato-testing/suites/order-flow/suite.json";
const PLAN: &str = ".matato-testing/suites/order-flow/plan.md";
const RECIPE: &str = "recipes/not-run.sh";

fn disposable(copy_recipe: bool) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let files = [PROJECT, SUITE, PLAN]
        .into_iter()
        .chain(copy_recipe.then_some(RECIPE));
    for file in files {
        let dest = root.path().join(file);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(Path::new(FIXTURES).join("valid").join(file), dest).unwrap();
    }
    root
}

fn cli(action: &str, root: &Path, profile: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_matato-testing"))
        .arg(action)
        .arg(root)
        .args(["order-flow", profile])
        .output()
        .unwrap()
}

#[test]
fn approves_checked_in_business_scenarios_without_running_recipes() {
    let root = disposable(true);
    for profile in ["local", "already-running"] {
        let output = cli("validate", root.path(), profile);
        assert!(output.status.success(), "{output:?}");
    }
    let loaded = load(root.path(), "order-flow", "local").unwrap();
    let second = &loaded.suite.scenarios[1];
    assert_eq!(second.id, "order.payment-declined");
    assert_eq!(second.replay.args, ["order.payment-declined"]);
    assert_eq!(second.replay.program, loaded.root.join(RECIPE));
    assert_eq!(second.replay.cwd, loaded.root);
    assert!(!root.path().join("command-was-run").exists());
}

#[test]
fn rejects_invalid_contracts_before_any_recipe_runs() {
    for (fixture, file, error) in [
        (
            "project-version.json",
            PROJECT,
            "unsupported project version",
        ),
        ("suite-version.json", SUITE, "unsupported suite version"),
        ("duplicate-profile.json", PROJECT, "duplicate profile ID"),
        ("duplicate-scenario.json", SUITE, "duplicate scenario ID"),
        ("missing-replay.json", SUITE, "missing field `replay`"),
        ("missing-program.json", SUITE, "recipes/missing.sh"),
        ("timeout.json", SUITE, "timeout_ms"),
        ("traversal.json", SUITE, "root-relative"),
        (
            "fenced-plan.md",
            PLAN,
            "missing: [\"order.payment-declined\"]",
        ),
        ("duplicate-plan.md", PLAN, "duplicate plan scenario ID"),
        ("extra-plan.md", PLAN, "extra: [\"order.cancelled\"]"),
    ] {
        let root = disposable(true);
        fs::copy(
            Path::new(FIXTURES).join("invalid").join(fixture),
            root.path().join(file),
        )
        .unwrap();

        let output = cli("run", root.path(), "local");
        assert_eq!(output.status.code(), Some(3), "{fixture}: {output:?}");
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(diagnostic.contains(error), "{fixture}: {diagnostic}");
        assert!(output.stdout.is_empty(), "{fixture}");
        assert!(!root.path().join("command-was-run").exists(), "{fixture}");
        assert!(
            !root.path().join(".matato-testing/results").exists(),
            "{fixture}"
        );
    }
}

#[cfg(unix)]
#[test]
fn rejects_recipe_symlink_outside_project() {
    let outside = disposable(true);
    let root = disposable(false);
    let recipe = root.path().join(RECIPE);
    fs::create_dir(recipe.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(outside.path().join(RECIPE), recipe).unwrap();

    let error = load(root.path(), "order-flow", "local").unwrap_err();
    assert!(error.contains("escapes project root"), "{error}");
}

#[test]
fn ties_recipe_verdict_to_the_requested_scenario() {
    let mut result: ScenarioResult = serde_json::from_str(
        r#"{
        "version":1,"scenario_id":"order.payment-declined","status":"fail",
        "failing_step":"verify-rejection","expected":"declined","actual":"confirmed"
    }"#,
    )
    .unwrap();
    result.validate_for("order.payment-declined").unwrap();
    assert_eq!(result.status.exit_code(), 1);
    assert!(result.validate_for("order.placed").is_err());
    result.status = Status::Blocked;
    assert!(result.validate_for("order.payment-declined").is_err());
    result.detail = Some("No declined-payment fixture is available".into());
    result.validate_for("order.payment-declined").unwrap();
    assert_eq!(result.status.exit_code(), 2);
    result.version = 2;
    assert!(result.validate_for("order.payment-declined").is_err());
}
