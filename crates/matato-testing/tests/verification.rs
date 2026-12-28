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

#[cucumber::when("I stage and verify the widget suite")]
fn publish(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let draft = project.draft();
    let id = project.stage(&draft);
    let prematurely_published = project.path(SUITE).exists();
    let execute =
        |url: &str| project.cli(&["execute", "--id", "widget-check", "--url", url, "--verbose"]);
    read_report(execute(&project.url), 3);
    let second = project.stage(&draft);
    let server = fixture(listener, [HEALTH, CREATE, DELETE].repeat(3), |_| {});
    let (path, report) = project.verify(&id, 0);
    world.put((project, second, server));
    world.put((draft, prematurely_published, path, report));
}
#[cucumber::then("the exact manifest is published with the verification receipt")]
fn publication(world: &mut crate::World) {
    let (draft, prematurely_published, path, report) =
        world.take::<(Value, bool, PathBuf, String)>();
    let (project, second, server) = world.take::<(Project, String, JoinHandle<bool>)>();
    assert!(!prematurely_published);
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
    world.put((server, receipt));
    world.put((path, verification));
    world.put((project, second));
}
#[cucumber::when("I verify a competing draft and replay all suites without bindings")]
fn competing_draft(world: &mut crate::World) {
    let (project, second) = world.take::<(Project, String)>();
    let execute =
        |url: &str| project.cli(&["execute", "--id", "widget-check", "--url", url, "--verbose"]);
    read_report(execute("http://127.0.0.1:1/"), 2);
    let (collision, _) = project.verify(&second, 3);

    fs::remove_file(project.path("fixture.json")).unwrap();

    let (path, report) = read_report(project.cli(&["execute", "--all"]), 2);
    world.put((project, collision, path, report));
}
#[cucumber::then("the receipt is unchanged and the HTTP suite is excluded")]
fn collision(world: &mut crate::World) {
    let (project, collision, path, report) = world.take::<(Project, PathBuf, PathBuf, String)>();
    let (initial, verification) = world.take::<(PathBuf, Vec<u8>)>();
    assert_ne!(collision, initial);
    assert_eq!(
        fs::read(project.path(&format!("{SUITE}/verification.json"))).unwrap(),
        verification
    );
    let exclusion = "excluded: HTTP suite requires --url";
    assert!(report.contains(exclusion), "{report}");
    let latest: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(latest["suites"][0]["status"], "excluded");
    assert_eq!(latest["suites"][0]["diagnostic"], exclusion);

    world.put(project);
}
#[cucumber::when("I add a direct suite without supplying its origin")]
fn direct_without_origin(world: &mut crate::World) {
    let project = world.take::<Project>();
    // widget-check sorts first and has its verified binding. It must not run.
    save_scenario(
        &project,
        &json!({"kind":"http","id":"z-direct","scenarios":[{
            "id":"z-direct","steps":[{"id":"read","method":"GET","path":"/","status":200}]
        }]}),
    );
    let before = project.cli(&["execute", "--all", "--url", &project.url]);
    world.put((project, before));
}
#[cucumber::then("replay stops before running either suite")]
fn blocked_replay(world: &mut crate::World) {
    let (project, before) = world.take::<(Project, Output)>();
    assert!(
        before.stderr.is_empty(),
        "unexpected replay progress: {before:?}"
    );
    let (_, report) = read_report(before, 2);
    assert!(
        report.contains("z-direct: direct suite requires --origin"),
        "{report}"
    );

    world.put(project);
}
#[cucumber::when("I replay the widget suite with valid, altered and missing receipts")]
fn replay_receipts(world: &mut crate::World) {
    let project = world.take::<Project>();
    let (server, receipt) = world.take::<(JoinHandle<bool>, Value)>();
    let sidecar_path = project.path(&format!("{SUITE}/verification.json"));
    let execute =
        |url: &str| project.cli(&["execute", "--id", "widget-check", "--url", url, "--verbose"]);
    let (_, report) = read_report(execute(&project.url), 0);
    let mut tampered_receipt = receipt;
    tampered_receipt["fixture_policy"] = json!("0".repeat(64));
    fs::write(&sidecar_path, tampered_receipt.to_string()).unwrap();
    let (_, tampered) = read_report(execute(&project.url), 2);
    fs::remove_file(sidecar_path).unwrap();
    let (_, missing) = read_report(execute(&project.url), 2);
    world.put((report, server, tampered, missing));
}

