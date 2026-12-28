use super::*;

#[cucumber::when(expr = "the CLI receives {string}")]
fn invoke_selector(world: &mut crate::World, command: String) {
    let project = world.take::<tempfile::TempDir>();
    let catalog = project.path().join(".matato-testing");
    let results = catalog.join("results");
    fs::create_dir_all(&results).unwrap();
    let report = results.join("latest.json");
    fs::write(&report, b"previous report").unwrap();
    // Any discovery would fail on this directory.
    fs::write(catalog.join("suites"), b"not a directory").unwrap();
    let args: Vec<_> = command.split_whitespace().collect();
    let output = catalog_cli(project.path(), &args);
    world.put((output, fs::read(report).unwrap()));
}

#[cucumber::then(expr = "the CLI exits with {int} and leaves the previous report unchanged")]
fn previous_report(world: &mut crate::World, expected: i32) {
    let (output, report) = world.take::<(Output, Vec<u8>)>();
    assert_eq!(output.status.code(), Some(expected), "{output:?}");
    assert_eq!(report, b"previous report");
}

#[cucumber::then(expr = "usage for {word} is printed and the previous report is unchanged")]
fn usage(world: &mut crate::World, name: String) {
    let (output, report) = world.take::<(Output, Vec<u8>)>();
    assert!(output.status.success(), "{output:?}");
    let usage = String::from_utf8_lossy(&output.stdout);
    assert!(usage.contains(&name) && usage.contains("--all") && usage.contains("--id"));
    assert_eq!(report, b"previous report");
}

#[cucumber::given("a saved health scenario and a web suite without bindings")]
fn saved_catalog(world: &mut crate::World) {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    save_http_entry(root, "scenarios", "health", &[("health", "/health")]);
    let suite = root.join(".matato-testing/suites/web/suite.json");
    fs::create_dir_all(suite.parent().unwrap()).unwrap();
    let scenarios = ["web.view", "web.edit"].map(|id| {
        serde_json::json!({
            "id": id, "description": "Check the settings page.", "steps": [
                {"id":"open", "action":"navigate", "path":"/settings"},
                {"id":"check", "action":"assert_url", "path":"/settings"}
            ]
        })
    });
    fs::write(
        suite,
        serde_json::json!({"kind":"interactive_browser", "id":"web", "scenarios":scenarios})
            .to_string(),
    )
    .unwrap();
    let results = root.join(".matato-testing/results");
    fs::create_dir(&results).unwrap();
    let report = results.join("latest.json");
    fs::write(&report, b"previous report").unwrap();
    world.put(project);
}

#[cucumber::when(expr = "I describe the saved catalog with {string}")]
fn describe_catalog(world: &mut crate::World, flags: String) {
    let project = world.take::<tempfile::TempDir>();
    let args: Vec<_> = std::iter::once("describe")
        .chain(flags.split_whitespace())
        .collect();
    let output = catalog_cli(project.path(), &args);
    let report = project.path().join(".matato-testing/results/latest.json");
    world.put((output, fs::read(report).unwrap()));
}

#[cucumber::then(
    expr = "the CLI lists only {string} in order and leaves the previous report unchanged"
)]
fn catalog_ids(world: &mut crate::World, ids: String) {
    let (output, report) = world.take::<(Output, Vec<u8>)>();
    assert!(output.status.success(), "{output:?}");
    let expected = format!("{}\n", ids.replace(' ', "\n"));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    assert_eq!(report, b"previous report");
}

#[cucumber::then("both descriptions are visible and the previous report is unchanged")]
fn catalog_details(world: &mut crate::World) {
    let (output, report) = world.take::<(Output, Vec<u8>)>();
    assert!(output.status.success(), "{output:?}");
    let details = String::from_utf8(output.stdout).unwrap();
    assert!(details.contains("Check the endpoint."));
    assert!(details.contains("Check the settings page."));
    assert!(!details.contains("Saved browser origin"));
    assert_eq!(report, b"previous report");
}

#[cucumber::when("the CLI lists a suite sharing its ID with a scenario")]
fn a_directory_id_wins_over_a_matching_scenario(world: &mut crate::World) {
    let project = world.take::<tempfile::TempDir>();
    let root = project.path();
    save_http_entry(root, "suites", "checkout", &[("health", "/checkout")]);
    save_http_entry(root, "suites", "health", &[("ping", "/health")]);
    let output = catalog_cli(root, &["describe", "--id", "health", "--scenarios"]);
    world.put(output);
}

#[cucumber::then("only the suite member is listed")]
fn listed_member(world: &mut crate::World) {
    let output = world.take::<Output>();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"ping\n");
}

#[cucumber::when("the CLI lists and selects a duplicated scenario ID")]
fn duplicate_scenario_ids_remain_visible_but_cannot_select_a_scenario(world: &mut crate::World) {
    let project = world.take::<tempfile::TempDir>();
    let root = project.path();
    save_http_entry(root, "suites", "a", &[("ping", "/a")]);
    save_http_entry(root, "suites", "b", &[("ping", "/b")]);
    let list = catalog_cli(root, &["describe", "--scenarios"]);

    let output = catalog_cli(root, &["describe", "--id", "ping"]);
    world.put((list, output, project));
}

#[cucumber::then("both copies are listed and selection is rejected without results")]
fn duplicate_selection(world: &mut crate::World) {
    let (list, output, project) = world.take::<(Output, Output, tempfile::TempDir)>();
    let root = project.path();
    assert!(list.status.success(), "{list:?}");
    assert_eq!(list.stdout, b"ping\nping\n");
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("ambiguous scenario ID"));
    assert!(!root.join(".matato-testing/results").exists());
}
