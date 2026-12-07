#![cfg(target_os = "linux")]

use matato_testing::planning;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Output},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const SUITE: &str = ".matato-testing/suites/widget-check";
const DRAFTS: &str = ".matato-testing/drafts";

#[path = "verification/auth.rs"]
mod auth;
#[path = "verification/direct_http.rs"]
mod direct_http;
#[cfg(feature = "browser")]
#[path = "verification/native_browser.rs"]
mod native_browser;
#[path = "verification/socket.rs"]
mod socket;

struct Project {
    dir: tempfile::TempDir,
    url: String,
}

impl Project {
    fn new(listener: &TcpListener) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let project = Self { dir, url };
        project.policy(json!({"url":project.url,"get":["/health"],"resources":{"/widgets":"/id"}}));
        project
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.cli_command(args).output().unwrap()
    }

    fn cli_command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_matato-testing"));
        command
            .current_dir(self.dir.path())
            .args(args)
            .env("MATATO_TEST_ONLY_MARKER", "synthetic-not-a-credential");
        command
    }

    fn policy(&self, value: Value) {
        fs::write(self.path("fixture.json"), value.to_string()).unwrap();
    }

    fn draft(&self) -> Value {
        let manifest = json!({"id":"widget-check","kind":"http","recipe":{
            "id":"widget-check","scenarios":[
                {"id":"health","steps":[{"id":"read-health","method":"GET","path":"/health","status":200}]},
                {"id":"widget","steps":[{"id":"create","method":"POST","path":"/widgets","status":201,
                    "capture":{"name":"widget","pointer":"/id"},"json":{"/state":"created"}}],
                    "cleanup":{"id":"delete","method":"DELETE","path":"/widgets/{widget}","status":204}}
            ]
        }});
        json!({"id":"widget-check","revision":1,"plan":"Check health and create and remove one widget.",
            "binding":{"kind":"http","url":self.url},"files":{"suite.json":{"content":manifest.to_string()}}})
    }

    fn stage(&self, draft: &Value) -> String {
        self.try_stage(draft).unwrap()
    }

    fn try_stage(&self, draft: &Value) -> Result<String, &'static str> {
        planning::stage(self.dir.path(), draft.to_string().as_bytes())
    }

    fn verify(&self, id: &str, code: u8) -> (PathBuf, String) {
        self.verify_with_policy(id, "fixture.json", code)
    }

    fn verify_with_policy(&self, id: &str, policy: &str, code: u8) -> (PathBuf, String) {
        let output = planning::verify(self.dir.path(), id, &self.path(policy)).unwrap();
        assert_eq!(output.code, code, "{}", output.summary);
        report_from_text(&output.report)
    }
}

fn change_manifest(draft: &mut Value, change: impl FnOnce(&mut Value)) {
    let bytes = draft["files"]["suite.json"]["content"].as_str().unwrap();
    let mut manifest = serde_json::from_str(bytes).unwrap();
    change(&mut manifest);
    draft["files"]["suite.json"]["content"] = json!(manifest.to_string());
}

fn read_report(output: Output, code: i32) -> (PathBuf, String) {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let (path, json) = report_from_text(&stdout);
    assert!(path.ends_with(".matato-testing/results/latest.json"));
    assert_eq!(serde_json::from_str::<Value>(&json).unwrap()["version"], 1);
    (path, stdout)
}

fn report_from_text(stdout: &str) -> (PathBuf, String) {
    let report = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Report: "))
        .unwrap();
    let path = PathBuf::from(serde_json::from_str::<String>(report).unwrap());
    let text = fs::read_to_string(&path).unwrap();
    (path, text)
}

#[derive(Clone, Copy)]
struct Exchange(&'static str, u16, &'static str);
const HEALTH: Exchange = Exchange("GET /health", 200, "");
const CREATE: Exchange = Exchange("POST /widgets", 201, r#"{"id":"w1","state":"created"}"#);
const DELETE: Exchange = Exchange("DELETE /widgets/w1", 204, "");

fn fixture(
    listener: TcpListener,
    exchanges: Vec<Exchange>,
    before_reply: impl Fn(usize) + Send + 'static,
) -> JoinHandle<bool> {
    listener.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        let mut widget_exists = false;
        for (index, Exchange(request, code, body)) in exchanges.into_iter().enumerate() {
            let mut stream = accept_request(&listener, request);
            match request {
                "POST /widgets" if code == 201 => {
                    assert!(!std::mem::replace(&mut widget_exists, true))
                }
                "DELETE /widgets/w1" if code == 204 => {
                    assert!(std::mem::replace(&mut widget_exists, false))
                }
                _ => (),
            }
            before_reply(index);
            write!(
                stream,
                "HTTP/1.1 {code} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        widget_exists
    })
}

fn accept_request(listener: &TcpListener, request: &str) -> TcpStream {
    let mut stream = accept(listener, request);
    read_request(&mut stream, request);
    stream
}

fn accept(listener: &TcpListener, request: &str) -> TcpStream {
    let start = Instant::now();
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e)
                if e.kind() == ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(10) =>
            {
                thread::sleep(Duration::from_millis(5))
            }
            Err(e) => panic!("waiting for {request}: {e}"),
        }
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    stream
}

