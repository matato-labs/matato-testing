#![cfg(target_os = "linux")]

use matato_testing::{
    contract::{CommandSpec, RuntimeProfile},
    runtime::{Runtime, execute, install_ctrl_c_handler, is_cancelled},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const TARGET: &str = "explicit-target";
const RUN: &str = "test-run";

fn command(root: &Path, action: &str, timeout_ms: u64) -> CommandSpec {
    CommandSpec {
        program: root.join("command.sh"),
        args: vec![action.into()],
        cwd: root.into(),
        timeout_ms,
    }
}

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let script = command(root.path(), "", 1).program;
    // A sibling test can fork while a writable file descriptor is open here.
    assert!(
        Command::new("cp")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/runtime/command.sh"
            ))
            .arg(&script)
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    root
}

fn managed(root: &Path, start: &str, readiness: &str, stop: &str) -> RuntimeProfile {
    RuntimeProfile::Managed {
        target: TARGET.into(),
        start: command(root, start, 2000),
        readiness: command(
            root,
            readiness,
            if readiness == "hang" { 150 } else { 2000 },
        ),
        stop: command(root, stop, if stop == "slow-stop" { 150 } else { 2000 }),
    }
}

fn stopped_once(root: &Path) {
    assert!(!root.join("owned-test-run").exists());
    assert_eq!(
        fs::read_to_string(root.join("stops-test-run")).unwrap(),
        "stopped\n"
    );
}

#[test]
fn scenario_exit_one_is_not_a_supervision_error_and_only_owned_state_is_removed() {
    let root = fixture();
    let profile = managed(root.path(), "start", "ready", "stop");
    let other = root.path().join("owned-other-run");
    fs::write(&other, b"unrelated").unwrap();
    let mut runtime = Runtime::new(&profile, RUN);
    runtime.prepare().unwrap();
    assert_eq!(
        fs::read_to_string(root.path().join("owned-test-run")).unwrap(),
        TARGET
    );

    let output = execute(&command(root.path(), "assertion", 2000), TARGET, RUN).unwrap();
    assert_eq!(output.exit_code, Some(1));
    assert_eq!(output.stdout, b"business rejection");
    runtime.finish().unwrap();
    stopped_once(root.path());
    assert_eq!(fs::read(other).unwrap(), b"unrelated");
}

#[test]
fn readiness_timeout_is_infrastructure_failure_and_still_stops() {
    let root = fixture();
    let profile = managed(root.path(), "start", "hang", "stop");
    let mut runtime = Runtime::new(&profile, RUN);
    let began = Instant::now();
    let error = runtime.prepare().unwrap_err();
    assert!(
        error.contains("readiness") && error.contains("timed out"),
        "{error}"
    );
    assert!(began.elapsed() < Duration::from_secs(3));
    runtime.finish().unwrap();
    stopped_once(root.path());
}

#[test]
fn failed_start_stops_once_even_if_it_partly_started() {
    let root = fixture();
    let profile = managed(root.path(), "partial-start", "hang", "stop");
    let mut runtime = Runtime::new(&profile, RUN);
    let error = runtime.prepare().unwrap_err();
    assert!(
        error.contains("start") && error.contains("exit code 17"),
        "{error}"
    );
    assert!(root.path().join("owned-test-run").exists());
    assert!(!root.path().join("hanging-test-run").exists());
    runtime.finish().unwrap();
    stopped_once(root.path());
}

#[test]
fn spawn_failure_after_acquiring_ownership_still_attempts_stop() {
    let root = fixture();
    let mut profile = managed(root.path(), "start", "ready", "stop");
    let RuntimeProfile::Managed { start, .. } = &mut profile else {
        unreachable!()
    };
    start.program = root.path().join("invalid-executable");
    fs::write(&start.program, b"not an executable format").unwrap();
    fs::set_permissions(&start.program, fs::Permissions::from_mode(0o700)).unwrap();
    let mut runtime = Runtime::new(&profile, RUN);
    let error = runtime.prepare().unwrap_err();
    assert!(
        error.contains("start") && error.contains("spawn"),
        "{error}"
    );
    runtime.finish().unwrap();
    stopped_once(root.path());
}