#[cucumber::then(
    "the published suite passes and rejects tampered or missing verification evidence"
)]
fn check_publish(world: &mut crate::World) {
    let (report, server, tampered, missing) =
        world.take::<(String, JoinHandle<bool>, String, String)>();
    assert!(report.contains("Scenario widget: pass"));
    assert!(!server.join().unwrap(), "fixture still has an owned widget");
    assert!(tampered.contains("invalid or mismatched suite verification"));
    assert!(missing.contains("verification evidence required"));
}

#[cucumber::when(expr = "I replay a {word} manifest and inspect versioned drafts")]
fn legacy_manifest(world: &mut crate::World, kind: String) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let mut draft = project.draft();
    let mut args = vec!["execute", "--id", "widget-check", "--url", &project.url];
    let versioned = match kind.as_str() {
        "versioned" => {
            change_manifest(&mut draft, |m| m["version"] = json!(4));
            true
        }
        "nested-version" => {
            change_manifest(&mut draft, |m| m["recipe"]["version"] = Value::Null);
            true
        }
        "untyped" => {
            change_manifest(&mut draft, |m| *m = m["recipe"].take());
            false
        }
        "legacy-browser" => {
            args.extend(["--fixture", "shop"]);
            change_manifest(&mut draft, |m| {
                *m = json!({"version":3,"id":"widget-check","kind":"browser",
                "origin":project.url,"fixture":"shop","fixture_check_path":"/state","scenarios":[
                {"id":"home","steps":[{"id":"open","action":"navigate","path":"/"}]}
                ]})
            });
            false
        }
        _ => panic!("unknown manifest"),
    };
    fs::create_dir_all(project.path(SUITE)).unwrap();
    fs::write(
        project.path(&format!("{SUITE}/suite.json")),
        draft["files"]["suite.json"]["content"].as_str().unwrap(),
    )
    .unwrap();
    let output = project.cli(&args);
    if versioned {
        let staged = project.try_stage(&draft);
        let mut current = project.draft();
        change_manifest(&mut current, |m| {
            m["id"] = json!("current");
            m["recipe"]["id"] = json!("current");
        });
        let dir = project.path(".matato-testing/suites/current");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("suite.json"),
            current["files"]["suite.json"]["content"].as_str().unwrap(),
        )
        .unwrap();
        world.put((
            staged,
            project.cli(&["describe", "--id", "widget-check"]),
            project.cli(&["describe", "--id", "health"]),
        ));
    }
    world.put((project, listener, output));
}

#[cucumber::then(expr = "the {word} manifest is rejected before fixture IO")]
fn check_legacy_manifest(world: &mut crate::World, kind: String) {
    let (_project, listener, output) = world.take::<(Project, TcpListener, Output)>();
    let (_, report) = read_report(output, 2);
    assert!(
        report.contains("invalid or unsupported suite manifest"),
        "{report}"
    );
    if matches!(kind.as_str(), "versioned" | "nested-version") {
        let (staged, output, current) =
            world.take::<(Result<String, &'static str>, Output, Output)>();
        assert!(staged.is_err());
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("malformed suite manifest"), "{error}");
        assert!(current.status.success(), "{current:?}");
        assert!(String::from_utf8_lossy(&current.stdout).contains("Suite: current"));
    }
    unreachable_before_replay(listener);
}

fn save_scenario(project: &Project, suite: &Value) -> PathBuf {
    let id = suite["id"].as_str().unwrap();
    let dir = project.path(&format!(".matato-testing/scenarios/{id}"));
    fs::create_dir_all(&dir).unwrap();
    let manifest = dir.join("suite.json");
    fs::write(&manifest, suite.to_string()).unwrap();
    manifest
}

