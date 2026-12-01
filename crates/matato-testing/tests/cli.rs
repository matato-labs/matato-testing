#![cfg(target_os = "linux")]

use std::{
    fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Output, Stdio},
};

const SUITE: &str = ".matato-testing/suites/order-flow/suite.json";

struct Fixture(Child);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn success(command: &mut Command) -> Output {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    output
}

#[test]
fn cli_replays_the_http_pilot_and_cleans_up_after_an_assertion_failure() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/pilot");
    let target = tempfile::tempdir().unwrap();
    success(
        Command::new(env!("CARGO"))
            .current_dir(&source)
            .args(["build", "--locked", "--offline", "--target-dir"])
            .arg(target.path()),
    );

    let project = tempfile::tempdir().unwrap();
    let manifest = project.path().join(SUITE);
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    fs::copy(source.join(SUITE), manifest).unwrap();
    let git = |args: &[&str]| {
        success(
            Command::new("git")
                .current_dir(project.path())
                .args([
                    "-c",
                    "user.name=CLI Test",
                    "-c",
                    "user.email=cli@example.invalid",
                ])
                .args(args),
        )
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "Disposable pilot"]);
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_matato-testing"))
            .current_dir(project.path())
            .args(args)
            .output()
            .unwrap()
    };
    let removed_plan = cli(&["plan", "Check the order flow"]);
    assert_eq!(removed_plan.status.code(), Some(3), "{removed_plan:?}");
    assert!(!project.path().join(".matato-testing/drafts").exists());

    let root = project.path().to_str().unwrap();
    let root_override = cli(&["describe", "order.payment-declined", "--root", root]);
    assert_eq!(root_override.status.code(), Some(3), "{root_override:?}");

    let description = cli(&["describe", "order.payment-declined"]);
    assert!(description.status.success(), "{description:?}");
    let description = String::from_utf8(description.stdout).unwrap();
    assert!(description.contains("Reject a declined payment and keep the cart open."));
    assert!(!description.contains("Scenario: order.accepted"));
    assert!(!project.path().join(".matato-testing/results").exists());

    let execute = |url: &str| cli(&["execute", "order-flow", "--url", url]);
    let results = project.path().join(".matato-testing/results");
    for (fault, code, verdict) in [("0", 0, "pass"), ("1", 1, "fail")] {
        let mut fixture = Fixture(
            Command::new(target.path().join("debug/matato-http-pilot"))
                .arg("0")
                .env("PILOT_ASSERTION_FAILURE", fault)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut address = String::new();
        BufReader::new(fixture.0.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let url = format!("http://{}", address.trim());
        let output = execute(&url);
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        let summary = String::from_utf8(output.stdout).unwrap();
        assert!(summary.contains("Status: .matato-testing/results/status.json"));
        assert!(!summary.contains("Regression:"), "{summary}");
        let status: serde_json::Value =
            serde_json::from_slice(&fs::read(results.join("status.json")).unwrap()).unwrap();
        let suite = &status["suites"]["order-flow"];
        assert_eq!(
            suite["scenarios"]["order.accepted"]["latest"]["status"],
            verdict
        );
        assert_eq!(
            suite["scenarios"]["order.payment-declined"]["latest"]["status"],
            "pass"
        );
        assert_eq!(suite["latest"]["cleanup"], "passed");
        assert!(!results.join("runs").exists());
        assert!(fixture.0.try_wait().unwrap().is_none());

        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .proxy(None)
            .build()
            .into();
        for cart in [1, 2] {
            let response = agent.get(format!("{url}/carts/{cart}")).call().unwrap();
            assert_eq!(response.status(), 404, "scenario left cart {cart} behind");
        }
    }
}