fn read_request(stream: &mut TcpStream, request: &str) -> (BTreeMap<String, String>, Vec<u8>) {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut headers = BTreeMap::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), format!("{request} HTTP/1.1"));
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
    }
    let len = headers
        .get("content-length")
        .map_or(0, |len| len.parse().unwrap());
    let mut body = vec![0; len];
    reader.read_exact(&mut body).unwrap();
    (headers, body)
}

fn unreachable_before_replay(listener: TcpListener) {
    listener.set_nonblocking(true).unwrap();
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn publishes_exact_full_pass_and_replays_without_policy() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let draft = project.draft();
    let id = project.stage(&draft);
    assert!(!project.path(SUITE).exists());
    let execute =
        |url: &str| project.cli(&["execute", "--id", "widget-check", "--url", url, "--verbose"]);
    read_report(execute(&project.url), 3);
    let second = project.stage(&draft);
    let server = fixture(listener, [HEALTH, CREATE, DELETE].repeat(3), |_| {});
    let (path, report) = project.verify(&id, 0);
    for expected in [
        "Scenario health: pass",
        "Scenario widget: pass",
        "cleanup: Passed",
        "verify.",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    assert_eq!(
        fs::read_to_string(project.path(&format!("{SUITE}/suite.json"))).unwrap(),
        draft["files"]["suite.json"]["content"]
    );
    let sidecar_path = project.path(&format!("{SUITE}/verification.json"));
    let verification = fs::read(&sidecar_path).unwrap();
    let receipt: Value = serde_json::from_slice(&verification).unwrap();
    assert_eq!(receipt["revision"], 1);
    let policy = fs::read(project.path("fixture.json")).unwrap();
    let digest = ring::digest::digest(&ring::digest::SHA256, &policy)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(receipt["fixture_policy"], digest);
    assert!(report.contains(&digest));
    assert_eq!(
        receipt["reference"],
        path.parent()
            .and_then(Path::file_name)
            .unwrap()
            .to_str()
            .unwrap()
    );
    read_report(execute("http://127.0.0.1:1/"), 2);
    let (collision, _) = project.verify(&second, 3);
    assert_ne!(collision, path);
    assert_eq!(fs::read(&sidecar_path).unwrap(), verification);
    fs::remove_file(project.path("fixture.json")).unwrap();

    let (path, report) = read_report(project.cli(&["execute", "--all"]), 2);
    let exclusion = "excluded: HTTP suite requires --url";
    assert!(report.contains(exclusion), "{report}");
    let latest: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(latest["suites"][0]["status"], "excluded");
    assert_eq!(latest["suites"][0]["diagnostic"], exclusion);

    // widget-check sorts first and has its verified binding. It must not run.
    save_scenario(
        &project,
        &json!({"kind":"http","id":"z-direct","scenarios":[{
            "id":"z-direct","steps":[{"id":"read","method":"GET","path":"/","status":200}]
        }]}),
    );
    let before = project.cli(&["execute", "--all", "--url", &project.url]);
    assert!(
        before.stderr.is_empty(),
        "unexpected replay progress: {before:?}"
    );
    let (_, report) = read_report(before, 2);
    assert!(
        report.contains("z-direct: direct suite requires --origin"),
        "{report}"
    );

    let (_, report) = read_report(execute(&project.url), 0);
    assert!(report.contains("Scenario widget: pass"));
    assert!(!server.join().unwrap(), "fixture still has an owned widget");
    let mut tampered_receipt = receipt;
    tampered_receipt["fixture_policy"] = json!("0".repeat(64));
    fs::write(&sidecar_path, tampered_receipt.to_string()).unwrap();
    let (_, report) = read_report(execute(&project.url), 2);
    assert!(report.contains("invalid or mismatched suite verification"));
    fs::remove_file(sidecar_path).unwrap();
    let (_, report) = read_report(execute(&project.url), 2);
    assert!(report.contains("verification evidence required"));
}

#[test]
fn versioned_and_untyped_manifests_do_not_reach_replay_or_stage() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let project = Project::new(&listener);
    let path = project.path(&format!("{SUITE}/suite.json"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let draft = project.draft();
    let mut outer_version = draft.clone();
    change_manifest(&mut outer_version, |manifest| {
        manifest["version"] = json!(4)
    });
    let old = outer_version["files"]["suite.json"]["content"]
        .as_str()
        .unwrap();
    let mut nested_version = draft.clone();
    change_manifest(&mut nested_version, |manifest| {
        manifest["recipe"]["version"] = Value::Null
    });
    let nested = nested_version["files"]["suite.json"]["content"]
        .as_str()
        .unwrap();
    let old_recipe = serde_json::from_str::<Value>(old).unwrap()["recipe"].to_string();
    let old_command = r#"{"version":1,"id":"widget-check","scenarios":[{"id":"check",
        "replay":{"program":"fixture/check","args":[],"cwd":".","timeout_ms":1000}}]}"#;
    let mut recipe = serde_json::from_str::<Value>(old_command).unwrap();
    recipe.as_object_mut().unwrap().remove("version");
    let command_manifest =
        json!({"id":"widget-check","kind":"command","recipe":recipe}).to_string();
    let mut command_draft = draft.clone();
    command_draft["binding"] = json!({"kind":"command","profile":"managed"});
    command_draft["files"]["suite.json"]["content"] = json!(command_manifest);
    let old_browser = json!({"version":3,"id":"widget-check","kind":"browser",
    "origin":project.url,"fixture":"shop","fixture_check_path":"/state","scenarios":[
        {"id":"home","steps":[{"id":"open","action":"navigate","path":"/"}]}
    ]})
    .to_string();
    for (manifest, binding) in [
        (old, vec!["--url", &project.url]),
        (nested, vec!["--url", &project.url]),
        (&old_recipe, vec!["--url", &project.url]),
        (old_command, vec![]),
        (&command_manifest, vec![]),
        (
            &old_browser,
            vec!["--url", &project.url, "--fixture", "shop"],
        ),
    ] {
        fs::write(&path, manifest).unwrap();
        let mut args = vec!["execute", "--id", "widget-check"];
        args.extend(binding);
        let (_, report) = read_report(project.cli(&args), 2);
        assert!(
            report.contains("invalid or unsupported suite manifest"),
            "{report}"
        );
    }
    for draft in [&outer_version, &nested_version, &command_draft] {
        assert!(project.try_stage(draft).is_err());
    }

    let mut current = draft.clone();
    change_manifest(&mut current, |manifest| {
        manifest["id"] = json!("current");
        manifest["recipe"]["id"] = json!("current");
    });
    let current_path = project.path(".matato-testing/suites/current/suite.json");
    fs::create_dir_all(current_path.parent().unwrap()).unwrap();
    fs::write(
        &current_path,
        current["files"]["suite.json"]["content"].as_str().unwrap(),
    )
    .unwrap();
    for legacy in [old, nested, &command_manifest] {
        fs::write(&path, legacy).unwrap();
        let output = project.cli(&["describe", "--id", "widget-check"]);
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("malformed suite manifest"), "{error}");
        let output = project.cli(&["describe", "--id", "health"]);
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("Suite: current"));
    }
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

