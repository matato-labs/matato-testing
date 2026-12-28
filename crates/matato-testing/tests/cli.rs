#![cfg(unix)]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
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
    assert_eq!(path, results.canonicalize().unwrap().join("latest.json"));
    assert_eq!(fs::read_dir(results).unwrap().count(), 1);
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(results).unwrap().permissions().mode() & 0o777,
        0o700
    );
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

#[cucumber::then("CLI replays the HTTP pilot and cleans up after an assertion failure")]
fn cli_replays_the_http_pilot_and_cleans_up_after_an_assertion_failure(world: &mut crate::World) {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/pilot");
    let target = tempfile::tempdir().unwrap();
    success(
        Command::new(env!("CARGO"))
            .current_dir(&source)
            .args(["build", "--locked", "--offline", "--target-dir"])
            .arg(target.path()),
    );

    let project = world.take::<tempfile::TempDir>();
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
    let conflict = cli(&[
        "execute",
        "--id",
        "order-flow",
        "--origin",
        "http://localhost:4001",
        "--local",
        "0123456789ab",
    ]);
    assert_eq!(conflict.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("--local cannot be combined"));
    let root_override = cli(&["describe", "--id", "order.payment-declined", "--root", root]);
    assert_eq!(root_override.status.code(), Some(3), "{root_override:?}");

    let description = cli(&["describe", "--id", "order.payment-declined"]);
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
        let output = cli(&["execute", "--id", selector, "--origin", &url]);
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

    assert_failed_pilot_run_map(project.path(), &results, previous_run.as_str().unwrap());
}

fn assert_failed_pilot_run_map(project: &Path, results: &Path, run_id: &str) {
    // The last run selected only order.accepted and failed. Do not reuse the
    // earlier passing verdict for the other branch. Rendering must be offline.
    let rendered = catalog_cli(project, &["report"]);
    assert!(rendered.status.success(), "{rendered:?}");
    let map = results.join("run-map.html");
    let html = fs::read_to_string(&map).unwrap();
    assert!(html.contains(run_id));
    assert!(html.contains("Failed · order.accepted"));
    assert!(html.contains("Not run · order.payment-declined"));
    assert!(html.contains("Failing step · checkout"));
    assert!(html.contains("HTTP POST"));
    assert!(html.contains("Expected status</dt>"));
    assert!(html.contains("Actual status</dt>"));
    assert!(html.contains("Path</dt><dd>masked"));
    assert!(html.contains("<details open>"));
    fs::remove_file(results.join("latest.json")).unwrap();
    let refreshed = catalog_cli(project, &["report"]);
    assert!(refreshed.status.success(), "{refreshed:?}");
    let refreshed = fs::read_to_string(map).unwrap();
    assert!(refreshed.contains("No saved run"));
    assert!(!refreshed.contains(run_id));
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

fn save_http_entry(project: &Path, layout: &str, id: &str, scenarios: &[(&str, &str)]) {
    let manifest = project.join(format!(".matato-testing/{layout}/{id}/suite.json"));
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
            "kind": "http", "id": id, "scenarios": scenarios
        })
        .to_string(),
    )
    .unwrap();
}

fn catalog_cli(project: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_matato-testing"))
        .current_dir(project)
        .args(args)
        .output()
        .unwrap()
}

#[cucumber::then("bare commands and invalid selectors leave the previous report untouched")]
fn bare_commands_and_invalid_selectors_leave_the_previous_report_untouched(
    world: &mut crate::World,
) {
    let project = world.take::<tempfile::TempDir>();
    let catalog = project.path().join(".matato-testing");
    let results = catalog.join("results");
    fs::create_dir_all(&results).unwrap();
    let report = results.join("latest.json");
    fs::write(&report, b"previous report").unwrap();
    // Any discovery would fail on this directory.
    fs::write(catalog.join("suites"), b"not a directory").unwrap();
    for name in ["describe", "execute"] {
        let output = catalog_cli(project.path(), &[name]);
        assert!(output.status.success(), "{output:?}");
        let usage = String::from_utf8_lossy(&output.stdout);
        assert!(usage.contains(name) && usage.contains("--all") && usage.contains("--id"));
    }
    for args in [
        &["execute", "order-flow"][..],
        &["execute", "--all", "--id", "health"],
        &["execute", "--id", "*"],
        &["execute", "--origin", "https://example.test"],
        &["describe", "--suites", "--scenarios"],
    ] {
        let output = catalog_cli(project.path(), args);
        assert_eq!(output.status.code(), Some(3), "{args:?}: {output:?}");
    }
    assert_eq!(fs::read(report).unwrap(), b"previous report");
}