#[test]
fn stop_timeout_is_reported_and_stop_is_not_retried() {
    let root = fixture();
    let profile = managed(root.path(), "start", "ready", "slow-stop");
    let mut runtime = Runtime::new(&profile, RUN);
    runtime.prepare().unwrap();
    let began = Instant::now();
    let error = runtime.finish().unwrap_err();
    assert!(
        error.contains("stop") && error.contains("timed out"),
        "{error}"
    );
    assert!(began.elapsed() < Duration::from_secs(3));
    stopped_once(root.path());
}

#[test]
fn connect_only_never_stops_the_explicit_target() {
    let root = fixture();
    let target = root.path().join("external");
    fs::write(&target, b"already running").unwrap();
    for check in ["ready", "hang"] {
        let profile = RuntimeProfile::External {
            target: target.to_str().unwrap().into(),
            readiness: command(root.path(), check, if check == "hang" { 150 } else { 2000 }),
        };
        let mut runtime = Runtime::new(&profile, RUN);
        assert_eq!(runtime.prepare().is_ok(), check == "ready");
        runtime.finish().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"already running");
        assert!(!root.path().join("stops-test-run").exists());
    }
}

#[test]
fn stdout_is_drained_but_only_the_overflow_sentinel_is_kept() {
    let root = fixture();
    let mut spec = command(root.path(), "overflow", 2000);
    spec.args.push("literal argument; $HOME".into());
    let output = execute(&spec, TARGET, RUN).unwrap();
    assert_eq!(output.exit_code, Some(0));
    assert_eq!(output.stdout.len(), 65_537);
    assert!(output.stdout.starts_with(b"literal argument; $HOME\n"));
}

#[test]
fn descendant_holding_stdout_cannot_delay_return_or_keep_running() {
    let root = fixture();
    let began = Instant::now();
    let error = execute(&command(root.path(), "hold-stdout", 200), TARGET, RUN).unwrap_err();
    assert!(error.contains("timed out"), "{error}");
    assert!(began.elapsed() < Duration::from_secs(3));
    let pid = fs::read_to_string(root.path().join("descendant-test-run")).unwrap();
    let stat = PathBuf::from(format!("/proc/{pid}/stat"));
    let deadline = Instant::now() + Duration::from_secs(2);
    while let Ok(info) = fs::read_to_string(&stat) {
        // Once killed, the orphan may be a zombie until its reaper collects it.
        if info.rsplit_once(") ").unwrap().1.starts_with('Z') {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "descendant still running: {info}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn sigint_cancels_replay_reaps_the_child_and_stops_while_holding_the_lease() {
    // Keep the process-wide handler and cancellation state out of the test runner.
    let root = fixture();
    let worker = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "ctrl_c_worker", "--ignored", "--nocapture"])
        .env("MATATO_RUNTIME_TEST_ROOT", root.path())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let hanging = root.path().join("hanging-test-run");
    let deadline = Instant::now() + Duration::from_secs(3);
    while !fs::metadata(&hanging).is_ok_and(|info| info.len() > 0) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let competing_profile = managed(root.path(), "start", "ready", "stop");
    let mut competing = Runtime::new(&competing_profile, "competitor");
    let rejection = competing.prepare();
    let competing_finish = competing.finish();
    // SAFETY: the worker is our own child and has not been reaped.
    let signal = unsafe { libc::kill(worker.id() as libc::pid_t, libc::SIGINT) };
    let output = worker.wait_with_output().unwrap();
    assert_eq!(signal, 0);
    assert!(rejection.unwrap_err().contains("already in use"));
    competing_finish.unwrap();
    assert!(!root.path().join("stops-competitor").exists());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("fixture: waiting for cancellation"));
    let pid = fs::read_to_string(hanging).unwrap();
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "command child was not reaped"
    );
    stopped_once(root.path());

    let mut next = Runtime::new(&competing_profile, "next-run");
    next.prepare().unwrap();
    next.finish().unwrap();
}

#[test]
#[ignore = "runs in a disposable subprocess to isolate SIGINT"]
fn ctrl_c_worker() {
    let root =
        PathBuf::from(std::env::var_os("MATATO_RUNTIME_TEST_ROOT").expect("runtime fixture root"));
    install_ctrl_c_handler().unwrap();
    let profile = managed(&root, "start", "ready", "stop");
    let mut runtime = Runtime::new(&profile, RUN);
    runtime.prepare().unwrap();
    let error = execute(&command(&root, "hang", 5000), TARGET, RUN).unwrap_err();
    runtime.finish().unwrap();
    assert!(is_cancelled() && error.contains("cancelled"), "{error}");
}
