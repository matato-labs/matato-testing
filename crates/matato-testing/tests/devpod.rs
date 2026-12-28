#![cfg(target_os = "linux")]

use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

fn executable(path: &Path, script: &str) {
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cucumber::when(expr = "local replay inspects a container with {word}")]
fn inspect_container(world: &mut crate::World, issue: String) {
    let project = world.take::<tempfile::TempDir>();
    let root = project.path();
    fs::create_dir(root.join(".matato-testing")).unwrap();
    fs::write(root.join(".matato-testing/local.sh"), "exit 0").unwrap();
    executable(
        &root.join("docker"),
        "#!/bin/sh\nif [ \"$1 $2\" = 'container inspect' ]; then printf '%s' \"$INSPECT\"; else touch reserved; exit 1; fi\n",
    );
    let isolated = json!([{
        "Id": "0123456789ab0123456789ab0123456789ab0123456789ab0123456789ab0123",
        "State": { "Running": true }, "HostConfig": { "NetworkMode": "none", "Privileged": false },
        "Mounts": []
    }]);
    let (field, unsafe_value) = match issue.as_str() {
        "short-id" => ("/0/Id", json!("0123456789ab")),
        "wrong-id" => ("/0/Id", json!("f".repeat(64))),
        "stopped" => ("/0/State/Running", json!(false)),
        "network" => ("/0/HostConfig/NetworkMode", json!("bridge")),
        "privileges" => ("/0/HostConfig/Privileged", json!(true)),
        "bind" => ("/0/Mounts", json!([{"Type":"volume"},{"Type":"bind"}])),
        "unknown-mount" => ("/0/Mounts", json!([{}])),
        _ => panic!("unknown inspection case"),
    };

    let mut metadata = isolated;
    *metadata.pointer_mut(field).unwrap() = unsafe_value;
    let output = Command::new(env!("CARGO_BIN_EXE_matato-testing"))
        .current_dir(root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env("INSPECT", metadata.to_string())
        .args(["execute", "--all", "--local", "0123456789ab"])
        .output()
        .unwrap();
    world.put((project, output, metadata));
}

#[cucumber::then(expr = "reservation is refused with {string}")]
fn refused(world: &mut crate::World, reason: String) {
    let (project, output, metadata) =
        world.take::<(tempfile::TempDir, std::process::Output, serde_json::Value)>();
    let root = project.path();
    assert_eq!(output.status.code(), Some(3), "{metadata}: {output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(&reason),
        "{output:?}"
    );
    assert!(!root.join("reserved").exists(), "guest touched: {metadata}");
}

/// Stand in for the Docker daemon. Run guest commands under a temporary guest root.
const DOCKER: &str = r#"#!/bin/sh
set -eu
if [ "$1" = container ]; then
  [ "$*" = "container inspect 0123456789ab" ]
  echo '[{"Id":"0123456789ab0123456789ab0123456789ab0123456789ab0123456789ab0123","State":{"Running":true},"HostConfig":{"NetworkMode":"none","Privileged":false},"Mounts":[]}]'
  exit
fi
[ "$1" = exec ]; shift
if [ "$1" = -i ]; then shift; fi
if [ "$1" = -w ]; then
  [ "$2" = /tmp/matato-testing-active ]; shift 2
fi
[ "$1" = 0123456789ab0123456789ab0123456789ab0123456789ab0123456789ab0123 ]; shift
case "$1" in
  mkdir) exec mkdir -m 700 "$GUEST" ;;
  rm) exec rm -r "$GUEST" ;;
  *) cd "$GUEST"; exec "$@" ;;
esac
"#;