fn save_scenario(project: &Project, suite: &Value) -> PathBuf {
    let id = suite["id"].as_str().unwrap();
    let dir = project.path(&format!(".matato-testing/scenarios/{id}"));
    fs::create_dir_all(&dir).unwrap();
    let manifest = dir.join("suite.json");
    fs::write(&manifest, suite.to_string()).unwrap();
    manifest
}

#[test]
fn blocks_out_of_scope_or_unowned_writes_before_any_fixture_io() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let draft = project.draft();
    let original = project.stage(&draft);
    project.policy(
        json!({"url":"http://127.0.0.1:1/","get":["/health"],"resources":{"/widgets":"/id"}}),
    );
    let (_, report) = project.verify(&original, 2);
    assert!(report.contains("operator fixture policy"));
    project.policy(json!({"url":project.url,"get":["/health"],"resources":{"/widgets":"/id"}}));
    let mut missing = draft.clone();
    change_manifest(&mut missing, |m| {
        m["recipe"]["scenarios"][1]
            .as_object_mut()
            .unwrap()
            .remove("cleanup");
    });
    let (_, report) = project.verify(&project.stage(&missing), 2);
    assert!(report.contains("required cleanup"));
    let mut outside = draft.clone();
    change_manifest(&mut outside, |m| {
        m["recipe"]["scenarios"][0]["steps"][0]["path"] = json!("/other")
    });
    project.verify(&project.stage(&outside), 2);
    let mut query = draft.clone();
    change_manifest(&mut query, |m| {
        m["recipe"]["scenarios"][0]["steps"][0]["query"] = json!([["mode", "other"]]);
    });
    assert!(project.try_stage(&query).is_err());
    let mut auth_config = draft.clone();
    change_manifest(&mut auth_config, |m| {
        m["recipe"]["authentication"] = json!([])
    });
    assert!(project.try_stage(&auth_config).is_err());
    let mut auth_step = draft.clone();
    change_manifest(&mut auth_step, |m| {
        m["recipe"]["scenarios"][0]["steps"][0]["auth"] =
            json!({"method":"bearer","primitive":"user","primitive_id":"operator"});
    });
    assert!(project.try_stage(&auth_step).is_err());
    let mut socket = draft.clone();
    change_manifest(&mut socket, |m| {
        m["recipe"]["scenarios"][0]["steps"][0] = json!({"id":"connect","connection":"events",
            "websocket":{"action":"connect","path":"/events"}});
    });
    assert!(project.try_stage(&socket).is_err());
    let mut executable = draft;
    executable["files"]["not-run"] = json!({"content":"must not run", "executable":true});
    let (_, report) = project.verify(&project.stage(&executable), 2);
    assert!(report.contains("no candidate executables"));
    unreachable_before_replay(listener);
    assert!(!project.path(SUITE).exists());
}

