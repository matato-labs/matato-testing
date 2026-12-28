use super::*;

#[cucumber::then("describes interactive suites without target and rejects unsupported steps")]
fn describes_interactive_suites_without_target_and_rejects_unsupported_steps(
    world: &mut crate::World,
) {
    let root = world.take::<tempfile::TempDir>();
    let root = root.path();
    let mut suite = manifest();
    save(root, &suite);
    let report = result(
        cli(root)
            .args(["describe", "--id", SCENARIO])
            .output()
            .unwrap(),
        0,
    );
    assert!(report.contains("fresh_context"));
    assert!(report.contains("Create, update, and delete"));
    assert!(!report.contains("Synthetic Alpha"));
    assert!(!root.join(".matato-testing/results").exists());

    let execute = |args: &[&str], code| {
        result(
            cli(root)
                .args(["execute", "--id", SCENARIO])
                .args(args)
                .output()
                .unwrap(),
            code,
        )
    };
    assert!(execute(&[], 2).contains("required binding missing"));
    assert!(
        execute(&["--origin", "http://localhost:8000"], 3)
            .contains("binding is invalid or does not match")
    );
    assert!(
        execute(
            &["--fixture", FIXTURE, "--origin", "http://localhost:8000"],
            3
        )
        .contains("binding is invalid or does not match")
    );

    let step = &mut suite["scenarios"][0]["steps"][0];
    step["script"] = json!("not allowed on a typed action");
    save(root, &suite);
    let report = result(
        cli(root)
            .args(["describe", "--id", SCENARIO])
            .output()
            .unwrap(),
        3,
    );
    assert!(report.contains("invalid interactive browser manifest"));
    assert!(execute(&["--fixture", FIXTURE], 2).contains("invalid or unsupported suite manifest"));
}

#[cucumber::then("interactive paths allow one trailing slash only on valid paths")]
fn interactive_paths_allow_one_trailing_slash_only_on_valid_paths(world: &mut crate::World) {
    let dir = world.take::<tempfile::TempDir>();
    let mut suite = existing_manifest();
    suite["scenarios"][0]["steps"] = directory_steps();
    let describe = |suite: &Value| {
        save(dir.path(), suite);
        cli(dir.path())
            .args(["describe", "--id", SCENARIO])
            .output()
            .unwrap()
    };
    result(describe(&suite), 0);
    for path in [
        "//",
        "//host/",
        "/a//",
        "/a//b/",
        "/./",
        "/a/../",
        "/%2e%2e/",
        "relative/",
        "/a\\b/",
        "/a/#fragment",
        "/a/?x=1&x=2",
    ] {
        suite["scenarios"][0]["steps"][0]["path"] = json!(path);
        assert!(
            result(describe(&suite), 3).contains("invalid interactive browser manifest"),
            "{path}"
        );
    }
}

#[cucumber::then("existing app requires an explicit selection and a runtime origin")]
fn existing_app_requires_an_explicit_selection_and_a_runtime_origin(world: &mut crate::World) {
    let dir = world.take::<tempfile::TempDir>();
    let root = dir.path();
    let describe = || {
        cli(root)
            .args(["describe", "--id", SCENARIO])
            .output()
            .unwrap()
    };
    let mut suite = existing_manifest();
    save(root, &suite);
    let output = result(describe(), 0);
    assert!(output.contains("fresh_context"));
    assert!(!output.contains("Saved browser origin"));
    assert!(!output.contains("Synthetic Alpha"));
    assert!(!root.join(".matato-testing/results").exists());

    let execute = |args: &[&str], code| {
        result(
            cli(root)
                .env_remove("MATATO_BROWSER_DRIVER_DIR")
                .args(["execute", "--verbose"])
                .args(args)
                .output()
                .unwrap(),
            code,
        )
    };
    let origin = "http://localhost:8000";
    assert!(execute(&["--all", "--origin", origin], 2).contains("requires explicit selection"));
    assert!(execute(&["--id", SCENARIO], 2).contains("requires --origin"));
    let mismatch = "binding is invalid or does not match";
    assert!(
        execute(
            &["--id", SCENARIO, "--fixture", FIXTURE, "--origin", origin],
            3
        )
        .contains(mismatch)
    );
    assert!(execute(&["--id", SCENARIO, "--origin", origin], 2).contains("platform unavailable"));

    for origin in [
        "https://user:pass@matato.example.invalid",
        "https://matato.example.invalid/settings",
        "http://matato.example.invalid",
    ] {
        let output = execute(&["--id", SCENARIO, "--origin", origin], 2);
        assert!(
            output.contains(mismatch) && !output.contains(origin),
            "{output}"
        );
    }
    suite["origin"] = json!(origin);
    save(root, &suite);
    assert!(result(describe(), 3).contains("invalid interactive browser manifest"));
    let bulk = execute(&["--all", "--origin", origin], 2);
    assert!(bulk.contains("no eligible suites"), "{bulk}");
    assert!(bulk.contains("requires explicit selection"), "{bulk}");
    let report: Value = serde_json::from_slice(
        &fs::read(root.join(".matato-testing/results/latest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(report["suites"][0]["status"], "excluded");
    assert!(
        execute(&["--id", SCENARIO, "--origin", origin], 2)
            .contains("invalid or unsupported suite manifest")
    );
}