#[cucumber::when(expr = "I submit a draft with {word}")]
fn submit_draft(world: &mut crate::World, defect: String) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let mut draft = project.draft();
    match defect.as_str() {
        "policy-mismatch" => (),
        "missing-cleanup" => change_manifest(&mut draft, |m| {
            m["recipe"]["scenarios"][1]
                .as_object_mut()
                .unwrap()
                .remove("cleanup");
        }),
        "outside-path" => change_manifest(&mut draft, |m| {
            m["recipe"]["scenarios"][0]["steps"][0]["path"] = json!("/other")
        }),
        "query" => change_manifest(&mut draft, |m| {
            m["recipe"]["scenarios"][0]["steps"][0]["query"] = json!([["mode", "other"]])
        }),
        "auth-config" => change_manifest(&mut draft, |m| m["recipe"]["authentication"] = json!([])),
        "auth-step" => change_manifest(&mut draft, |m| {
            m["recipe"]["scenarios"][0]["steps"][0]["auth"] =
                json!({"method":"bearer","primitive":"user","primitive_id":"operator"})
        }),
        "socket" => change_manifest(
            &mut draft,
            |m| m["recipe"]["scenarios"][0]["steps"][0] = json!({"id":"connect","connection":"events","websocket":{"action":"connect","path":"/events"}}),
        ),
        "executable" => {
            draft["files"]["not-run"] = json!({"content":"must not run","executable":true})
        }
        _ => panic!("unknown defect"),
    }
    let staged = project.try_stage(&draft);
    if defect == "policy-mismatch" {
        project.policy(
            json!({"url":"http://127.0.0.1:1/","get":["/health"],"resources":{"/widgets":"/id"}}),
        );
    }
    let result = staged.map(|id| project.verify(&id, 2).1);
    world.put((project, listener, defect, result));
}

