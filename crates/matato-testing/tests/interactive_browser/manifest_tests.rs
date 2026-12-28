use super::*;

#[cucumber::given(expr = "the {word} widget suite")]
fn widget_suite(world: &mut crate::World, kind: String) {
    let dir = tempfile::tempdir().unwrap();
    let suite = match kind.as_str() {
        "managed" => manifest(),
        "existing" => existing_manifest(),
        "scripted" => {
            let mut suite = manifest();
            suite["scenarios"][0]["steps"][0]["script"] = json!("not allowed on a typed action");
            suite
        }
        "saved-origin" => {
            let mut suite = existing_manifest();
            suite["origin"] = json!("http://localhost:8000");
            suite
        }
        _ => panic!("unknown widget suite {kind}"),
    };
    save(dir.path(), &suite);
    world.put(dir);
}

#[cucumber::given(expr = "a widget directory suite navigating to {word}")]
fn widget_directory(world: &mut crate::World, path: String) {
    let dir = tempfile::tempdir().unwrap();
    let mut suite = existing_manifest();
    suite["scenarios"][0]["steps"] = directory_steps();
    suite["scenarios"][0]["steps"][0]["path"] = json!(path);
    save(dir.path(), &suite);
    world.put(dir);
}

#[cucumber::when(regex = r"^I run the widget CLI with (.+)$")]
fn widget_cli(world: &mut crate::World, args: String) {
    let dir = world.take::<tempfile::TempDir>();
    let output = cli(dir.path())
        .env_remove("MATATO_BROWSER_DRIVER_DIR")
        .args(args.split_whitespace())
        .output()
        .unwrap();
    world.put(output);
    world.put(dir);
}

#[cucumber::then(expr = "the widget description includes {string} without running the suite")]
fn description(world: &mut crate::World, expected: String) {
    let report = result(world.take::<Output>(), 0);
    assert!(report.contains("fresh_context"));
    assert!(report.contains(&expected));
    assert!(!report.contains("Saved browser origin"));
    assert!(!report.contains("Synthetic Alpha"));
    let dir = world.take::<tempfile::TempDir>();
    assert!(!dir.path().join(".matato-testing/results").exists());
}

#[cucumber::then(expr = "the widget CLI exits with {int} and reports {string}")]
fn check_report(world: &mut crate::World, code: i32, expected: String) {
    let report = result(world.take::<Output>(), code);
    assert!(report.contains(&expected), "{report}");
    world.put(report);
}

#[cucumber::then(expr = "the widget CLI conceals {word}")]
fn concealed(world: &mut crate::World, origin: String) {
    let report = world.take::<String>();
    assert!(!report.contains(&origin), "{report}");
}

#[cucumber::then("the widget suite is excluded from bulk execution")]
fn excluded(world: &mut crate::World) {
    let bulk = world.take::<String>();
    assert!(bulk.contains("requires explicit selection"), "{bulk}");
    let dir = world.take::<tempfile::TempDir>();
    let report: Value = serde_json::from_slice(
        &fs::read(dir.path().join(".matato-testing/results/latest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(report["suites"][0]["status"], "excluded");
}
