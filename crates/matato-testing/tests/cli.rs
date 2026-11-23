#![cfg(target_os = "linux")]

use matato_testing::contract::{Cleanup, Revision, RunReport, Status};
use std::{
    fs::{self, File},
    net::{SocketAddr, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const LATEST: &str = ".matato-testing/results/order-flow/latest.json";
const BASELINE: &str = ".matato-testing/results/order-flow/baseline/main.json";
const SUITE: &str = ".matato-testing/suites/order-flow/suite.json";

struct Pilot {
    tmp: TempDir,
}

impl Pilot {
    fn new(binary: &Path) -> Self {
        let pilot = Self {
            tmp: tempfile::tempdir().unwrap(),
        };
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/pilot");
        for name in [
            ".gitignore",
            ".matato-testing",
            "Cargo.lock",
            "Cargo.toml",
            "bin",
            "src",
        ] {
            copy(&source.join(name), &pilot.root().join(name));
        }
        let bin = pilot.root().join("target/debug");
        fs::create_dir_all(&bin).unwrap();
        fs::copy(binary, bin.join("matato-http-pilot")).unwrap();
        fs::create_dir(pilot.state()).unwrap();
        pilot.git(&["init", "-b", "main"]);
        pilot.git(&["add", "."]);
        pilot.git(&["commit", "-m", "Disposable pilot"]);
        pilot
    }

    fn root(&self) -> PathBuf {
        self.tmp.path().join("repo")
    }

    fn state(&self) -> PathBuf {
        self.tmp.path().join("state")
    }

    fn git(&self, args: &[&str]) -> String {
        let mut git = Command::new("git");
        git.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(self.root())
            .args([
                "-c",
                "user.name=CLI Test",
                "-c",
                "user.email=cli@example.invalid",
                "-c",
                "init.templateDir=",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args);
        String::from_utf8(success(&mut git).stdout)
            .unwrap()
            .trim()
            .into()
    }

    fn cli(&self, profile: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_matato-testing"));
        command
            .args(["run", ".", "order-flow", profile])
            .current_dir(self.root())
            .env("PILOT_STATE_DIR", self.state())
            .env_remove("PILOT_ASSERTION_FAILURE")
            .env_remove("PILOT_EXTERNAL_ADDR");
        command
    }

    fn publish(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_matato-testing"));
        command
            .args(["publish-baseline", ".", "order-flow"])
            .current_dir(self.root());
        command
    }

    fn report(&self, output: Output, status: Status, cleanup: Cleanup) -> RunReport {
        assert_eq!(
            output.status.code(),
            Some(i32::from(status.exit_code())),
            "{output:?}"
        );
        assert_eq!(fs::read(self.root().join(LATEST)).unwrap(), output.stdout);
        let report: RunReport = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report.status, status);
        assert_eq!(report.cleanup, cleanup);
        assert_eq!(report.suite_id, "order-flow");
        assert!(String::from_utf8_lossy(&output.stderr).contains("order-flow @ "));
        assert_eq!(
            report
                .scenarios
                .iter()
                .map(|result| result.scenario_id.as_str())
                .collect::<Vec<_>>(),
            ["order.accepted", "order.payment-declined"]
        );
        report
    }

    fn assert_stopped(&self) {
        assert!(fs::read_dir(self.state()).unwrap().next().is_none());
    }

    fn script(&self, name: &str, body: &str) {
        let path = self.root().join(name);
        fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn replace_replay(&self, scenario: usize, name: &str, body: &str) {
        self.script(name, body);
        let path = self.root().join(SUITE);
        let mut suite: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        suite["scenarios"][scenario]["replay"]["program"] = name.into();
        fs::write(path, serde_json::to_vec(&suite).unwrap()).unwrap();
    }
}

impl Drop for Pilot {
    fn drop(&mut self) {
        // On a test failure, request shutdown only in this fixture's run directories.
        let Ok(entries) = fs::read_dir(self.state()) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || fs::write(path.join("stop"), []).is_err() {
                continue;
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while !path.join("done").exists() && path.exists() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn copy(source: &Path, destination: &Path) {
    if source.is_dir() {
        fs::create_dir_all(destination).unwrap();
        for entry in fs::read_dir(source).unwrap().map(Result::unwrap) {
            copy(&entry.path(), &destination.join(entry.file_name()));
        }
    } else {
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(source, destination).unwrap();
    }
}

#[test]
fn cli_replays_the_http_pilot_and_reports_lifecycle_outcomes() {
    let target = tempfile::tempdir().unwrap();
    success(
        Command::new(env!("CARGO"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/pilot"))
            .args(["build", "--locked", "--offline", "--target-dir"])
            .arg(target.path()),
    );
    let binary = target.path().join("debug/matato-http-pilot");
    clean_checkout_passes_and_dirty_failed_run_preserves_baseline(Pilot::new(&binary));
    unavailable_target_blocks_the_suite(Pilot::new(&binary));
    connect_only_target_survives_the_run(Pilot::new(&binary));
    sigint_during_replay_stops_the_owned_target(Pilot::new(&binary));
    fixture_blockers_and_malformed_results_do_not_hide_later_outcomes(Pilot::new(&binary));
    failed_partial_start_still_stops_and_reports_both_errors(Pilot::new(&binary));
}

fn success(command: &mut Command) -> Output {
    let output = command.output().unwrap();
    assert!(output.status.success(), "{command:?}: {output:?}");
    output
}

struct OwnedChild(Child);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn await_evidence<T>(mut poll: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = poll() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for pilot evidence"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn clean_checkout_passes_and_dirty_failed_run_preserves_baseline(pilot: Pilot) {
    let expected = Revision {
        commit: pilot.git(&["rev-parse", "HEAD"]),
        branch: Some("main".into()),
        clean: true,
    };
    let report = pilot.report(
        pilot.cli("managed").output().unwrap(),
        Status::Pass,
        Cleanup::Passed,
    );
    assert_eq!(report.profile_id, "managed");
    assert_eq!(report.start_revision, expected);
    assert_eq!(report.end_revision, expected);
    assert!(report.scenarios.iter().all(|s| s.status == Status::Pass));
    assert!(!pilot.root().join(BASELINE).exists());
    pilot.assert_stopped();

    let baseline = pilot.root().join(BASELINE);
    let baseline_bytes = fs::read(pilot.root().join(LATEST)).unwrap();
    success(&mut pilot.publish());
    assert_eq!(fs::read(&baseline).unwrap(), baseline_bytes);
    fs::write(pilot.root().join("dirty"), "untracked").unwrap();
    let report = pilot.report(
        pilot
            .cli("managed")
            .env("PILOT_ASSERTION_FAILURE", "1")
            .output()
            .unwrap(),
        Status::Fail,
        Cleanup::Passed,
    );
    let dirty = Revision {
        clean: false,
        ..expected
    };
    assert_eq!(report.start_revision, dirty);
    assert_eq!(report.end_revision, dirty);
    let failure = &report.scenarios[0];
    assert_eq!(failure.status, Status::Fail);
    assert_eq!(failure.failing_step.as_deref(), Some("checkout"));
    assert_eq!(failure.expected.as_deref(), Some("201 order-accepted"));
    assert_eq!(
        failure.actual.as_deref(),
        Some("201 injected-acceptance-fault")
    );
    assert_eq!(report.scenarios[1].status, Status::Pass);
    assert_eq!(fs::read(&baseline).unwrap(), baseline_bytes);
    let refused = pilot.publish().output().unwrap();
    assert_eq!(refused.status.code(), Some(3), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("clean main"));
    assert_eq!(fs::read(baseline).unwrap(), baseline_bytes);
    pilot.assert_stopped();
}

fn unavailable_target_blocks_the_suite(pilot: Pilot) {
    let report = pilot.report(
        pilot.cli("unreachable").output().unwrap(),
        Status::Blocked,
        Cleanup::NotRequired,
    );
    assert!(report.runtime_error.unwrap().contains("readiness"));
    assert!(
        report.scenarios.iter().all(
            |s| s.status == Status::Blocked && s.detail.as_ref().unwrap().contains("readiness")
        )
    );
    pilot.assert_stopped();
}

fn connect_only_target_survives_the_run(pilot: Pilot) {
    let address_file = pilot.tmp.path().join("external-address");
    let mut server = OwnedChild(
        Command::new(pilot.root().join("bin/pilot"))
            .current_dir(pilot.root())
            .arg("serve")
            .stdout(File::create(&address_file).unwrap())
            .spawn()
            .unwrap(),
    );
    let address = await_evidence(|| {
        fs::read_to_string(&address_file)
            .ok()?
            .trim()
            .parse::<SocketAddr>()
            .ok()
    });
    pilot.report(
        pilot
            .cli("connect-only")
            .env("PILOT_EXTERNAL_ADDR", address.to_string())
            .output()
            .unwrap(),
        Status::Pass,
        Cleanup::NotRequired,
    );
    assert!(server.0.try_wait().unwrap().is_none());
    success(
        Command::new(pilot.root().join("bin/pilot"))
            .current_dir(pilot.root())
            .arg("ready")
            .env("MATATO_TARGET", address.to_string()),
    );
    pilot.assert_stopped();
    replay_http_manifest(&pilot, address);
    assert!(server.0.try_wait().unwrap().is_none());
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into();
    for cart in [3, 4] {
        let response = agent
            .get(format!("http://{address}/carts/{cart}"))
            .call()
            .unwrap();
        assert_eq!(response.status(), 404, "scenario left cart {cart} behind");
    }
}

fn replay_http_manifest(pilot: &Pilot, address: SocketAddr) {
    fs::remove_file(pilot.root().join(".matato-testing/project.json")).unwrap();
    fs::remove_file(
        pilot
            .root()
            .join(".matato-testing/suites/order-flow/plan.md"),
    )
    .unwrap();
    let scenario = |id, path, status, text, stored, expected_id| {
        serde_json::json!({
            "id": id,
            "steps": [
                {"id":"new-cart","method":"POST","path":"/carts","status":201,
                 "capture":{"name":"cart","pointer":""}, "json":{"":expected_id}},
                {"id":"checkout","method":"POST","path":path,"status":status,"text":text},
                {"id":"read-cart","method":"GET","path":"/carts/{cart}","status":200,"text":stored}
            ],
            "cleanup":{"id":"delete-cart","method":"DELETE","path":"/carts/{cart}","status":204}
        })
    };
    let suite = serde_json::json!({"version":2,"id":"order-flow","scenarios":[
        scenario("order.accepted", "/carts/{cart}/checkout/approve", 201, "order-accepted", "order-accepted", 999),
        scenario("order.payment-declined", "/carts/{cart}/checkout/decline", 422, "payment-declined", "cart-open", 4)
    ]});
    fs::write(
        pilot.root().join(SUITE),
        serde_json::to_vec(&suite).unwrap(),
    )
    .unwrap();
    let target = format!("http://{address}/");
    let cli = |action, url: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_matato-testing"));
        command
            .current_dir(pilot.root())
            .args([action, ".", "order-flow", "--url", url]);
        command
    };
    success(&mut cli("validate", &target));
    let mut blocked = suite.clone();
    blocked["scenarios"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .for_each(|scenario| {
            scenario["steps"].as_array_mut().unwrap().insert(0, serde_json::json!({
            "id":"check-fixture","method":"GET","path":"/ready","status":204,"precondition":true
        }));
        });
    fs::write(
        pilot.root().join(SUITE),
        serde_json::to_vec(&blocked).unwrap(),
    )
    .unwrap();
    let run = pilot.report(
        cli("run", &target).output().unwrap(),
        Status::Blocked,
        Cleanup::NotRequired,
    );
    assert!(
        run.scenarios
            .iter()
            .all(|s| s.failing_step.as_deref() == Some("check-fixture"))
    );
    fs::write(
        pilot.root().join(SUITE),
        serde_json::to_vec(&suite).unwrap(),
    )
    .unwrap();
    let run = pilot.report(
        cli("run", &target).output().unwrap(),
        Status::Fail,
        Cleanup::Passed,
    );
    assert_eq!(run.target_url.as_deref(), Some(target.as_str()));
    assert_eq!(run.scenarios[0].failing_step.as_deref(), Some("new-cart"));
    assert_eq!(run.scenarios[1].status, Status::Pass);
    assert_eq!(pilot.publish().output().unwrap().status.code(), Some(3));
    let latest = fs::read(pilot.root().join(LATEST)).unwrap();
    let rejected = cli("run", "file:///tmp").output().unwrap();
    assert_eq!(rejected.status.code(), Some(3));
    assert_eq!(fs::read(pilot.root().join(LATEST)).unwrap(), latest);
}

fn sigint_during_replay_stops_the_owned_target(pilot: Pilot) {
    pilot.replace_replay(
        0,
        "bin/first-replay",
        "bin/pilot \"$@\"\n: > \"$PILOT_STATE_DIR/../replay-ready\"\nexec sleep 30",
    );
    let mut runner = OwnedChild(
        pilot
            .cli("managed")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let address = await_evidence(|| {
        assert!(
            runner.0.try_wait().unwrap().is_none(),
            "runner exited before SIGINT"
        );
        if !pilot.tmp.path().join("replay-ready").exists() {
            return None;
        }
        let run_dir = fs::read_dir(pilot.state()).ok()?.next()?.ok()?.path();
        fs::read_to_string(run_dir.join("address"))
            .ok()?
            .parse::<SocketAddr>()
            .ok()
    });
    // SAFETY: this is the positive PID of our own child, not yet reaped.
    assert_eq!(
        unsafe { libc::kill(runner.0.id() as libc::pid_t, libc::SIGINT) },
        0
    );
    let status = await_evidence(|| runner.0.try_wait().unwrap());
    use std::io::Read;
    let mut output = Output {
        status,
        stdout: vec![],
        stderr: vec![],
    };
    runner
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut output.stdout)
        .unwrap();
    runner
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut output.stderr)
        .unwrap();
    let report = pilot.report(output, Status::Blocked, Cleanup::Passed);
    assert!(report.runtime_error.unwrap().contains("cancelled"));
    assert!(
        report.scenarios.iter().all(
            |s| s.status == Status::Blocked && s.detail.as_ref().unwrap().contains("cancelled")
        )
    );
    assert!(TcpStream::connect_timeout(&address, Duration::from_millis(250)).is_err());
    pilot.assert_stopped();
}

fn fixture_blockers_and_malformed_results_do_not_hide_later_outcomes(pilot: Pilot) {
    pilot.replace_replay(0, "bin/malformed", "printf '%s\\n' '{invalid json'");
    pilot.replace_replay(1, "bin/missing-fixture", r#"printf '%s\n' '{"version":1,"scenario_id":"order.payment-declined","status":"blocked","detail":"No declined-payment fixture is available"}'
exit 2"#);
    let report = pilot.report(
        pilot.cli("managed").output().unwrap(),
        Status::Blocked,
        Cleanup::Passed,
    );
    assert!(report.runtime_error.is_none());
    assert!(
        report.scenarios[0]
            .detail
            .as_ref()
            .unwrap()
            .contains("invalid replay result JSON")
    );
    assert_eq!(
        report.scenarios[1].detail.as_deref(),
        Some("No declined-payment fixture is available")
    );
    pilot.assert_stopped();
}

fn failed_partial_start_still_stops_and_reports_both_errors(pilot: Pilot) {
    pilot.script(
        "bin/pilot",
        r#"./target/debug/matato-http-pilot "$@"
case "$1" in
    start) exit 41 ;;
    stop) exit 42 ;;
esac"#,
    );
    let report = pilot.report(
        pilot.cli("managed").output().unwrap(),
        Status::Blocked,
        Cleanup::Failed,
    );
    let errors = report.runtime_error.unwrap();
    assert!(
        errors.contains("start: exit code 41") && errors.contains("stop: exit code 42"),
        "{errors}"
    );
    assert!(report.scenarios.iter().all(|s| s.status == Status::Blocked));
    pilot.assert_stopped();
}
