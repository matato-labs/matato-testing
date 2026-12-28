use super::*;

struct ExistingReplay {
    app: ExistingApp,
    other: TcpListener,
    origin: String,
    saved: Output,
    mismatch: Output,
    cross_origin: Output,
    audit: String,
    row: Value,
    has_runs: bool,
}

#[cucumber::when("I replay saved, mismatched and cross-origin steps against an existing app")]
fn run_existing(world: &mut crate::World) {
    let project = world.take::<Project>();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    other.set_nonblocking(true).unwrap();
    let app = project.existing_app(&other);
    let root = project.dir.path();
    let origin = project.origin.replace("127.0.0.1", "localhost");
    let mut suite = existing_manifest();
    suite["scenarios"][0]["steps"].as_array_mut().unwrap().extend([
        json!({"id":"show-saved","action":"click","selector":{"role":"button","name":"Open saved view"}}),
        json!({"id":"saved-view","action":"assert_text","selector":{"test_id":"status"},"text":"Saved view loaded"}),
        json!({"id":"selected-url","action":"assert_url","path":"/saved/row-1?view=saved"}),
    ]);
    save(root, &suite);
    let execute = |extra: &[&str]| {
        cli(root)
            .args([
                "execute",
                "--id",
                "widgets",
                "--origin",
                &origin,
                "--verbose",
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    let saved = execute(&["--no-screenshots"]);
    let has_runs = root.join(".matato-testing/results/runs").exists();
    let audit = fs::read_to_string(root.join("audit")).unwrap();
    let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
    steps.truncate(9);
    steps[8]["text"] = json!("wrong");
    steps[8]["timeout_ms"] = json!(500);
    save(root, &suite);
    let mismatch = execute(&[]);
    let row: Value =
        serde_json::from_slice(&fs::read(root.join("owned-existing/row.json")).unwrap()).unwrap();
    suite["scenarios"][0]["steps"] = json!([
        {"id":"home","action":"navigate","path":"/"},
        {"id":"other","action":"click","selector":{"role":"link","name":"Other site"}},
        {"id":"still-home","action":"assert_url","path":"/"},
    ]);
    save(root, &suite);
    let cross_origin = execute(&[]);
    world.put(project);
    world.put(ExistingReplay {
        app,
        other,
        origin,
        saved,
        mismatch,
        cross_origin,
        audit,
        row,
        has_runs,
    });
}

#[cucumber::then("the runner preserves the app and refuses cross-origin traffic")]
fn check_existing(world: &mut crate::World) {
    let mut replay = world.take::<ExistingReplay>();
    let report = result(replay.saved, 0);
    let audit = replay.audit;
    assert!(!replay.has_runs);
    assert!(
        report.contains("persisted-value (replay): pass"),
        "{report}"
    );
    assert!(report.contains("selected-url (replay): pass"), "{report}");

    assert!(
        audit.contains("SAVED_VIEW") && !audit.contains("SOCKET"),
        "{audit}"
    );
    assert!(!report.contains(&replay.origin) && !report.contains("Synthetic Alpha"));
    assert!(!report.contains("fixture-proof") && !report.contains(".stop (cleanup)"));
    assert!(report.contains("browser-cleanup (cleanup): pass"));

    let report = result(replay.mismatch, 1);
    assert!(report.contains("assertion mismatch"));
    assert!(report.contains("Screenshot report: "), "{report}");
    assert_eq!(
        replay.row["name"], "Synthetic Alpha",
        "runner must not reset app data"
    );

    assert!(result(replay.cross_origin, 2).contains("outside the bound origin"));
    assert_eq!(
        replay.other.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(
        replay.app.0.try_wait().unwrap().is_none(),
        "runner must not stop app"
    );
}
