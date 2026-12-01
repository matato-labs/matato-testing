use super::*;
use std::os::unix::fs::PermissionsExt;

const HARNESS: &str = "fixture/command.sh";
const INPUT: &str = "fixture/expected";
const PROFILE: &str = ".matato-testing/project.json";
const STATE: &str = "fixture/owned-state";

// This trusted fixture owns one disposable file and checks its actual contents.
// All workloads run the same pinned entrypoint with different approved arguments.
const SCRIPT: &str = r#"#!/bin/sh
set -eu
[ -z "${MATATO_TEST_ONLY_MARKER+x}" ]
[ "$MATATO_TARGET" = "http://127.0.0.1:18765/" ]
[ -n "$MATATO_RUN_ID" ]
case "$1" in
  start) [ ! -e fixture/owned-state ]; printf '%s\n' "$2" > fixture/owned-state ;;
  ready) [ -f fixture/owned-state ] ;;
  stop) [ "$2" = 'clean' ]; /usr/bin/rm -- fixture/owned-state; [ ! -e fixture/owned-state ] ;;
  replay)
    read -r expected < fixture/expected
    read -r actual < fixture/owned-state
    if [ "$actual" = "$expected" ]; then
      printf '{"version":1,"scenario_id":"widget","status":"pass"}\n'
    else
      printf '{"version":1,"scenario_id":"widget","status":"fail","failing_step":"state","expected":"synthetic-ready","actual":"synthetic-other"}\n'
      exit 1
    fi ;;
  *) exit 2 ;;
esac
"#;

fn configure(project: &Project, initial: &str, stop: &str) -> Value {
    fs::create_dir_all(project.path("fixture")).unwrap();
    fs::create_dir_all(project.path(".matato-testing")).unwrap();
    fs::write(project.path(HARNESS), SCRIPT).unwrap();
    fs::set_permissions(project.path(HARNESS), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(project.path(INPUT), "synthetic-ready\n").unwrap();
    let command =
        |args: &[&str]| json!({"program":HARNESS,"args":args,"cwd":".","timeout_ms":1500});
    let replay = command(&["replay"]);
    let target = "http://127.0.0.1:18765/";
    let profile = json!({"version":1,"profiles":[{"id":"managed","runtime":{
        "kind":"managed","target":target,"start":command(&["start", initial]),"readiness":command(&["ready"]),"stop":command(&["stop", stop])}}]});
    fs::write(project.path(PROFILE), profile.to_string()).unwrap();
    let hashes: std::collections::BTreeMap<_, _> = [PROFILE, HARNESS, INPUT]
        .into_iter()
        .map(|path| {
            let digest = ring::digest::digest(
                &ring::digest::SHA256,
                &fs::read(project.path(path)).unwrap(),
            );
            (
                path,
                digest
                    .as_ref()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>(),
            )
        })
        .collect();
    project.policy(
        json!({"profile":"managed","target":target,"files":hashes,"scenarios":{"widget":replay}}),
    );
    let plan = "## Scenario: widget\n\nRequire the expected synthetic fixture state. Stop removes the owned state file.\n";
    let manifest = json!({"version":4,"kind":"command","id":"widget-check","recipe":{
        "id":"widget-check","version":1,"scenarios":[{"id":"widget","replay":replay}]}});
    json!({"id":"widget-check","revision":1,"plan":plan,"binding":{"kind":"command","profile":"managed"},
        "references":[INPUT],"files":{"suite.json":{"content":manifest.to_string()},"plan.md":{"content":plan}}})
}

#[test]
fn pinned_command_runs_with_owned_cleanup_and_same_saved_environment() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let draft = configure(&project, "synthetic-ready", "clean");
    let mut changed = draft.clone();
    change_manifest(&mut changed, |m| {
        m["recipe"]["scenarios"][0]["replay"]["args"] = json!(["ready"])
    });
    let (_, report) = project.verify(&project.stage(&changed), 2);
    assert!(report.contains("operator fixture policy"));
    assert!(!project.path(STATE).exists());
    assert!(!project.path(SUITE).exists());
    changed = draft.clone();
    changed["files"]["added"] = json!({"content":"not trusted", "executable":true});
    let (_, report) = project.verify(&project.stage(&changed), 2);
    assert!(report.contains("no candidate executables"));
    assert!(!project.path(STATE).exists());
    let stale = project.stage(&draft);
    fs::write(project.path(INPUT), "changed\n").unwrap();
    let (_, report) = project.verify(&project.stage(&draft), 2);
    assert!(report.contains("operator fixture policy"));
    assert!(!project.path(STATE).exists());
    let (_, report) = project.verify(&stale, 2);
    assert!(report.contains("covered inputs are invalid or changed"));
    assert!(!project.path(STATE).exists());
    fs::write(project.path(INPUT), "synthetic-ready\n").unwrap();
    let (_, report) = project.verify(&project.stage(&draft), 0);
    assert!(report.contains("Scenario widget: pass"));
    assert!(report.contains("runtime/stop (cleanup): pass"));
    assert!(!project.path(STATE).exists());
    fs::remove_file(project.path("fixture.json")).unwrap();
    let execute = || {
        project.cli(&[
            "execute",
            "widget-check",
            "--profile",
            "managed",
            "--verbose",
        ])
    };
    let (_, report) = read_report(execute(), 0);
    assert!(report.contains("runtime/stop (cleanup): pass"));
    assert!(!project.path(STATE).exists());
    fs::write(project.path(INPUT), "changed\n").unwrap();
    let (_, report) = read_report(execute(), 2);
    assert!(report.contains("invalid or mismatched suite verification"));
    assert!(!project.path(STATE).exists());
}

#[test]
fn command_assertion_or_failed_stop_does_not_publish() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let draft = configure(&project, "synthetic-other", "clean");
    let (_, report) = project.verify(&project.stage(&draft), 1);
    assert!(report.contains("Scenario widget: fail"));
    assert!(report.contains("runtime/stop (cleanup): pass"));
    assert!(!project.path(STATE).exists());
    assert!(!project.path(SUITE).exists());
    let draft = configure(&project, "synthetic-ready", "fail");
    let (_, report) = project.verify(&project.stage(&draft), 2);
    assert!(report.contains("runtime/stop (cleanup): blocked"));
    assert!(project.path(STATE).exists());
    assert!(!project.path(SUITE).exists());
}
