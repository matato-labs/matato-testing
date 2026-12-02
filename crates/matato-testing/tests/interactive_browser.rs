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
    let report = result(cli(root).args(["describe", SCENARIO]).output().unwrap(), 0);
    assert!(report.contains("fresh_context"));
    assert!(report.contains("Create, update, and delete"));
    assert!(!report.contains("Synthetic Alpha"));
    assert!(!root.join(".matato-testing/results").exists());

    let execute =
        |args: &[&str]| result(cli(root).args(["execute"]).args(args).output().unwrap(), 2);
    assert!(execute(&[SCENARIO]).contains("required binding missing"));
    assert!(
        execute(&[SCENARIO, "--fixture", FIXTURE, "--suite-mode", "parallel"])
            .contains("requires sequential mode")
    );

    let step = &mut suite["scenarios"][0]["steps"][0];
    step["script"] = json!("not allowed on a typed action");
    save(root, &suite);
    assert!(
        execute(&[SCENARIO, "--fixture", FIXTURE])
            .contains("invalid or unsupported suite manifest")
    );
}

#[cfg(all(feature = "browser", target_os = "linux"))]
mod native {
    use super::*;
    use std::{
        net::TcpListener,
        os::unix::fs::PermissionsExt,
        process::Stdio,
        thread,
        time::{Duration, Instant},
    };

    struct Project {
        dir: tempfile::TempDir,
        origin: String,
    }

    impl Project {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            drop(listener);
            let entry = dir.path().join("crud.py");
            fs::write(&entry, include_bytes!("fixtures/browser/crud.py")).unwrap();
            fs::set_permissions(entry, fs::Permissions::from_mode(0o700)).unwrap();
            Self { dir, origin }
        }

        fn policy(&self, stop: &str) {
            let command =
                |action| json!({"program":"crud.py","cwd":".","args":[action],"timeout_ms":3500});
            fs::write(self.dir.path().join("policy.json"), json!({
                "version":1,"fixture":FIXTURE,"ready_path":"/ready",
                "get":["/","/app.js","/widget"],"write":{"POST":["/widget"],"PATCH":["/widget"],"DELETE":["/widget"]},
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
                .args(["execute", id, "--fixture", FIXTURE, "--verbose"]);
            command
        }

        fn execute(&self, id: &str, code: i32) -> String {
            let report = result(self.command(id).output().unwrap(), code);
            assert!(
                !report.contains("Synthetic Alpha") && !report.contains("Synthetic Beta"),
                "values leaked: {report}"
            );
            let latest =
                fs::read_to_string(self.dir.path().join(".matato-testing/results/latest.json"))
                    .unwrap();
            assert!(!latest.contains("Synthetic Alpha") && !latest.contains("Synthetic Beta"));
            report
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
    #[ignore = "requires provisioned sandboxed Playwright/Chromium, Linux user namespaces, and Python 3"]
    fn replays_crud_with_clean_ownership_and_blocks_writes_outside_policy() {
        let project = Project::new();
        project.policy("stop");
        let mut suite = manifest();
        save(project.dir.path(), &suite);
        let crud: &[&str] = &["START", "POST", "PATCH", "DELETE", "STOP"];
        let create_only: &[&str] = &["START", "POST", "STOP"];
        for _ in 0..2 {
            let report = project.execute(SCENARIO, 0);
            assert!(report.contains("fresh-storage (replay): pass"), "{report}");
        }
        project.audit(&[crud, crud]);

        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps.truncate(9);
        steps[8]["text"] = json!("Wrong assertion");
        steps[8]["timeout_ms"] = json!(500);
        save(project.dir.path(), &suite);
        let report = project.execute(SCENARIO, 1);
        assert!(
            report.contains("assertion mismatch") && report.contains(".stop (cleanup): pass"),
            "{report}"
        );
        project.audit(&[crud, crud, create_only]);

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
        project.audit(&[crud, crud, create_only, create_only]);
        assert!(
            !project
                .dir
                .path()
                .join("policy.interactive-active")
                .exists()
        );
    }

    #[test]
    #[ignore = "requires provisioned sandboxed Playwright/Chromium, Linux user namespaces, and Python 3"]
    fn termination_cleans_up_after_an_in_flight_scenario() {
        let project = Project::new();
        project.policy("stop");
        let mut suite = manifest();
        let steps = suite["scenarios"][0]["steps"].as_array_mut().unwrap();
        steps[8]["text"] = json!("Not ready yet");
        steps[8]["timeout_ms"] = json!(20_000);
        save(project.dir.path(), &suite);
        let mut child = project
            .command(SCENARIO)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let audit = project.dir.path().join("audit");
        loop {
            if fs::read_to_string(&audit).is_ok_and(|log| log.contains("POST ")) {
                break;
            }
            if child.try_wait().unwrap().is_some() || Instant::now() >= deadline {
                result(child.wait_with_output().unwrap(), 2);
                panic!("fixture never recorded the create");
            }
            thread::sleep(Duration::from_millis(25));
        }
        // SAFETY: Signal only the child owned by this test, after observing its write.
        assert_eq!(
            unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
            0
        );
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
    #[ignore = "requires provisioned sandboxed Playwright/Chromium, Linux user namespaces, and Python 3"]
    fn unsafe_teardown_prevents_later_scenarios_and_replay() {
        let project = Project::new();
        project.policy("unsafe-stop");
        let mut suite = manifest();
        let mut other = suite["scenarios"][0].clone();
        other["id"] = json!("another-widget");
        suite["scenarios"].as_array_mut().unwrap().push(other);
        save(project.dir.path(), &suite);
        let report = project.execute("widgets", 2);
        assert!(
            report.contains("cleanup failed") && report.contains("another-widget: not_run"),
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
