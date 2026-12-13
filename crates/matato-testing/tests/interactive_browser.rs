use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const SCENARIO: &str = "widget-crud";
const MANIFEST: &str = ".matato-testing/suites/widgets/suite.json";
const FIXTURE: &str = "widget-fixture";

fn manifest() -> Value {
    serde_json::from_str(include_str!("fixtures/browser/crud.json")).unwrap()
}

fn existing_manifest() -> Value {
    let mut suite = manifest();
    suite.as_object_mut().unwrap().remove("fixture");
    suite
}

fn save(root: &Path, suite: &Value) {
    let path = root.join(MANIFEST);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, suite.to_string()).unwrap();
}

fn cli(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_matato-testing"));
    command
        .current_dir(root)
        .env_remove("MATATO_INTERACTIVE_FIXTURE_POLICY");
    command
}

fn result(output: Output, code: i32) -> String {
    let report = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(code), "{report}");
    report
}

#[test]
fn describes_interactive_suites_without_target_and_rejects_unsupported_steps() {
    let root = tempfile::tempdir().unwrap();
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

fn directory_steps() -> Value {
    json!([
        {"id":"home","action":"navigate","path":"/matato-pi/"},
        {"id":"home-url","action":"assert_url","path":"/matato-pi/"},
        {"id":"docs","action":"fresh_context","path":"/matato-pi/docs/?view=all"},
        {"id":"docs-url","action":"assert_url","path":"/matato-pi/docs/?view=all"}
    ])
}

#[test]
fn interactive_paths_allow_one_trailing_slash_only_on_valid_paths() {
    let dir = tempfile::tempdir().unwrap();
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

#[test]
fn existing_app_requires_an_explicit_selection_and_a_runtime_origin() {
    let dir = tempfile::tempdir().unwrap();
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
        "https://user:pass@matato-pi.example.invalid",
        "https://matato-pi.example.invalid/settings",
        "http://matato-pi.example.invalid",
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

#[cfg(all(feature = "browser", target_os = "linux"))]
mod native {
    use super::*;
    use std::{
        net::TcpListener,
        process::{Child, Stdio},
        thread,
        time::{Duration, Instant},
    };

    struct ExistingApp(Child);

    impl Drop for ExistingApp {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct Project {
        dir: tempfile::TempDir,
        origin: String,
    }

    impl Project {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let source =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/browser/crud.rs");
            result(
                Command::new("rustc")
                    .arg("--edition=2024")
                    .arg(source)
                    .arg("-o")
                    .arg(dir.path().join("crud"))
                    .output()
                    .unwrap(),
                0,
            );
            Self { dir, origin }
        }

        fn existing_app(&self, other: &TcpListener) -> ExistingApp {
            let mut app = ExistingApp(
                Command::new(self.dir.path().join("crud"))
                    .current_dir(self.dir.path())
                    .env_clear()
                    .env("MATATO_TARGET", &self.origin)
                    .env("MATATO_RUN_ID", "existing")
                    .env(
                        "OTHER_TEST_ORIGIN",
                        format!("http://{}", other.local_addr().unwrap()),
                    )
                    .arg("serve-existing")
                    .spawn()
                    .unwrap(),
            );
            let deadline = Instant::now() + Duration::from_secs(5);
            while !self.dir.path().join("audit").exists() {
                assert!(Instant::now() < deadline && app.0.try_wait().unwrap().is_none());
                thread::sleep(Duration::from_millis(20));
            }
            app
        }

        fn policy(&self, stop: &str) {
            let command =
                |action| json!({"program":"crud","cwd":".","args":[action],"timeout_ms":3500});
            fs::write(self.dir.path().join("policy.json"), json!({
                "version":1,"fixture":FIXTURE,"ready_path":"/ready",
                "get":["/","/app.js","/widget","/missing","/matato-pi/","/matato-pi/docs/?view=all"],"write":{"POST":["/widget"],"PATCH":["/widget"],"DELETE":["/widget"]},
                "runtime":{"kind":"managed","target":self.origin,"start":command("start"),"readiness":command("ready"),"stop":command(stop)}
            }).to_string()).unwrap();
        }

        fn command(&self, id: &str) -> Command {
            let mut command = cli(self.dir.path());
            command
                .env(
                    "MATATO_INTERACTIVE_FIXTURE_POLICY",
                    self.dir.path().join("policy.json"),
                )
                .args(["execute", "--id", id, "--fixture", FIXTURE, "--verbose"]);
            command
        }

        fn execute(&self, id: &str, code: i32) -> String {
            let report = result(self.command(id).output().unwrap(), code);
            assert!(
                !report.contains("Synthetic Alpha") && !report.contains("Synthetic Beta"),
                "values leaked: {report}"
            );
            let latest = self.latest();
            assert!(!latest.contains("Synthetic Alpha") && !latest.contains("Synthetic Beta"));
            report
        }

        fn latest(&self) -> String {
            fs::read_to_string(self.dir.path().join(".matato-testing/results/latest.json")).unwrap()
        }

        fn audit(&self, expected: &[&[&str]]) {
            let log = fs::read_to_string(self.dir.path().join("audit")).unwrap();
            let ids: std::collections::BTreeSet<_> = log
                .lines()
                .filter_map(|line| line.strip_prefix("START "))
                .collect();
            assert_eq!(ids.len(), expected.len(), "{log}");
            let events: Vec<_> = log
                .lines()
                .map(|line| line.split_once(' ').unwrap().0)
                .collect();
            assert_eq!(events, expected.concat(), "{log}");
            assert!(!fs::read_dir(self.dir.path()).unwrap().any(|e| {
                e.unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("owned-")
            }));
        }
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn replays_runtime_origin_without_managing_the_app() {
        let project = Project::new();
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        other.set_nonblocking(true).unwrap();
        let mut app = project.existing_app(&other);
        let root = project.dir.path();
        let origin = project.origin.replace("127.0.0.1", "localhost");
        let mut suite = existing_manifest();
        suite["scenarios"][0]["steps"].as_array_mut().unwrap().extend([
            json!({"id":"show-saved","action":"click","selector":{"role":"button","name":"Open saved view"}}),
            json!({"id":"saved-view","action":"assert_text","selector":{"test_id":"status"},"text":"Saved view loaded"}),
            json!({"id":"selected-url","action":"assert_url","path":"/saved/row-1?view=saved"}),
        ]);
        save(root, &suite);
        let execute = |code, extra: &[&str]| {
            result(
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
                    .unwrap(),
                code,
            )
        };
        let report = execute(0, &["--no-screenshots"]);
        assert!(!root.join(".matato-testing/results/runs").exists());
        assert!(
            report.contains("persisted-value (replay): pass"),
            "{report}"
        );
        assert!(report.contains("selected-url (replay): pass"), "{report}");
        let audit = fs::read_to_string(root.join("audit")).unwrap();
        assert!(
            audit.contains("SAVED_VIEW") && !audit.contains("SOCKET"),
            "{audit}"
        );
        assert!(!report.contains(&origin) && !report.contains("Synthetic Alpha"));
        assert!(!report.contains("fixture-proof") && !report.contains(".stop (cleanup)"));
        assert!(report.contains("browser-cleanup (cleanup): pass"));

        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps.truncate(9);
        steps[8]["text"] = json!("wrong");
        steps[8]["timeout_ms"] = json!(500);
        save(root, &suite);
        let report = execute(1, &[]);
        assert!(report.contains("assertion mismatch"));
        assert!(report.contains("Screenshot report: "), "{report}");
        let row: Value =
            serde_json::from_slice(&fs::read(root.join("owned-existing/row.json")).unwrap())
                .unwrap();
        assert_eq!(
            row["name"], "Synthetic Alpha",
            "runner must not reset app data"
        );

        suite["scenarios"][0]["steps"] = json!([
            {"id":"home","action":"navigate","path":"/"},
            {"id":"other","action":"click","selector":{"role":"link","name":"Other site"}},
            {"id":"still-home","action":"assert_url","path":"/"},
        ]);
        save(root, &suite);
        assert!(execute(2, &[]).contains("outside the bound origin"));
        assert_eq!(
            other.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(
            app.0.try_wait().unwrap().is_none(),
            "runner must not stop app"
        );
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn replays_crud_twice_with_clean_ownership() {
        let project = Project::new();
        project.policy("stop");
        let suite = manifest();
        save(project.dir.path(), &suite);
        let crud: &[&str] = &["START", "POST", "PATCH", "DELETE", "STOP"];
        let runs = project.dir.path().join(".matato-testing/results/runs");
        for _ in 0..2 {
            let report = project.execute(SCENARIO, 0);
            assert!(report.contains("fresh-storage (replay): pass"), "{report}");
            let latest: Value = serde_json::from_str(&project.latest()).unwrap();
            assert_eq!(latest["suites"][0]["cleanup"], "passed");
            let dir = runs.join(latest["run_id"].as_str().unwrap());
            let path = dir.join("report.md");
            assert!(report.contains(&format!("Screenshot report: {path:?}")));
            let markdown = fs::read_to_string(path).unwrap();
            for (index, step) in suite["scenarios"][0]["steps"]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                let filename = format!("screenshot-{:06}.png", index + 1);
                let png = fs::read(dir.join(&filename)).unwrap();
                assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
                let step = step["id"].as_str().unwrap();
                assert!(
                    markdown.lines().any(|line| {
                        line.contains(&format!("Step {step} (replay): pass"))
                            && line.contains(&format!("[{filename}]({filename})"))
                    }),
                    "missing screenshot for {step}"
                );
            }
        }
        assert_eq!(fs::read_dir(runs).unwrap().count(), 2);
        project.audit(&[crud, crud]);
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn distinguishes_assertion_mismatch_from_denied_write() {
        let project = Project::new();
        project.policy("stop");
        let mut suite = manifest();
        let create_only: &[&str] = &["START", "POST", "STOP"];
        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps.truncate(10);
        steps[8]["text"] = json!("Wrong assertion");
        steps[8]["timeout_ms"] = json!(500);
        save(project.dir.path(), &suite);
        let report = project.execute(SCENARIO, 1);
        assert!(
            report.contains("assertion mismatch") && report.contains(".stop (cleanup): pass"),
            "{report}"
        );
        let latest: Value = serde_json::from_str(&project.latest()).unwrap();
        let dir = project
            .dir
            .path()
            .join(".matato-testing/results/runs")
            .join(latest["run_id"].as_str().unwrap());
        let markdown = fs::read_to_string(dir.join("report.md")).unwrap();
        assert!(
            markdown
                .lines()
                .any(|line| line.contains("Step created (replay): fail")
                    && line.contains("(screenshot-000009.png)"))
        );
        assert!(dir.join("screenshot-000009.png").is_file());
        assert!(!dir.join("screenshot-000010.png").exists());
        project.audit(&[create_only]);

        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps[8]["text"] = json!("Created");
        steps.extend([
            json!({"id":"try-forbidden","action":"click","selector":{"role":"button","name":"Forbidden"}}),
            json!({"id":"wait-for-response","action":"assert_text","selector":{"test_id":"status"},"text":"Forbidden reached","timeout_ms":500}),
        ]);
        save(project.dir.path(), &suite);
        let report = project.execute(SCENARIO, 2);
        assert!(
            report.contains("operator fixture policy") && report.contains(".stop (cleanup): pass"),
            "{report}"
        );
        project.audit(&[create_only, create_only]);
        assert!(
            !project
                .dir
                .path()
                .join("policy.interactive-active")
                .exists()
        );
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn replays_scoped_spa_reads_with_notifications_offline() {
        let project = Project::new();
        project.policy("stop");
        let root = project.dir.path();
        let policy_path = root.join("policy.json");
        let mut policy: Value = serde_json::from_slice(&fs::read(&policy_path).unwrap()).unwrap();
        policy["get"].as_array_mut().unwrap().extend([
            json!("/entries/{id}?view=saved"),
            json!("/saved/{id}?view=saved"),
        ]);
        fs::write(&policy_path, policy.to_string()).unwrap();
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = json!([
            {"id":"home","action":"navigate","path":"/"},
            {"id":"show-saved","action":"click","selector":{"role":"button","name":"Open saved view"}},
            {"id":"saved-view","action":"assert_text","selector":{"test_id":"status"},"text":"Saved view loaded"},
            {"id":"selected-url","action":"assert_url","path":"/saved/row-1?view=saved"},
        ]);
        save(root, &suite);

        let report = project.execute(SCENARIO, 2);
        assert!(
            report.contains("outside operator fixture policy"),
            "{report}"
        );
        policy["offline_websocket"] = json!(["/notifications"]);
        fs::write(&policy_path, policy.to_string()).unwrap();
        project.execute(SCENARIO, 0);

        suite["scenarios"][0]["steps"].as_array_mut().unwrap().extend([
            json!({"id":"show-other","action":"click","selector":{"role":"button","name":"Open other view"}}),
            json!({"id":"other-view","action":"assert_text","selector":{"test_id":"status"},"text":"Other view"}),
        ]);
        save(root, &suite);
        let report = project.execute(SCENARIO, 2);
        assert!(
            report.contains("outside operator fixture policy"),
            "{report}"
        );

        policy["request_limit"] = json!(1);
        fs::write(&policy_path, policy.to_string()).unwrap();
        let report = project.execute(SCENARIO, 2);
        assert!(
            report.contains("browser request limit exceeded"),
            "{report}"
        );
        project.audit(&[
            &["START", "STOP"],
            &["START", "SAVED_VIEW", "STOP"],
            &["START", "SAVED_VIEW", "STOP"],
            &["START", "STOP"],
        ]);
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn value_assertions_wait_for_unique_input_and_fail_on_placeholders() {
        let project = Project::new();
        project.policy("stop");
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = json!([
            {"id":"home","action":"navigate","path":"/"},
            {"id":"load","action":"click","selector":{"role":"button","name":"Load value"}},
            {"id":"loaded-value","action":"assert_value","selector":{"test_id":"pending-value"},"value":"Synthetic Beta"},
        ]);
        save(project.dir.path(), &suite);
        let report = project.execute(SCENARIO, 0);
        assert!(report.contains("loaded-value (replay): pass"), "{report}");

        for (test_id, value) in [("status", ""), ("duplicate-value", "Synthetic Beta")] {
            suite["scenarios"][0]["steps"] = json!([
                {"id":"home","action":"navigate","path":"/"},
                {"id":"invalid-value","action":"assert_value","selector":{"test_id":test_id},"value":value,"timeout_ms":500},
            ]);
            save(project.dir.path(), &suite);
            let report = project.execute(SCENARIO, 1);
            assert!(
                report.lines().any(|line| {
                    line.contains("invalid-value (replay): fail")
                        && line.contains("assertion mismatch")
                }),
                "{report}"
            );
        }
        let no_writes: &[&str] = &["START", "STOP"];
        project.audit(&[no_writes; 3]);
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn replays_exact_directory_paths_through_the_gateway() {
        let project = Project::new();
        project.policy("stop");
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = directory_steps();
        save(project.dir.path(), &suite);
        project.execute(SCENARIO, 0);
        project.audit(&[&["START", "STOP"]]);
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn missing_fixture_page_blocks_instead_of_passing_url_assertion() {
        let project = Project::new();
        project.policy("stop");
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = json!([
            {"id":"home","action":"navigate","path":"/missing"},
            {"id":"url","action":"assert_url","path":"/missing"},
        ]);
        save(project.dir.path(), &suite);
        let report = project.execute(SCENARIO, 2);
        assert!(report.contains("home (replay): blocked"), "{report}");
        assert!(report.contains("url (replay): not_run"), "{report}");
        project.audit(&[&["START", "STOP"]]);
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn termination_cleans_up_after_an_in_flight_scenario() {
        let project = Project::new();
        project.policy("stop");
        let mut suite = manifest();
        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps[8]["text"] = json!("Not ready yet");
        steps[8]["timeout_ms"] = json!(20_000);
        save(project.dir.path(), &suite);
        let audit = project.dir.path().join("audit");
        let child = terminate_after(&project, || {
            fs::read_to_string(&audit).is_ok_and(|log| log.contains("POST "))
        });
        let report = result(child.wait_with_output().unwrap(), 2);
        assert!(
            report.contains("run cancelled") && report.contains(".stop (cleanup): pass"),
            "{report}"
        );
        project.audit(&[&["START", "POST", "STOP"]]);
        assert!(
            !project
                .dir
                .path()
                .join("policy.interactive-active")
                .exists()
        );
    }

    #[test]
    #[ignore = "requires provisioned Linux browser files"]
    fn termination_during_fixture_proof_overrides_the_response() {
        let project = Project::new();
        project.policy("stop");
        let root = project.dir.path();
        save(root, &manifest());
        let hold = root.join("hold-proof");
        fs::write(&hold, "").unwrap();
        let child = terminate_after(&project, || root.join("proof-started").exists());
        fs::remove_file(hold).unwrap();
        let report = result(child.wait_with_output().unwrap(), 2);
        for entry in [
            "fixture-proof (setup): blocked",
            "Scenario widget-crud: blocked",
        ] {
            assert!(
                report
                    .lines()
                    .any(|line| { line.contains(entry) && line.contains("run cancelled") }),
                "{report}"
            );
        }
        assert!(report.contains("home (replay): not_run"), "{report}");
        assert!(!report.contains("browser-setup (setup)"), "{report}");
        assert!(report.contains(".stop (cleanup): pass"), "{report}");
        project.audit(&[&["START", "STOP"]]);
        assert!(!root.join("policy.interactive-active").exists());
    }

    fn terminate_after(project: &Project, observed: impl Fn() -> bool) -> Child {
        let mut child = project
            .command(SCENARIO)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !observed() {
            if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
                let output = child.wait_with_output().unwrap();
                panic!(
                    "fixture event not observed: {}",
                    String::from_utf8_lossy(&output.stdout)
                );
            }
            thread::sleep(Duration::from_millis(25));
        }
        // SAFETY: Signal only the child owned by this test, after observing its fixture event.
        assert_eq!(
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
            0
        );
        child
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium and Linux user namespaces"]
    fn unsafe_teardown_prevents_later_scenarios_and_replay() {
        let project = Project::new();
        project.policy("unsafe-stop");
        let mut suite = manifest();
        let mut other = suite["scenarios"][0].clone();
        other["id"] = json!("another-widget");
        suite["scenarios"][0]["steps"].as_array_mut().unwrap().push(
            json!({"id":"wrong-after-delete","action":"assert_text","selector":{"test_id":"status"},"text":"Wrong assertion","timeout_ms":500}),
        );
        suite["scenarios"].as_array_mut().unwrap().push(other);
        save(project.dir.path(), &suite);
        let report = project.execute("widgets", 2);
        assert!(
            report.lines().any(|line| {
                line.starts_with("Scenario widget-crud: blocked") && line.contains("cleanup failed")
            }) && report.contains("wrong-after-delete (replay): fail")
                && report.contains("another-widget: not_run"),
            "{report}"
        );
        assert!(
            project
                .dir
                .path()
                .join("policy.interactive-active")
                .is_file()
        );
        let report = project.execute(SCENARIO, 2);
        assert!(report.contains("fixture unavailable"), "{report}");
        project.audit(&[&["START", "POST", "PATCH", "DELETE", "STOP"]]);
    }
}
