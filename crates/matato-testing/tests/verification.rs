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
#[path = "verification/command.rs"]
mod command;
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
        let manifest = json!({"version":4,"id":"widget-check","kind":"http","recipe":{
            "version":2,"id":"widget-check","scenarios":[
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
    let execute = |url: &str| project.cli(&["execute", "widget-check", "--url", url, "--verbose"]);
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
fn retired_manifests_do_not_reach_replay_or_stage() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let project = Project::new(&listener);
    let path = project.path(&format!("{SUITE}/suite.json"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut draft = project.draft();
    change_manifest(&mut draft, |manifest| manifest["version"] = json!(3));
    let old = draft["files"]["suite.json"]["content"].as_str().unwrap();
    let old_recipe = serde_json::from_str::<Value>(old).unwrap()["recipe"].to_string();
    let old_command = r#"{"version":1,"id":"widget-check","scenarios":[{"id":"check",
        "replay":{"program":"fixture/check","args":[],"cwd":".","timeout_ms":1000}}]}"#;
    let old_browser = json!({"version":3,"id":"widget-check","kind":"browser",
    "origin":project.url,"fixture":"shop","fixture_check_path":"/state","scenarios":[
        {"id":"home","steps":[{"id":"open","action":"navigate","path":"/"}]}
    ]})
    .to_string();
    for (manifest, binding) in [
        (old, vec!["--url", &project.url]),
        (&old_recipe, vec!["--url", &project.url]),
        (old_command, vec!["--profile", "managed"]),
        (
            &old_browser,
            vec!["--url", &project.url, "--fixture", "shop"],
        ),
    ] {
        fs::write(&path, manifest).unwrap();
        let mut args = vec!["execute", "widget-check"];
        args.extend(binding);
        let (_, report) = read_report(project.cli(&args), 2);
        assert!(
            report.contains("invalid or unsupported suite manifest"),
            "{report}"
        );
    }
    assert!(project.try_stage(&draft).is_err());
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[test]
fn a_single_http_config_publishes_json_and_polls_for_the_job_result() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let project = Project::new(&listener);
    fs::remove_file(project.path("fixture.json")).unwrap();
    let suite = json!({"version":5,"kind":"http","id":"publish-and-poll","base_url":project.url,
    "authentication":[
        {"primitive":"user","primitive_id":"operator","source":{"type":"endpoint","request":{
            "method":"POST","path":"/login","status":201,
            "headers":[["X-Login-Key",{"env":"MATATO_JOB_KEY"}]],
            "body":{"credentials":[{"env":"MATATO_JOB_PASSWORD"}]}
        },"token_pointer":"/auth/token"}},
        {"primitive":"client","primitive_id":"operator","source":{"type":"env","var":"MATATO_JOB_READER"}}
    ],
    "scenarios":[{"id":"publish-and-poll","description":"A job returns its original value.","steps":[
        {"id":"publish","method":"POST","path":"/publish","query":[["tag","one"],["tag","two"]],
            "auth":{"method":"bearer","primitive":"user","primitive_id":"operator"},"body":{"value":"widget"},
            "status":202,"capture":{"name":"job","pointer":"/id"}},
        {"id":"poll","method":"POST","url":format!("{}poll?view=full",project.url),
            "auth":{"method":"bearer","primitive":"client","primitive_id":"operator"},
            "body":{"job_id":null},"body_captures":{"/job_id":"job"},"status":200,
            "expect_body":{"state":"done","result":"widget","updated_at":"{{string}}"},
            "poll":{"timeout_ms":2000,"interval_ms":25}},
        {"id":"options","method":"OPTIONS","path":"/jobs/{job}","status":204}
    ]}]});
    let manifest = save_scenario(&project, &suite);
    let review = project.cli(&["describe", "publish-and-poll"]);
    assert!(review.status.success(), "{review:?}");
    assert!(String::from_utf8_lossy(&review.stdout).contains("A job returns its original value."));
    let server = thread::spawn(move || {
        for (request, expected, status, response) in [
            (
                "POST /login",
                Some(json!({"credentials":["job-password-\"\\&+✓"]})),
                201,
                r#"{"auth":{"token":"job-writer-token"}}"#,
            ),
            (
                "POST /publish?tag=one&tag=two",
                Some(json!({"value":"widget"})),
                202,
                r#"{"id":42}"#,
            ),
            (
                "POST /poll?view=full",
                Some(json!({"job_id":42})),
                200,
                r#"{"state":"pending"}"#,
            ),
            (
                "POST /poll?view=full",
                Some(json!({"job_id":42})),
                200,
                r#"{"state":"done","result":"widget","updated_at":"2026-03-19T10:15:00Z"}"#,
            ),
            ("OPTIONS /jobs/42", None, 204, ""),
        ] {
            let mut stream = accept(&listener, request);
            let (headers, body) = read_request(&mut stream, request);
            if let Some(expected) = expected {
                assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
                assert_eq!(headers["content-type"], "application/json");
            } else {
                assert!(body.is_empty());
            }
            let authorization = headers.get("authorization").map(String::as_str);
            match request {
                "POST /login" => {
                    assert_eq!(authorization, None);
                    assert_eq!(headers["x-login-key"], "job-login-key");
                }
                "POST /publish?tag=one&tag=two" => {
                    assert_eq!(authorization, Some("Bearer job-writer-token"))
                }
                "POST /poll?view=full" => {
                    assert_eq!(authorization, Some("Bearer job-reader-token"))
                }
                _ => assert_eq!(authorization, None),
            }
            write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
        }
    });
    let output = project
        .cli_command(&["execute", "*", "--verbose"])
        .env("MATATO_JOB_PASSWORD", "job-password-\"\\&+✓")
        .env("MATATO_JOB_KEY", "job-login-key")
        .env("MATATO_JOB_READER", "job-reader-token")
        .output()
        .unwrap();
    let progress = String::from_utf8_lossy(&output.stderr).into_owned();
    let (path, report) = read_report(output, 0);
    assert!(report.contains("Scenario publish-and-poll: pass"));
    assert!(report.contains("Authentication publish-and-poll/user/operator (setup): pass"));
    let snapshot = fs::read_to_string(path).unwrap();
    for secret in [
        "job-password",
        "job-login-key",
        "job-writer-token",
        "job-reader-token",
    ] {
        assert!(
            !report.contains(secret) && !progress.contains(secret) && !snapshot.contains(secret)
        );
    }
    assert_eq!(fs::read_to_string(manifest).unwrap(), suite.to_string());
    server.join().unwrap();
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
fn parallel_suites_overlap_and_check_every_http_iteration() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    other.set_nonblocking(true).unwrap();
    let project = Project::new(&listener);
    save_scenario(
        &project,
        &json!({
            "version":5,"kind":"http","id":"a-repeat","base_url":project.url,
            "authentication":[{"primitive":"user","primitive_id":"operator","source":{"type":"env","var":"MATATO_TEST_LEFT"}}],
            "scenarios":[{"id":"a-repeat","steps":[
                {"id":"read","method":"GET","path":"/jobs","status":200,"repeat":{"count":3,"mode":"parallel"},
                    "auth":{"method":"bearer","primitive":"user","primitive_id":"operator"},
                    "expect_body":{"jobs":[{"state":"done","updated_at":"{{string}}"}]}},
                {"id":"after","method":"GET","path":"/after","status":200}
            ]}]
        }),
    );
    save_scenario(
        &project,
        &json!({
            "version":5,"kind":"http","id":"b-ready","base_url":format!("http://{}", other.local_addr().unwrap()),
            "authentication":[{"primitive":"user","primitive_id":"operator","source":{"type":"env","var":"MATATO_TEST_RIGHT"}}],
            "scenarios":[{"id":"b-ready","steps":[{"id":"ready","method":"GET","path":"/ready","status":204,
                "auth":{"method":"bearer","primitive":"user","primitive_id":"operator"}}]}]
        }),
    );
    let server = thread::spawn(move || {
        let streams: Vec<_> = (0..3)
            .map(|_| {
                let mut stream = accept(&listener, "GET /jobs");
                let (headers, _) = read_request(&mut stream, "GET /jobs");
                assert_eq!(headers["authorization"], "Bearer left-token");
                stream
            })
            .collect();
        let mut ready = accept(&other, "GET /ready");
        let (headers, _) = read_request(&mut ready, "GET /ready");
        assert_eq!(headers["authorization"], "Bearer right-token");
        ready
            .write_all(b"HTTP/1.1 204 Fixture\r\nConnection: close\r\n\r\n")
            .unwrap();
        for (mut stream, body) in streams.into_iter().zip([
            r#"{"jobs":[{"state":"done","updated_at":"t1"}]}"#,
            r#"{"jobs":[{"state":"done","updated_at":42}]}"#,
            r#"{"jobs":[{"state":"done","updated_at":"t2"}]}"#,
        ]) {
            write!(
                stream,
                "HTTP/1.1 200 Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        listener
    });
    let (path, report) = read_report(
        project
            .cli_command(&["execute", "*", "--suite-mode", "parallel", "--verbose"])
            .env("MATATO_TEST_LEFT", "left-token")
            .env("MATATO_TEST_RIGHT", "right-token")
            .output()
            .unwrap(),
        1,
    );
    let latest: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(latest["suites"][0]["id"], "a-repeat");
    assert_eq!(latest["suites"][0]["scenarios"][0]["failing_step"], "read");
    assert_eq!(latest["suites"][1]["scenarios"][0]["status"], "pass");
    assert_eq!(
        report
            .matches("Step a-repeat/a-repeat/read [iteration ")
            .count(),
        3
    );
    assert_eq!(report.matches("(replay): fail").count(), 1);
    assert!(report.contains("Step a-repeat/a-repeat/after (replay): not_run"));
    unreachable_before_replay(server.join().unwrap());
}

#[test]
fn sequential_suites_and_iterations_wait_for_each_response() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    for (id, step) in [
        (
            "a-check",
            json!({"id":"read","method":"GET","path":"/check","status":200,"expect_body":null,
            "repeat":{"count":2}}),
        ),
        (
            "b-finish",
            json!({"id":"finish","method":"GET","path":"/finish","status":204}),
        ),
    ] {
        save_scenario(
            &project,
            &json!({"version":5,"kind":"http","id":id,"base_url":project.url,
            "scenarios":[{"id":id,"steps":[step]}]}),
        );
    }
    let probe = listener.try_clone().unwrap();
    let server = fixture(
        listener,
        vec![
            Exchange("GET /check", 200, "null"),
            Exchange("GET /check", 200, "null"),
            Exchange("GET /finish", 204, ""),
        ],
        move |index| {
            if index == 0 {
                thread::sleep(Duration::from_millis(100));
                assert_eq!(probe.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
            }
        },
    );
    let (_, report) = read_report(
        project.cli(&["execute", "*", "--suite-mode", "sequential", "--verbose"]),
        0,
    );
    assert!(report.contains("Step a-check/a-check/read [iteration 2] (replay): pass"));
    server.join().unwrap();
}

#[test]
fn invalid_scenario_layout_or_repeat_does_not_send_requests() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let mut suite = json!({"version":5,"kind":"http","id":"work","base_url":project.url,
        "scenarios":[{"id":"wrong","steps":[{"id":"read","method":"GET","path":"/work","status":200}]}]});
    let path = save_scenario(&project, &suite);
    let (_, report) = read_report(project.cli(&["execute", "work"]), 2);
    assert!(report.contains("invalid or unsupported suite manifest"));
    suite["scenarios"][0]["id"] = json!("work");
    suite["scenarios"][0]["steps"][0]["repeat"] = json!({"count":101,"mode":"parallel"});
    save_scenario(&project, &suite);
    read_report(project.cli(&["execute", "work"]), 2);
    unreachable_before_replay(listener);
    assert_eq!(fs::read_to_string(path).unwrap(), suite.to_string());
}

#[test]
fn an_unmet_poll_fails_at_the_deadline_without_running_later_steps() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = Project::new(&listener);
    let suite = json!({"version":5,"kind":"http","id":"widget-check","base_url":project.url,
    "scenarios":[{"id":"work","steps":[
        {"id":"wait","method":"GET","path":"/jobs/current","status":200,"text":"done",
            "poll":{"timeout_ms":400,"interval_ms":400}},
        {"id":"next","method":"POST","path":"/next","status":204}
    ]}]});
    fs::create_dir_all(project.path(SUITE)).unwrap();
    fs::write(
        project.path(&format!("{SUITE}/suite.json")),
        suite.to_string(),
    )
    .unwrap();
    let server = fixture(
        listener.try_clone().unwrap(),
        vec![Exchange("GET /jobs/current", 200, "pending")],
        |_| {},
    );
    let (_, report) = read_report(project.cli(&["execute", "widget-check", "--verbose"]), 1);
    assert!(report.contains("Scenario work: fail"));
    assert!(report.contains("Step widget-check/work/next (replay): not_run"));
    server.join().unwrap();
    unreachable_before_replay(listener);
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
            "websocket":{"action":"connect","url":format!("ws://{}/events",listener.local_addr().unwrap())}});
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
