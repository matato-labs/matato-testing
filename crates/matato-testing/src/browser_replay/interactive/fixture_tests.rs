use super::*;
use crate::runtime::install_ctrl_c_handler;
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
        program: root.join("lifecycle.sh"),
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
                "/tests/fixtures/browser/lifecycle.sh"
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
            if matches!(readiness, "hang" | "hold-stdout") {
                150
            } else {
                2000
            },
        ),
        stop: command(root, stop, if stop == "slow-stop" { 150 } else { 2000 }),
    }
}

fn open_evidence(root: &Path) -> Evidence {
    let run_id = crate::evidence::new_run_id().unwrap();
    Evidence::open(root, &run_id).unwrap()
}

fn stopped_once(root: &Path) {
    assert!(!root.join("owned-test-run").exists());
    assert_eq!(
        fs::read_to_string(root.join("stops-test-run")).unwrap(),
        "stopped\n"
    );
}

#[test]
fn teardown_removes_only_the_owned_browser_fixture() {
    let root = fixture();
    let profile = managed(root.path(), "start", "ready", "stop");
    let other = root.path().join("owned-other-run");
    fs::write(&other, b"unrelated").unwrap();
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(root.path());
    runtime.prepare(&mut evidence).unwrap();
    assert_eq!(
        fs::read_to_string(root.path().join("owned-test-run")).unwrap(),
        TARGET
    );

    runtime.finish(&mut evidence).unwrap();
    stopped_once(root.path());
    assert_eq!(fs::read(other).unwrap(), b"unrelated");
}

#[test]
fn readiness_timeout_is_infrastructure_failure_and_still_stops() {
    let root = fixture();
    let profile = managed(root.path(), "start", "hang", "stop");
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(root.path());
    let began = Instant::now();
    let error = runtime.prepare(&mut evidence).unwrap_err();
    assert_eq!(error, Diagnostic::SetupFailed);
    assert!(began.elapsed() < Duration::from_secs(3));
    runtime.finish(&mut evidence).unwrap();
    stopped_once(root.path());
}

#[test]
fn failed_start_stops_once_even_if_it_partly_started() {
    let root = fixture();
    let profile = managed(root.path(), "partial-start", "hang", "stop");
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(root.path());
    let error = runtime.prepare(&mut evidence).unwrap_err();
    assert_eq!(error, Diagnostic::SetupFailed);
    assert!(root.path().join("owned-test-run").exists());
    assert!(!root.path().join("hanging-test-run").exists());
    runtime.finish(&mut evidence).unwrap();
    stopped_once(root.path());
}

#[test]
fn spawn_failure_after_acquiring_ownership_still_attempts_stop() {
    let root = fixture();
    let mut profile = managed(root.path(), "start", "ready", "stop");
    let RuntimeProfile::Managed { start, .. } = &mut profile;
    start.program = root.path().join("invalid-executable");
    fs::write(&start.program, b"not an executable format").unwrap();
    fs::set_permissions(&start.program, fs::Permissions::from_mode(0o700)).unwrap();
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(root.path());
    let error = runtime.prepare(&mut evidence).unwrap_err();
    assert_eq!(error, Diagnostic::SetupFailed);
    runtime.finish(&mut evidence).unwrap();
    stopped_once(root.path());
}

#[test]
fn stop_timeout_is_reported_and_stop_is_not_retried() {
    let root = fixture();
    let profile = managed(root.path(), "start", "ready", "slow-stop");
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(root.path());
    runtime.prepare(&mut evidence).unwrap();
    let began = Instant::now();
    let error = runtime.finish(&mut evidence).unwrap_err();
    assert_eq!(error, Diagnostic::CleanupFailed);
    assert!(began.elapsed() < Duration::from_secs(3));
    stopped_once(root.path());
}

#[test]
fn descendant_holding_stdout_cannot_delay_return_or_keep_running() {
    let root = fixture();
    let profile = managed(root.path(), "start", "hold-stdout", "stop");
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(root.path());
    let began = Instant::now();
    assert_eq!(runtime.prepare(&mut evidence), Err(Diagnostic::SetupFailed));
    runtime.finish(&mut evidence).unwrap();
    stopped_once(root.path());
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
fn sigint_cancels_readiness_and_holds_the_lease_through_teardown() {
    // Keep the process-wide handler and cancellation state out of the test runner.
    let root = fixture();
    let worker = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "browser_replay::interactive::fixture::tests::ctrl_c_worker",
            "--ignored",
            "--nocapture",
        ])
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
    let mut competing = Fixture::new(&competing_profile, "competitor", "browser", "checkout");
    let mut evidence = open_evidence(root.path());
    let rejection = competing.prepare(&mut evidence);
    let competing_finish = competing.finish(&mut evidence);
    // SAFETY: the worker is our own child and has not been reaped.
    let signal = unsafe { libc::kill(worker.id() as libc::pid_t, libc::SIGINT) };
    let output = worker.wait_with_output().unwrap();
    assert_eq!(signal, 0);
    assert_eq!(rejection, Err(Diagnostic::SetupFailed));
    competing_finish.unwrap();
    assert!(!root.path().join("stops-competitor").exists());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pid = fs::read_to_string(hanging).unwrap();
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "command child was not reaped"
    );
    stopped_once(root.path());

    let mut next = Fixture::new(&competing_profile, "next-run", "browser", "checkout");
    next.prepare(&mut evidence).unwrap();
    next.finish(&mut evidence).unwrap();
}

#[test]
#[ignore = "runs in a disposable subprocess to isolate SIGINT"]
fn ctrl_c_worker() {
    let root =
        PathBuf::from(std::env::var_os("MATATO_RUNTIME_TEST_ROOT").expect("runtime fixture root"));
    install_ctrl_c_handler().unwrap();
    let mut profile = managed(&root, "start", "hang", "stop");
    let RuntimeProfile::Managed { readiness, .. } = &mut profile;
    readiness.timeout_ms = 5000;
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(&root);
    assert_eq!(runtime.prepare(&mut evidence), Err(Diagnostic::Cancelled));
    runtime.finish(&mut evidence).unwrap();
    assert!(is_cancelled());
}
