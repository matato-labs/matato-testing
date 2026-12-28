use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const MANIFEST: &str = ".matato-testing/suites/widgets/suite.json";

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

#[path = "interactive_browser/manifest_tests.rs"]
mod manifest_tests;

fn directory_steps() -> Value {
    json!([
        {"id":"home","action":"navigate","path":"/matato/"},
        {"id":"home-url","action":"assert_url","path":"/matato/"},
        {"id":"docs","action":"fresh_context","path":"/matato/docs/?view=all"},
        {"id":"docs-url","action":"assert_url","path":"/matato/docs/?view=all"}
    ])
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

    const SCENARIO: &str = "widget-crud";

    const FIXTURE: &str = "widget-fixture";

    struct ExistingApp(Child);

    impl Drop for ExistingApp {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[cucumber::given("a disposable browser project with a managed fixture")]
    fn browser_project(world: &mut crate::World) {
        world.put(Project::new());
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
                "get":["/","/app.js","/widget","/missing","/matato/","/matato/docs/?view=all"],"write":{"POST":["/widget"],"PATCH":["/widget"],"DELETE":["/widget"]},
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

        fn execute(&self, id: &str) -> Replay {
            Replay {
                output: self.command(id).output().unwrap(),
                latest: self.latest(),
            }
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

    struct Replay {
        output: Output,
        latest: String,
    }

    impl Replay {
        fn check(self, code: i32) -> String {
            let report = result(self.output, code);
            assert!(
                !report.contains("Synthetic Alpha") && !report.contains("Synthetic Beta"),
                "values leaked: {report}"
            );
            let latest = &self.latest;
            assert!(!latest.contains("Synthetic Alpha") && !latest.contains("Synthetic Beta"));
            report
        }
    }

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
            serde_json::from_slice(&fs::read(root.join("owned-existing/row.json")).unwrap())
                .unwrap();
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

    #[cucumber::when("I replay widget CRUD twice")]
    fn run_crud(world: &mut crate::World) {
        let project = world.take::<Project>();
        project.policy("stop");
        let suite = manifest();
        save(project.dir.path(), &suite);
        world.put([project.execute(SCENARIO), project.execute(SCENARIO)]);
        world.put(project);
    }

    #[cucumber::then("each run owns its screenshots and cleans up its data")]
    fn check_crud(world: &mut crate::World) {
        let project = world.take::<Project>();
        let suite = manifest();
        let crud: &[&str] = &["START", "POST", "PATCH", "DELETE", "STOP"];
        let runs = project.dir.path().join(".matato-testing/results/runs");
        for replay in world.take::<[Replay; 2]>() {
            let latest: Value = serde_json::from_str(&replay.latest).unwrap();
            let report = replay.check(0);
            assert!(report.contains("fresh-storage (replay): pass"), "{report}");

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

    #[cucumber::when("I replay a mismatched creation assertion")]
    fn run_mismatch(world: &mut crate::World) {
        let project = world.take::<Project>();
        project.policy("stop");
        let mut suite = manifest();
        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps.truncate(10);
        steps[8]["text"] = json!("Wrong assertion");
        steps[8]["timeout_ms"] = json!(500);
        save(project.dir.path(), &suite);
        world.put(project.execute(SCENARIO));
        world.put(project);
        world.put(suite);
    }

    #[cucumber::then("the assertion fails with a screenshot and the fixture stops")]
    fn check_mismatch(world: &mut crate::World) {
        let project = world.take::<Project>();
        let create_only: &[&str] = &["START", "POST", "STOP"];
        let report = world.take::<Replay>().check(1);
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
        world.put(project);
    }

    #[cucumber::when("I retry with a forbidden write")]
    fn forbidden(world: &mut crate::World) {
        let project = world.take::<Project>();
        let mut suite = world.take::<Value>();

        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps[8]["text"] = json!("Created");
        steps.extend([
            json!({"id":"try-forbidden","action":"click","selector":{"role":"button","name":"Forbidden"}}),
            json!({"id":"wait-for-response","action":"assert_text","selector":{"test_id":"status"},"text":"Forbidden reached","timeout_ms":500}),
        ]);
        save(project.dir.path(), &suite);
        world.put(project.execute(SCENARIO));
        world.put(project);
    }

    #[cucumber::then("the policy blocks the write and releases the fixture")]
    fn blocked_write(world: &mut crate::World) {
        let project = world.take::<Project>();
        let create_only: &[&str] = &["START", "POST", "STOP"];
        let report = world.take::<Replay>().check(2);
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

    #[cucumber::when(
        "I replay SPA reads with online, offline, out-of-scope and rate-limited requests"
    )]
    fn run_spa(world: &mut crate::World) {
        let project = world.take::<Project>();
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

        let online = project.execute(SCENARIO);
        policy["offline_websocket"] = json!(["/notifications"]);
        fs::write(&policy_path, policy.to_string()).unwrap();
        let offline = project.execute(SCENARIO);

        suite["scenarios"][0]["steps"].as_array_mut().unwrap().extend([
            json!({"id":"show-other","action":"click","selector":{"role":"button","name":"Open other view"}}),
            json!({"id":"other-view","action":"assert_text","selector":{"test_id":"status"},"text":"Other view"}),
        ]);
        save(root, &suite);
        let outside = project.execute(SCENARIO);

        policy["request_limit"] = json!(1);
        fs::write(&policy_path, policy.to_string()).unwrap();
        let limited = project.execute(SCENARIO);
        world.put([online, offline, outside, limited]);
        world.put(project);
    }

    #[cucumber::then("only the scoped offline replay passes and the audit records allowed reads")]
    fn check_spa(world: &mut crate::World) {
        let project = world.take::<Project>();
        let [online, offline, outside, limited] = world.take::<[Replay; 4]>();
        offline.check(0);
        let report = online.check(2);
        assert!(
            report.contains("outside operator fixture policy"),
            "{report}"
        );
        let report = outside.check(2);
        assert!(
            report.contains("outside operator fixture policy"),
            "{report}"
        );
        let report = limited.check(2);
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

    #[cucumber::when("I assert the pending value after loading it")]
    fn load_value(world: &mut crate::World) {
        let project = world.take::<Project>();
        project.policy("stop");
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = json!([
            {"id":"home","action":"navigate","path":"/"},
            {"id":"load","action":"click","selector":{"role":"button","name":"Load value"}},
            {"id":"loaded-value","action":"assert_value","selector":{"test_id":"pending-value"},"value":"Synthetic Beta"},
        ]);
        save(project.dir.path(), &suite);
        world.put(project.execute(SCENARIO));
        world.put(project);
    }

    #[cucumber::then("the pending value eventually matches without writes")]
    fn loaded_value(world: &mut crate::World) {
        let report = world.take::<Replay>().check(0);
        assert!(report.contains("loaded-value (replay): pass"), "{report}");
        world.take::<Project>().audit(&[&["START", "STOP"]]);
    }

    #[cucumber::when(expr = "I check the placeholder {word} for {string}")]
    fn placeholder(world: &mut crate::World, test_id: String, value: String) {
        let project = world.take::<Project>();
        project.policy("stop");
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = json!([
            {"id":"home","action":"navigate","path":"/"},
            {"id":"invalid-value","action":"assert_value","selector":{"test_id":test_id},"value":value,"timeout_ms":500},
        ]);
        save(project.dir.path(), &suite);
        world.put(project.execute(SCENARIO));
        world.put(project);
    }

    #[cucumber::then("the placeholder fails the value assertion without writes")]
    fn invalid_value(world: &mut crate::World) {
        let report = world.take::<Replay>().check(1);
        assert!(
            report.lines().any(|line| {
                line.contains("invalid-value (replay): fail") && line.contains("assertion mismatch")
            }),
            "{report}"
        );
        world.take::<Project>().audit(&[&["START", "STOP"]]);
    }

    #[cucumber::when("I replay directory paths through the gateway")]
    fn run_directories(world: &mut crate::World) {
        let project = world.take::<Project>();
        project.policy("stop");
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = directory_steps();
        save(project.dir.path(), &suite);
        world.put(project.execute(SCENARIO));
        world.put(project);
    }

    #[cucumber::then("the directory replay passes without writes")]
    fn check_directories(world: &mut crate::World) {
        let project = world.take::<Project>();
        world.take::<Replay>().check(0);

        project.audit(&[&["START", "STOP"]]);
    }

    #[cucumber::when("I navigate to a missing fixture page")]
    fn run_missing(world: &mut crate::World) {
        let project = world.take::<Project>();
        project.policy("stop");
        let mut suite = manifest();
        suite["scenarios"][0]["steps"] = json!([
            {"id":"home","action":"navigate","path":"/missing"},
            {"id":"url","action":"assert_url","path":"/missing"},
        ]);
        save(project.dir.path(), &suite);
        world.put(project.execute(SCENARIO));
        world.put(project);
    }

    #[cucumber::then("navigation blocks before the URL assertion")]
    fn check_missing(world: &mut crate::World) {
        let project = world.take::<Project>();
        let report = world.take::<Replay>().check(2);

        assert!(report.contains("home (replay): blocked"), "{report}");
        assert!(report.contains("url (replay): not_run"), "{report}");
        project.audit(&[&["START", "STOP"]]);
    }

    #[cucumber::when("I terminate the replay after creation")]
    fn run_cancelled(world: &mut crate::World) {
        let project = world.take::<Project>();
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
        world.put(child.wait_with_output().unwrap());
        world.put(project);
    }

    #[cucumber::then("the cancelled run stops the fixture and releases ownership")]
    fn check_cancelled(world: &mut crate::World) {
        let project = world.take::<Project>();
        let report = result(world.take::<Output>(), 2);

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

    #[cucumber::when("I terminate the replay during fixture proof")]
    fn run_proof(world: &mut crate::World) {
        let project = world.take::<Project>();
        project.policy("stop");
        let root = project.dir.path();
        save(root, &manifest());
        let hold = root.join("hold-proof");
        fs::write(&hold, "").unwrap();
        let child = terminate_after(&project, || root.join("proof-started").exists());
        fs::remove_file(hold).unwrap();
        world.put(child.wait_with_output().unwrap());
        world.put(project);
    }

    #[cucumber::then("cancellation blocks proof before browser setup")]
    fn check_proof(world: &mut crate::World) {
        let project = world.take::<Project>();
        let root = project.dir.path();
        let report = result(world.take::<Output>(), 2);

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

    #[cucumber::when("I replay a suite with unsafe teardown")]
    fn run_unsafe_cleanup(world: &mut crate::World) {
        let project = world.take::<Project>();
        project.policy("unsafe-stop");
        let mut suite = manifest();
        let mut other = suite["scenarios"][0].clone();
        other["id"] = json!("another-widget");
        suite["scenarios"][0]["steps"].as_array_mut().unwrap().push(
            json!({"id":"wrong-after-delete","action":"assert_text","selector":{"test_id":"status"},"text":"Wrong assertion","timeout_ms":500}),
        );
        suite["scenarios"].as_array_mut().unwrap().push(other);
        save(project.dir.path(), &suite);
        world.put(project.execute("widgets"));
        world.put(project);
    }

    #[cucumber::then("cleanup failure leaves ownership active and skips the next scenario")]
    fn check_unsafe_cleanup(world: &mut crate::World) {
        let project = world.take::<Project>();
        let report = world.take::<Replay>().check(2);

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
        world.put(project);
    }

    #[cucumber::when("I retry the unsafe fixture")]
    fn retry(world: &mut crate::World) {
        let project = world.take::<Project>();
        world.put(project.execute(SCENARIO));
        world.put(project);
    }

    #[cucumber::then("the unavailable fixture prevents another run")]
    fn unavailable(world: &mut crate::World) {
        let project = world.take::<Project>();
        let report = world.take::<Replay>().check(2);
        assert!(report.contains("fixture unavailable"), "{report}");
        project.audit(&[&["START", "POST", "PATCH", "DELETE", "STOP"]]);
    }
}