#[cucumber::then("inventory lists saved scenarios and only named suites without bindings")]
fn inventory_lists_saved_scenarios_and_only_named_suites_without_bindings(
    world: &mut crate::World,
) {
    let project = world.take::<tempfile::TempDir>();
    let root = project.path();
    save_http_entry(root, "scenarios", "health", &[("health", "/health")]);
    let suite = root.join(".matato-testing/suites/web/suite.json");
    fs::create_dir_all(suite.parent().unwrap()).unwrap();
    let scenarios = ["web.view", "web.edit"].map(|id| {
        serde_json::json!({
            "id": id, "description": "Check the settings page.", "steps": [
                {"id":"open", "action":"navigate", "path":"/settings"},
                {"id":"check", "action":"assert_url", "path":"/settings"}
            ]
        })
    });
    fs::write(
        suite,
        serde_json::json!({"kind":"interactive_browser", "id":"web", "scenarios":scenarios})
            .to_string(),
    )
    .unwrap();
    let results = root.join(".matato-testing/results");
    fs::create_dir(&results).unwrap();
    let report = results.join("latest.json");
    fs::write(&report, b"previous report").unwrap();
    for (flags, ids) in [
        (&["--suites"][..], "web\n"),
        (&["--scenarios"], "health\nweb.view\nweb.edit\n"),
        (&["--all", "--scenarios"], "health\nweb.view\nweb.edit\n"),
        (&["--id", "web", "--scenarios"], "web.view\nweb.edit\n"),
        (&["--id", "web.edit", "--scenarios"], "web.edit\n"),
    ] {
        let args = [&["describe"][..], flags].concat();
        let output = catalog_cli(root, &args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), ids);
    }
    let output = catalog_cli(root, &["describe", "--all"]);
    assert!(output.status.success(), "{output:?}");
    let details = String::from_utf8(output.stdout).unwrap();
    assert!(details.contains("Check the endpoint."));
    assert!(details.contains("Check the settings page."));
    assert!(!details.contains("Saved browser origin"));
    assert_eq!(fs::read(report).unwrap(), b"previous report");
}

