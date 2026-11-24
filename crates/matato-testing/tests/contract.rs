use matato_testing::{
    contract::{ScenarioResult, Status, load},
    execution::{Bindings, Disposition, ExecuteRequest, Execution, Selector},
    planning,
};
use serde_json::json;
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

#[test]
fn loads_saved_v1_scenarios_without_running_recipes() {
    let root = disposable(true);
    load(root.path(), "order-flow", "already-running").unwrap();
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

        let diagnostic = load(root.path(), "order-flow", "local").unwrap_err();
        assert!(diagnostic.contains(error), "{fixture}: {diagnostic}");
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
fn staging_is_not_execution_and_saved_v3_still_requires_exact_approval() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    for args in [
        &["init", "-q"][..],
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--no-verify",
            "--allow-empty",
            "-qm",
            "Disposable project",
        ],
    ] {
        assert!(
            Command::new("git")
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let manifest = json!({"version":3,"kind":"http","id":"order_execution","recipe":{
        "version":2,"id":"order_execution","scenarios":[{"id":"order.ready","steps":[
            {"id":"ready","method":"GET","path":"/ready","status":200}
        ]}]
    }})
    .to_string();
    let draft = json!({"id":"order_execution","revision":1,"plan":"Read fixture readiness.",
        "binding":{"kind":"http","url":"http://127.0.0.1:1/"},
        "files":{"suite.json":{"content":manifest}}
    });
    let id = planning::stage(root, draft.to_string().as_bytes()).unwrap();
    let suite = root.join(".matato-testing/suites/order_execution/suite.json");
    assert!(!suite.exists());
    assert!(root.join(".matato-testing/drafts").join(id).is_dir());

    // An intact new-format suite cannot fall back to legacy replay if its
    // approval is missing. No adapter dispatch or network call is expected.
    fs::create_dir_all(suite.parent().unwrap()).unwrap();
    fs::write(&suite, manifest).unwrap();
    let invocation = Execution::open(ExecuteRequest {
        root: root.to_owned(),
        selector: Selector::parse("order.ready").unwrap(),
        bindings: Bindings {
            url: Some("http://127.0.0.1:1/".into()),
            ..Bindings::default()
        },
    })
    .unwrap();
    let schedule = invocation
        .execute::<()>(|_, _| panic!("unapproved draft dispatched"))
        .unwrap();
    assert_eq!(schedule.verdict, Status::Blocked);
    assert!(
        matches!(schedule.rows[0].disposition, Disposition::Blocked(reason) if reason.contains("approval"))
    );
    // Sidecar uses the pre-MAT-21 digest for the exact V3 bytes and binding above.
    fs::write(suite.with_file_name("approval.json"), json!({
        "version":1,"revision":1,"digest":"0ef735e593bf0e30192a1d23ca66deb6644c610c75ba83065aaefcaa899782a3",
        "binding":{"kind":"http","url":"http://127.0.0.1:1/"},
        "plan":"Read fixture readiness.","files":[".matato-testing/suites/order_execution/suite.json"],
        "reference":"direct controlling terminal confirmation"
    }).to_string()).unwrap();
    let schedule = invocation
        .execute(|_, _| matato_testing::execution::Observed {
            verdict: Status::Pass,
            outcome: (),
        })
        .unwrap();
    assert!(matches!(
        schedule.rows[0].disposition,
        Disposition::Observed(_)
    ));
    let bytes = fs::read_to_string(&suite).unwrap();
    fs::write(&suite, format!("{bytes}\n")).unwrap();
    let schedule = invocation
        .execute::<()>(|_, _| panic!("stale V3 dispatched"))
        .unwrap();
    assert!(
        matches!(schedule.rows[0].disposition, Disposition::Blocked(reason) if reason.contains("approved revision"))
    );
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