#[cucumber::when(
    expr = "the host is interrupted after a {word} report and the guest exits with {int}"
)]
fn interrupt_replay(world: &mut crate::World, report: String, guest_exit: i32) {
    let project = world.take::<tempfile::TempDir>();
    let root = project.path();
    let catalog = root.join(".matato-testing");
    fs::create_dir(&catalog).unwrap();
    fs::write(catalog.join("local.sh"), "echo \"$1\" >> \"$AUDIT\"\n").unwrap();
    executable(&root.join("docker"), DOCKER);
    // The guest commits its report before the host receives SIGTERM. Exercise both a
    // signalled guest and one that finishes with a normal exit code during cancellation.
    executable(
        &root.join("matato-testing"),
        r#"#!/bin/sh
set -eu
trap 'exit "$GUEST_EXIT"' TERM
mkdir -p .matato-testing/results
printf '%s' "$SNAPSHOT" > .matato-testing/results/latest.json
touch "$READY"
# Bound the test even if the host stops forwarding cancellation.
sleep 8 & wait
exit 99
"#,
    );
    let error = match report.as_str() {
        "blocked" => "null",
        "error" => r#""runner failed""#,
        _ => panic!("unexpected report"),
    };

    let snapshot = format!(r#"{{"status":"blocked","runner_error":{error}}}"#);
    let ready = root.join("ready");
    let guest = root.join("guest");
    let audit = root.join("audit");
    let mut cli = Command::new(env!("CARGO_BIN_EXE_matato-testing"))
        .args(["execute", "--all", "--local", "0123456789ab"])
        .current_dir(root)
        .env("PATH", format!("{}:/usr/bin:/bin", root.display()))
        .env("GUEST", &guest)
        .env("AUDIT", &audit)
        .env("READY", &ready)
        .env("GUEST_EXIT", guest_exit.to_string())
        .env("SNAPSHOT", &snapshot)
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !ready.exists() {
        if cli.try_wait().unwrap().is_some() || Instant::now() > deadline {
            let _ = cli.kill();
            panic!(
                "guest did not commit its report: {:?}",
                cli.wait_with_output().unwrap()
            );
        }
        thread::sleep(Duration::from_millis(10));
    }
    // SAFETY: this test owns the live child process and signals only that process.
    assert_eq!(unsafe { libc::kill(cli.id() as i32, libc::SIGTERM) }, 0);
    let output = cli.wait_with_output().unwrap();
    world.put((project, output, snapshot));
}

#[cucumber::then(
    expr = "the host exits with {int} and imports the report before releasing the guest"
)]
fn imported_report(world: &mut crate::World, expected: i32) {
    let (project, output, snapshot) =
        world.take::<(tempfile::TempDir, std::process::Output, String)>();
    let root = project.path();
    let catalog = root.join(".matato-testing");
    let audit = root.join("audit");
    let guest = root.join("guest");
    assert_eq!(output.status.code(), Some(expected), "{output:?}");
    assert_eq!(
        fs::read_to_string(catalog.join("results/latest.json")).unwrap(),
        snapshot
    );
    assert_eq!(fs::read_to_string(&audit).unwrap(), "start\nstop\n");
    assert!(
        !guest.exists(),
        "guest reservation must be released after cleanup"
    );
}

#[cucumber::when(expr = "the selected container renders {word} with screenshots {word}")]
fn replay_container(world: &mut crate::World, heading: String, screenshots: String) {
    let container = std::env::var("MATATO_TEST_CONTAINER_ID").unwrap();
    let project = world.take::<tempfile::TempDir>();
    let catalog = project.path().join(".matato-testing");
    let suite = catalog.join("suites/view");
    fs::create_dir_all(&suite).unwrap();
    fs::write(suite.join("suite.json"), r#"{"kind":"interactive_browser","id":"view","scenarios":[{"id":"title","steps":[{"id":"open","action":"navigate","path":"/"},{"id":"check","action":"assert_text","selector":{"test_id":"title"},"text":"Synthetic","timeout_ms":1000}]}]}"#).unwrap();
    fs::write(
        project.path().join("page.rs"),
        include_str!("fixtures/devpod/page.rs"),
    )
    .unwrap();
    fs::write(catalog.join("local.files"), "index.html\npage.rs\n").unwrap();
    fs::write(
        catalog.join("local.sh"),
        r#"set -eu
if [ "$1" = start ]; then
  rustc page.rs -o page
  ./page </dev/null >app.log 2>&1 &
  echo $! > app.pid
  for i in {1..50}; do
    kill -0 "$(cat app.pid)" && curl -fsS http://127.0.0.1:18765/ >/dev/null 2>&1 && exit 0
    sleep .1
  done
  exit 1
fi
[ ! -f app.pid ] || kill "$(cat app.pid)"
"#,
    )
    .unwrap();
    let flag = match screenshots.as_str() {
        "enabled" => None,
        "disabled" => Some("--no-screenshots"),
        _ => panic!("unknown screenshot mode"),
    };

    fs::write(
        project.path().join("index.html"),
        format!("<h1 data-testid='title'>{heading}</h1>"),
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_matato-testing"))
        .current_dir(project.path())
        .args(["execute", "--local", &container, "--id", "title"])
        .args(flag)
        .output()
        .unwrap();
    world.put((project, output, flag));
}

#[cucumber::then(
    expr = "local replay exits with {int} and imports {word} with the selected evidence"
)]
fn imported_evidence(world: &mut crate::World, code: i32, verdict: String) {
    let (project, output, flag) = world.take::<(
        tempfile::TempDir,
        std::process::Output,
        Option<&'static str>,
    )>();
    let catalog = project.path().join(".matato-testing");
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let results = catalog.join("results");
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(results.join("latest.json")).unwrap()).unwrap();
    assert_eq!(report["status"], verdict);
    let evidence = results
        .join("runs")
        .join(report["run_id"].as_str().unwrap());
    if flag.is_some() {
        assert!(!evidence.exists());
        return;
    }
    assert!(evidence.join("report.md").is_file());
    assert!(
        fs::read(evidence.join("screenshot-000002.png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
}