#[cucumber::then("a directory id wins over a matching scenario")]
fn a_directory_id_wins_over_a_matching_scenario(world: &mut crate::World) {
    let project = world.take::<tempfile::TempDir>();
    let root = project.path();
    save_http_entry(root, "suites", "checkout", &[("health", "/checkout")]);
    save_http_entry(root, "suites", "health", &[("ping", "/health")]);
    let output = catalog_cli(root, &["describe", "--id", "health", "--scenarios"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"ping\n");
}

#[cucumber::then("duplicate scenario ids remain visible but cannot select a scenario")]
fn duplicate_scenario_ids_remain_visible_but_cannot_select_a_scenario(world: &mut crate::World) {
    let project = world.take::<tempfile::TempDir>();
    let root = project.path();
    save_http_entry(root, "suites", "a", &[("ping", "/a")]);
    save_http_entry(root, "suites", "b", &[("ping", "/b")]);
    let list = catalog_cli(root, &["describe", "--scenarios"]);
    assert!(list.status.success(), "{list:?}");
    assert_eq!(list.stdout, b"ping\nping\n");
    let output = catalog_cli(root, &["describe", "--id", "ping"]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("ambiguous scenario ID"));
    assert!(!root.join(".matato-testing/results").exists());
}

fn receive_request(http: &TcpListener, path: &str) -> TcpStream {
    http.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let stream = loop {
        match http.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "no request received for {path}");
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("cannot receive request for {path}: {error}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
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

#[cucumber::given(expr = "a saved health check with {word} Git state")]
fn git_state(world: &mut crate::World, case: String) {
    world.put(case);
}

#[cucumber::when(expr = "the health endpoint returns {int}")]
fn replay_saved_suite(world: &mut crate::World, response: u16) {
    let case = world.take::<String>();
    let case = case.as_str();
    let status = match response {
        200 => "200 OK",
        500 => "500 Internal Server Error",
        _ => panic!("unsupported response"),
    };
    let directory = tempfile::tempdir().unwrap();
    let project = if case == "nested" {
        directory.path().join("nested")
    } else {
        directory.path().to_owned()
    };
    let http = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", http.local_addr().unwrap());
    save_http_entry(
        &project,
        "suites",
        "health-check",
        &[("health.ok", "/health")],
    );
    fs::write(
        directory.path().join(".gitignore"),
        "**/.matato-testing/results/\n",
    )
    .unwrap();
    if case == "unborn" {
        success(
            Command::new("git")
                .current_dir(&project)
                .args(["init", "-q"]),
        );
    } else if case != "plain" {
        commit_manifests(directory.path());
    }
    let git_path = tempfile::tempdir().unwrap();
    if case == "broken" {
        let git = git_path.path().join("git");
        fs::write(&git, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(git, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let cli = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_matato-testing"));
        command.current_dir(&project).args(args);
        if matches!(case, "missing" | "broken") {
            command.env("PATH", git_path.path());
        }
        command.output().unwrap()
    };
    let results = project.join(".matato-testing/results");
    let description = cli(&["describe", "--id", "health.ok"]);
    assert!(description.status.success(), "{case}: {description:?}");
    assert!(String::from_utf8_lossy(&description.stdout).contains("Check the endpoint."));
    assert!(!results.exists(), "describe created results for {case}");
    let revision = matches!(case, "committed" | "nested" | "disappears").then(|| {
        let output = success(
            Command::new("git")
                .current_dir(&project)
                .args(["rev-parse", "HEAD"]),
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    });
    let git_to_hide = (case == "disappears").then(|| project.join(".git"));
    let server = thread::spawn(move || {
        let stream = receive_request(&http, "/health");
        if let Some(git) = git_to_hide {
            fs::rename(&git, git.with_file_name("git-unavailable")).unwrap();
        }
        respond(stream, status);
    });
    let output = cli(&["execute", "--id", "health-check", "--origin", &origin]);
    server.join().unwrap();
    world.put((output, results, revision, directory));
    world.put(case.to_owned());
}

#[cucumber::then(expr = "the CLI exits with {int} and records the available revisions")]
fn saved_result(world: &mut crate::World, code: i32) {
    let case = world.take::<String>();
    let case = case.as_str();
    let (output, results, revision, directory) = world.take::<(
        Output,
        std::path::PathBuf,
        Option<String>,
        tempfile::TempDir,
    )>();
    assert_eq!(output.status.code(), Some(code), "{case}: {output:?}");
    let report = latest_report(std::str::from_utf8(&output.stdout).unwrap(), &results);
    let verdict = if code == 0 { "pass" } else { "fail" };
    assert_eq!(report["status"], verdict, "{case}");
    assert_eq!(
        report["suites"][0]["scenarios"][0]["status"], verdict,
        "{case}"
    );
    assert!(report["runner_error"].is_null(), "{case}: {report}");
    for key in ["start_revision", "end_revision"] {
        if let Some(revision) = revision
            .as_ref()
            .filter(|_| case != "disappears" || key == "start_revision")
        {
            assert_eq!(report[key]["commit"], *revision);
            assert!(report[key]["branch"].is_string(), "{case}: {report}");
            assert_eq!(report[key]["clean"], true, "{case}: {report}");
        } else {
            assert!(report[key].is_null(), "{case}: {report}");
        }
    }
    if case == "nested" {
        assert!(!directory.path().join(".matato-testing/results").exists());
    }
}

#[cucumber::then("latest snapshot keeps writes inside the project")]
fn latest_snapshot_keeps_writes_inside_the_project(world: &mut crate::World) {
    let parent = world.take::<tempfile::TempDir>();
    for linked_directory in [true, false] {
        let project = tempfile::tempdir_in(parent.path()).unwrap();
        let outside = tempfile::tempdir().unwrap();
        let marker = outside.path().join("marker");
        fs::write(&marker, b"untouched").unwrap();
        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", http.local_addr().unwrap());
        save_http_entry(
            project.path(),
            "suites",
            "health-check",
            &[("health.ok", "/health")],
        );
        let results = project.path().join(".matato-testing/results");
        if linked_directory {
            symlink(outside.path(), &results).unwrap();
        } else {
            fs::create_dir(&results).unwrap();
            fs::set_permissions(&results, fs::Permissions::from_mode(0o700)).unwrap();
            symlink(&marker, results.join("latest.json")).unwrap();
        }
        let server = thread::spawn(move || respond(receive_request(&http, "/health"), "200 OK"));
        let output = Command::new(env!("CARGO_BIN_EXE_matato-testing"))
            .current_dir(project.path())
            .args(["execute", "--id", "health-check", "--origin", &origin])
            .output()
            .unwrap();
        server.join().unwrap();
        assert_eq!(
            output.status.code(),
            Some(if linked_directory { 3 } else { 0 }),
            "{output:?}"
        );
        assert_eq!(fs::read(&marker).unwrap(), b"untouched");
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
        let summary = std::str::from_utf8(&output.stdout).unwrap();
        if linked_directory {
            assert!(summary.contains("Report error:"), "{summary}");
            assert!(!summary.contains("Report: "), "{summary}");
        } else {
            assert!(
                !fs::symlink_metadata(results.join("latest.json"))
                    .unwrap()
                    .is_symlink()
            );
            assert_eq!(latest_report(summary, &results)["status"], "pass");
        }
    }
}

#[cucumber::then("execute all blocks a suite whose manifest changes during replay")]
fn execute_all_blocks_a_suite_whose_manifest_changes_during_replay(world: &mut crate::World) {
    let http = world.take::<TcpListener>();
    let origin = format!("http://{}", http.local_addr().unwrap());
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    save_http_entry(root, "suites", "a-first", &[("first", "/first")]);
    save_http_entry(root, "suites", "z-last", &[("last", "/last")]);

    let project_root = root.to_path_buf();
    let server = thread::spawn(move || {
        let request = receive_request(&http, "/first");
        save_http_entry(&project_root, "suites", "z-last", &[("last", "/changed")]);
        respond(request, "200 OK");
        http
    });

    let output = catalog_cli(root, &["execute", "--all", "--origin", &origin]);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let report = latest_report(&stdout, &root.join(".matato-testing/results"));
    assert_eq!(report["suites"][0]["status"], "pass");
    assert_eq!(report["suites"][1]["status"], "blocked");
    assert_eq!(
        report["suites"][1]["diagnostic"],
        "suite manifest changed during execution"
    );
    let http = server.join().unwrap();
    http.set_nonblocking(true).unwrap();
    assert_eq!(
        http.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[cucumber::then("execute all reports live progress in catalog and declaration order")]
fn execute_all_reports_live_progress_in_catalog_and_declaration_order(world: &mut crate::World) {
    let http = world.take::<TcpListener>();
    let origin = format!("http://{}", http.local_addr().unwrap());
    let project = tempfile::tempdir().unwrap();
    save_http_entry(
        project.path(),
        "suites",
        "order-flow",
        &[("order.second", "/second"), ("order.first", "/first")],
    );
    save_http_entry(
        project.path(),
        "suites",
        "a-slow",
        &[("order.first", "/slow")],
    );
    let browser = project.path().join(".matato-testing/suites/z-browser");
    fs::create_dir_all(&browser).unwrap();
    fs::write(
        browser.join("suite.json"),
        serde_json::json!({
            "kind": "interactive_browser",
            "id": "z-browser",
            "origin": "http://localhost:8000",
            "scenarios": []
        })
        .to_string(),
    )
    .unwrap();
    commit_manifests(project.path());

    let (release, gate) = mpsc::channel();
    let server = thread::spawn(move || {
        respond(receive_request(&http, "/slow"), "200 OK");
        for (path, status) in [
            ("/second", "200 OK"),
            ("/first", "500 Internal Server Error"),
        ] {
            let stream = receive_request(&http, path);
            gate.recv_timeout(Duration::from_secs(5)).unwrap();
            respond(stream, status);
        }
    });
    let mut cli = Fixture(
        Command::new(env!("CARGO_BIN_EXE_matato-testing"))
            .current_dir(project.path())
            .args(["execute", "--all", "--origin", &origin])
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
    for (index, expected) in [
        ["a-slow", "order.first", "PASS"],
        ["order-flow", "order.second", "PASS"],
        ["order-flow", "order.first", "FAIL"],
    ]
    .into_iter()
    .enumerate()
    {
        let row = progress.next().unwrap().unwrap();
        assert_eq!(row.split_whitespace().take(3).collect::<Vec<_>>(), expected);
        assert!(row.ends_with(" ms"), "{row}");
        if index < 2 {
            release.send(()).unwrap();
        }
    }
    server.join().unwrap();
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
    assert_eq!(report["suites"][2]["id"], "z-browser");
    assert_eq!(report["suites"][2]["status"], "excluded");
    assert_eq!(report["selector"], "--all");
}
