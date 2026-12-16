use super::fixture::Fixture;
use crate::{
    contract::{CommandSpec, RuntimeProfile},
    evidence::{Diagnostic, Evidence},
    runtime::{install_ctrl_c_handler, is_cancelled},
    scenarios::World,
};
use cucumber::{given, then, when};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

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

#[given("a managed browser fixture")]
fn setup(world: &mut World) {
    world.put(fixture());
}

#[given("another run owns an unrelated fixture")]
fn other(world: &mut World) {
    fs::write(
        world.get::<TempDir>().path().join("owned-other-run"),
        b"unrelated",
    )
    .unwrap();
}

struct Lifecycle {
    prepared: Result<(), Diagnostic>,
    prepare_time: Duration,
    ownership: Option<String>,
    readiness_started: bool,
    finished: Result<(), Diagnostic>,
    finish_time: Duration,
    total: Duration,
}

#[when(expr = "I prepare and finish the fixture with {string}, {string} and {string}")]
fn lifecycle(world: &mut World, start: String, ready: String, stop: String) {
    let root = world.get::<TempDir>().path();
    let mut profile = managed(root, &start, &ready, &stop);
    if start == "invalid-executable" {
        let RuntimeProfile::Managed { start, .. } = &mut profile;
        start.program = root.join("invalid-executable");
        fs::write(&start.program, b"not an executable format").unwrap();
        fs::set_permissions(&start.program, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut runtime = Fixture::new(&profile, RUN, "browser", "checkout");
    let mut evidence = open_evidence(root);
    let began = Instant::now();
    let prepared = runtime.prepare(&mut evidence);
    let prepare_time = began.elapsed();
    let ownership = fs::read_to_string(root.join("owned-test-run")).ok();
    let readiness_started = root.join("hanging-test-run").exists();
    let teardown = Instant::now();
    let finished = runtime.finish(&mut evidence);
    world.put(Lifecycle {
        prepared,
        prepare_time,
        ownership,
        readiness_started,
        finished,
        finish_time: teardown.elapsed(),
        total: began.elapsed(),
    });
}

#[then("setup acquires the explicit target")]
fn acquired(world: &mut World) {
    let run = world.get::<Lifecycle>();
    assert_eq!(run.prepared, Ok(()));
    assert_eq!(run.ownership.as_deref(), Some(TARGET));
}

#[then("the unrelated fixture stays unchanged")]
fn preserved(world: &mut World) {
    assert_eq!(
        fs::read(world.get::<TempDir>().path().join("owned-other-run")).unwrap(),
        b"unrelated"
    );
}

#[then("setup fails")]
fn failed(world: &mut World) {
    assert_eq!(
        world.get::<Lifecycle>().prepared,
        Err(Diagnostic::SetupFailed)
    );
}

#[then("setup returns within three seconds")]
fn deadline(world: &mut World) {
    assert!(world.get::<Lifecycle>().prepare_time < Duration::from_secs(3));
}

#[then("startup leaves ownership but skips readiness")]
fn partial(world: &mut World) {
    let run = world.get::<Lifecycle>();
    assert!(run.ownership.is_some());
    assert!(!run.readiness_started);
}

#[then("teardown succeeds")]
fn finished(world: &mut World) {
    assert_eq!(world.get::<Lifecycle>().finished, Ok(()));
}

#[then("teardown fails within three seconds")]
fn timeout(world: &mut World) {
    let run = world.get::<Lifecycle>();
    assert_eq!(run.prepared, Ok(()));
    assert_eq!(run.finished, Err(Diagnostic::CleanupFailed));
    assert!(run.finish_time < Duration::from_secs(3));
}

#[then("stop runs once and removes the owned fixture")]
fn stopped_once(world: &mut World) {
    let root = world.get::<TempDir>().path();
    assert!(!root.join("owned-test-run").exists());
    assert_eq!(
        fs::read_to_string(root.join("stops-test-run")).unwrap(),
        "stopped\n"
    );
}

#[then("the lifecycle returns within three seconds and the descendant stops")]
fn descendant(world: &mut World) {
    assert!(world.get::<Lifecycle>().total < Duration::from_secs(3));
    let root = world.get::<TempDir>();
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

struct Interrupt {
    rejection: Result<(), Diagnostic>,
    competing_finish: Result<(), Diagnostic>,
    output: std::process::Output,
}

#[when("a competitor requests the lease and I interrupt readiness")]
fn interrupt(world: &mut World) {
    let root = world.get::<TempDir>();
    let worker = Command::new(std::env::current_exe().unwrap())
        .arg("--ctrl-c-worker")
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

    world.put(Interrupt {
        rejection,
        competing_finish,
        output,
    });
}

#[then("the competitor fails setup without stopping the fixture")]
fn rejected(world: &mut World) {
    let result = world.get::<Interrupt>();
    assert_eq!(result.rejection, Err(Diagnostic::SetupFailed));
    assert_eq!(result.competing_finish, Ok(()));
    assert!(
        !world
            .get::<TempDir>()
            .path()
            .join("stops-competitor")
            .exists()
    );
}

#[then("the worker observes cancellation, finishes and reaps the command")]
fn cancelled(world: &mut World) {
    let output = &world.get::<Interrupt>().output;
    let hanging = world.get::<TempDir>().path().join("hanging-test-run");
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
}

#[then("the next run can acquire and release the lease")]
fn next_run(world: &mut World) {
    let root = world.get::<TempDir>().path();
    let competing_profile = managed(root, "start", "ready", "stop");
    let mut evidence = open_evidence(root);
    let mut next = Fixture::new(&competing_profile, "next-run", "browser", "checkout");
    next.prepare(&mut evidence).unwrap();
    next.finish(&mut evidence).unwrap();
}

// Keep process-wide signal handlers and cancellation state out of the runner.
pub(crate) fn ctrl_c_worker() {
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