#[test]
fn failed_assertion_keeps_feedback_and_allows_only_one_bounded_revision() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let draft = project.draft();
    let id = project.stage(&draft);
    let mut requests = vec![Exchange("GET /health", 503, ""), CREATE, DELETE];
    requests.extend([HEALTH, CREATE, DELETE]);
    let server = fixture(listener, requests, |_| {});
    let (first, report) = project.verify(&id, 1);
    assert!(report.contains("Scenario health: fail"));
    assert!(report.contains("Scenario widget: pass"));
    assert!(!project.path(SUITE).exists());
    let (_, report) = project.verify(&id, 2);
    assert!(report.contains("candidate already attempted"));
    let revise = |id| planning::revise(project.dir.path(), id);
    let revised = revise(&id).unwrap();
    assert!(revise(&id).is_err());
    assert!(revise(&revised).is_err());
    let revised_manifest = project.path(&format!("{DRAFTS}/{revised}/candidate/suite.json"));
    assert_eq!(
        fs::read_to_string(revised_manifest).unwrap(),
        draft["files"]["suite.json"]["content"]
    );
    fs::copy(project.path("fixture.json"), project.path("copy.json")).unwrap();
    let (wrong_policy, report) = project.verify_with_policy(&revised, "copy.json", 2);
    assert!(report.contains("operator fixture policy"));
    assert_ne!(wrong_policy, first);
    let (latest, _) = project.verify(&revised, 0);
    assert_ne!(first, latest);
    server.join().unwrap();
}

#[test]
fn failed_cleanup_keeps_diagnostics_and_never_publishes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let draft = project.draft();
    let id = project.stage(&draft);
    let server = fixture(
        listener,
        vec![HEALTH, CREATE, Exchange("DELETE /widgets/w1", 500, "")],
        |_| {},
    );
    let (_, report) = project.verify(&id, 2);
    assert!(report.contains("cleanup failed"), "{report}");
    assert!(!project.path(SUITE).exists());
    assert!(planning::revise(project.dir.path(), &id).is_err());
    assert!(
        server.join().unwrap(),
        "fixture should still have the widget"
    );
}

#[test]
fn stale_references_and_candidate_mutation_cannot_publish() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let input = project.path("fixture-note.txt");
    fs::write(&input, "initial state").unwrap();
    let mut draft = project.draft();
    draft["references"] = json!(["fixture-note.txt"]);
    let id = project.stage(&draft);
    fs::write(input, "changed state").unwrap();
    let (first, report) = project.verify(&id, 2);
    assert!(report.contains("covered inputs are invalid or changed"));
    let id = project.stage(&draft);
    let manifest = project.path(&format!("{DRAFTS}/{id}/candidate/suite.json"));
    let server = fixture(listener, vec![HEALTH, CREATE, DELETE], move |index| {
        if index == 0 {
            fs::write(&manifest, "changed while replaying").unwrap();
        }
    });
    let (latest, report) = project.verify(&id, 2);
    assert!(report.contains("Scenario widget: pass"), "{report}");
    assert!(report.contains("covered inputs are invalid or changed"));
    assert_ne!(first, latest);
    assert!(!project.path(SUITE).exists());
    server.join().unwrap();
}

#[test]
fn replaced_policy_during_replay_is_stale_even_with_identical_bytes() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let id = project.stage(&project.draft());
    let original = project.path("fixture.json");
    let replacement = project.path("replacement.json");
    fs::copy(&original, &replacement).unwrap();
    let server = fixture(listener, vec![HEALTH, CREATE, DELETE], move |index| {
        if index == 0 {
            fs::rename(&replacement, &original).unwrap();
        }
    });
    let (_, report) = project.verify(&id, 2);
    assert!(report.contains("Scenario widget: pass"), "{report}");
    assert!(report.contains("including fixture policy"));
    assert!(!project.path(SUITE).exists());
    server.join().unwrap();
}