#[cucumber::then(expr = "{word} rejects the draft without publication or fixture IO")]
fn check_submission(world: &mut crate::World, phase: String) {
    let (project, listener, defect, result) =
        world.take::<(Project, TcpListener, String, Result<String, &'static str>)>();
    match phase.as_str() {
        "staging" => assert!(result.is_err()),
        "verification" => {
            let report = result.unwrap();
            match defect.as_str() {
                "policy-mismatch" => assert!(report.contains("operator fixture policy")),
                "missing-cleanup" => assert!(report.contains("required cleanup")),
                "executable" => assert!(report.contains("no candidate executables")),
                "outside-path" => (),
                _ => panic!("unknown verification defect"),
            }
        }
        _ => panic!("unknown phase"),
    }
    unreachable_before_replay(listener);
    assert!(!project.path(SUITE).exists());
}

#[cucumber::when("I verify a draft against a failing health check")]
fn revise_candidate(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let draft = project.draft();
    let id = project.stage(&draft);
    let mut requests = vec![Exchange("GET /health", 503, ""), CREATE, DELETE];
    requests.extend([HEALTH, CREATE, DELETE]);
    let server = fixture(listener, requests, |_| {});
    let (first, report) = project.verify(&id, 1);
    world.put((draft, server, first));
    world.put((project, id, report));
}
#[cucumber::then("the report preserves feedback without publication")]
fn failed_health(world: &mut crate::World) {
    let (project, id, report) = world.take::<(Project, String, String)>();
    assert!(report.contains("Scenario health: fail"));
    assert!(report.contains("Scenario widget: pass"));
    assert!(!project.path(SUITE).exists());
    world.put((project, id));
}
#[cucumber::when("I retry the candidate and verify a revision")]
fn verify_revision(world: &mut crate::World) {
    let (project, id) = world.take::<(Project, String)>();
    let (_, retry) = project.verify(&id, 2);
    let revise = |id| planning::revise(project.dir.path(), id);
    let revised = revise(&id).unwrap();
    let original_retry = revise(&id).is_err();
    let revised_retry = revise(&revised).is_err();
    let revised_manifest = project.path(&format!("{DRAFTS}/{revised}/candidate/suite.json"));
    world.put((retry, fs::read_to_string(revised_manifest).unwrap()));
    fs::copy(project.path("fixture.json"), project.path("copy.json")).unwrap();
    let (wrong_policy, report) = project.verify_with_policy(&revised, "copy.json", 2);
    let (latest, _) = project.verify(&revised, 0);
    world.put((report, wrong_policy, latest, original_retry, revised_retry));
}

#[cucumber::then("the retry is refused and the revision preserves the manifest")]
fn check_revision(world: &mut crate::World) {
    let (retry, manifest) = world.take::<(String, String)>();
    assert!(retry.contains("candidate already attempted"));
    let (draft, server, first) = world.take::<(Value, JoinHandle<bool>, PathBuf)>();
    assert_eq!(manifest, draft["files"]["suite.json"]["content"]);
    world.put((server, first));
}

#[cucumber::then("the revised run has a distinct report and only one revision is allowed")]
fn check_revise_candidate(world: &mut crate::World) {
    let (server, first) = world.take::<(JoinHandle<bool>, PathBuf)>();
    let (report, wrong_policy, latest, original_retry, revised_retry) =
        world.take::<(String, PathBuf, PathBuf, bool, bool)>();
    assert!(report.contains("operator fixture policy"));
    assert_ne!(wrong_policy, first);
    assert!(original_retry && revised_retry);
    assert_ne!(first, latest);
    server.join().unwrap();
}

#[cucumber::when("the fixture fails to delete the widget during verification")]
fn cleanup_failure(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let draft = project.draft();
    let id = project.stage(&draft);
    let server = fixture(
        listener,
        vec![HEALTH, CREATE, Exchange("DELETE /widgets/w1", 500, "")],
        |_| {},
    );
    let (_, report) = project.verify(&id, 2);
    let revision = planning::revise(project.dir.path(), &id);
    world.put((project, report, server, revision));
}

#[cucumber::then("cleanup diagnostics remain and publication and revision are blocked")]
fn check_cleanup_failure(world: &mut crate::World) {
    let (project, report, server, revision) = world.take::<(
        Project,
        String,
        JoinHandle<bool>,
        Result<String, &'static str>,
    )>();
    assert!(report.contains("cleanup failed"), "{report}");
    assert!(!project.path(SUITE).exists());
    assert!(revision.is_err());
    assert!(
        server.join().unwrap(),
        "fixture should still have the widget"
    );
}

#[cucumber::when(
    "a reference changes before verification and a restaged manifest changes during replay"
)]
fn stale_inputs(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let input = project.path("fixture-note.txt");
    fs::write(&input, "initial state").unwrap();
    let mut draft = project.draft();
    draft["references"] = json!(["fixture-note.txt"]);
    let id = project.stage(&draft);
    fs::write(input, "changed state").unwrap();
    let (first, stale) = project.verify(&id, 2);
    let id = project.stage(&draft);
    let manifest = project.path(&format!("{DRAFTS}/{id}/candidate/suite.json"));
    let server = fixture(listener, vec![HEALTH, CREATE, DELETE], move |index| {
        if index == 0 {
            fs::write(&manifest, "changed while replaying").unwrap();
        }
    });
    let (latest, report) = project.verify(&id, 2);
    world.put((project, server, first, latest, report, stale));
}

#[cucumber::then(
    "both stale inputs have separate reports and the passing replay stays unpublished"
)]
fn check_stale_inputs(world: &mut crate::World) {
    let (project, server, first, latest, report, stale) =
        world.take::<(Project, JoinHandle<bool>, PathBuf, PathBuf, String, String)>();
    assert!(report.contains("Scenario widget: pass"), "{report}");
    assert!(report.contains("covered inputs are invalid or changed"));
    assert!(stale.contains("covered inputs are invalid or changed"));
    assert_ne!(first, latest);
    assert!(!project.path(SUITE).exists());
    server.join().unwrap();
}

#[cucumber::when("an identical copy replaces the policy during verification")]
fn replace_policy(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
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
    world.put((project, server, report));
}

#[cucumber::then("the passing widget replay reports a stale policy and stays unpublished")]
fn check_replace_policy(world: &mut crate::World) {
    let (project, server, report) = world.take::<(Project, JoinHandle<bool>, String)>();
    assert!(report.contains("Scenario widget: pass"), "{report}");
    assert!(report.contains("including fixture policy"));
    assert!(!project.path(SUITE).exists());
    server.join().unwrap();
}
