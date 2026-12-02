#![cfg(target_os = "linux")]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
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

fn latest_report(summary: &str, results: &Path) -> serde_json::Value {
    let path = summary
        .lines()
        .find_map(|line| line.strip_prefix("Report: "))
        .unwrap();
    let path = serde_json::from_str::<std::path::PathBuf>(path).unwrap();
    assert_eq!(path, results.join("latest.json"));
    assert_eq!(fs::read_dir(results).unwrap().count(), 1);
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn assert_carts_removed(url: &str) {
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
    commit_manifests(project.path());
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

    let results = project.path().join(".matato-testing/results");
    let mut previous_run = serde_json::Value::Null;
    for (fault, code, verdict, selector) in [
        ("0", 0, "pass", "order-flow"),
        ("1", 1, "fail", "order.accepted"),
    ] {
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
        let output = cli(&["execute", selector, "--url", &url]);
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        let progress = String::from_utf8_lossy(&output.stderr);
        assert!(
            progress.lines().any(|line| {
                line.starts_with("order-flow")
                    && line.contains("order.accepted")
                    && line.contains(&verdict.to_ascii_uppercase())
            }),
            "{progress}"
        );
        let report = latest_report(std::str::from_utf8(&output.stdout).unwrap(), &results);
        assert_ne!(report["run_id"], previous_run);
        previous_run = report["run_id"].clone();
        assert_eq!(report["selector"], selector);
        assert_eq!(report["status"], verdict);
        let suite = &report["suites"][0];
        assert_eq!(suite["scenarios"][0]["id"], "order.accepted");
        assert_eq!(suite["scenarios"][0]["status"], verdict);
        assert_eq!(
            suite["scenarios"].as_array().unwrap().len(),
            if code == 0 { 2 } else { 1 }
        );
        assert_eq!(suite["cleanup"], "passed");
        assert!(fixture.0.try_wait().unwrap().is_none());
        assert_carts_removed(&url);
    }
}

fn commit_manifests(project: &Path) {
    let git = |args: &[&str]| {
        success(
            Command::new("git")
                .current_dir(project)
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
}

fn save_progress_suite(project: &Path, id: &str, http: &TcpListener, scenarios: &[(&str, &str)]) {
    let manifest = project.join(format!(".matato-testing/suites/{id}/suite.json"));
    fs::create_dir_all(manifest.parent().unwrap()).unwrap();
    let scenarios: Vec<_> = scenarios
        .iter()
        .map(|(id, path)| serde_json::json!({
            "id": id, "description": "Check the endpoint.", "steps": [
                {"id": "read", "method": "GET", "path": path, "status": 200, "timeout_ms": 10000}
            ]
        }))
        .collect();
    fs::write(
        manifest,
        serde_json::json!({
            "version": 5, "kind": "http", "id": id, "scenarios": scenarios,
            "base_url": format!("http://{}", http.local_addr().unwrap())
        })
        .to_string(),
    )
    .unwrap();
}

fn receive_request(http: &TcpListener, path: &str) -> TcpStream {
    let (stream, _) = http.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with(&format!("GET {path} ")), "{line}");
    while line != "\r\n" {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
    }
    stream
}

fn respond(mut stream: TcpStream, status: &str) {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
}

#[test]
fn execute_reports_live_progress_in_completion_order() {
    let fast = TcpListener::bind("127.0.0.1:0").unwrap();
    let slow = TcpListener::bind("127.0.0.1:0").unwrap();
    let project = tempfile::tempdir().unwrap();
    save_progress_suite(
        project.path(),
        "order-flow",
        &fast,
        &[("order.first", "/first"), ("order.second", "/second")],
    );
    save_progress_suite(project.path(), "a-slow", &slow, &[("order.first", "/slow")]);
    commit_manifests(project.path());

    let (release_fast, gate_fast) = mpsc::channel();
    let (release_slow, gate_slow) = mpsc::channel();
    let fast_server = thread::spawn(move || {
        respond(receive_request(&fast, "/first"), "200 OK");
        let second = receive_request(&fast, "/second");
        gate_fast.recv_timeout(Duration::from_secs(5)).unwrap();
        respond(second, "500 Internal Server Error");
    });
    let slow_server = thread::spawn(move || {
        let stream = receive_request(&slow, "/slow");
        gate_slow.recv_timeout(Duration::from_secs(5)).unwrap();
        respond(stream, "200 OK");
    });
    let mut cli = Fixture(
        Command::new(env!("CARGO_BIN_EXE_matato-testing"))
            .current_dir(project.path())
            .args(["execute", "*", "--suite-mode", "parallel"])
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut progress = BufReader::new(cli.0.stderr.take().unwrap()).lines();
    let header = progress.next().unwrap().unwrap();
    assert_eq!(
        header.split_whitespace().collect::<Vec<_>>(),
        ["Suite", "Scenario", "Result", "Time"]
    );
    progress.next().unwrap().unwrap(); // Header separator.
    for (expected, release) in [
        (["order-flow", "order.first", "PASS"], Some(release_fast)),
        (["order-flow", "order.second", "FAIL"], Some(release_slow)),
        (["a-slow", "order.first", "PASS"], None),
    ] {
        let row = progress.next().unwrap().unwrap();
        assert_eq!(row.split_whitespace().take(3).collect::<Vec<_>>(), expected);
        assert!(row.ends_with(" ms"), "{row}");
        if let Some(release) = release {
            release.send(()).unwrap();
        }
    }
    fast_server.join().unwrap();
    slow_server.join().unwrap();
    let mut stdout = String::new();
    cli.0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut stdout)
        .unwrap();
    let status = cli.0.wait().unwrap();
    assert_eq!(status.code(), Some(1));
    assert!(stdout.find("a-slow").unwrap() < stdout.find("order-flow").unwrap());
    let report = latest_report(&stdout, &project.path().join(".matato-testing/results"));
    assert_eq!(report["status"], "fail");
    assert_eq!(report["suites"][0]["id"], "a-slow");
    assert_eq!(report["suites"][1]["id"], "order-flow");
}
