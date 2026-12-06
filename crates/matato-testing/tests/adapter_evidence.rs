#![cfg(target_os = "linux")]

use matato_testing::{
    contract::{Cleanup, CommandSpec, RuntimeProfile, Scenario, Status, http::HttpSuite},
    evidence::{Diagnostic, Evidence, SafeLabel, SafeValue, StepStatus, SuiteOutcome},
    http_replay, replay,
    report::{RunSummary, SuiteRow, terminal_run},
    runtime::Runtime,
};
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::{Duration, Instant},
};

const ID: &str = "00000000000000000000000000000001";

fn render(evidence: &Evidence, outcome: SuiteOutcome) -> String {
    terminal_run(
        &RunSummary {
            run_id: SafeLabel::id(ID),
            selector: SafeLabel::id("checkout"),
            verdict: Status::Blocked,
            elapsed: Duration::ZERO,
            start_revision: None,
            end_revision: None,
            suites: vec![SuiteRow {
                id: SafeLabel::id("checkout"),
                binding: None,
                verdict: Some(Status::Blocked),
                elapsed: Some(Duration::ZERO),
                diagnostic: outcome.diagnostic,
                cleanup: outcome.cleanup,
                scenarios: outcome.scenarios,
            }],
            diagnostic: None,
            runner_error: None,
        },
        Some(evidence),
    )
}

#[test]
fn command_capture_preserves_verified_verdicts_and_distinguishes_process_errors() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("cwd-marker"), "").unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let recipe = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/replay/recipe.sh");
    let mut results = Vec::new();
    for (mode, status) in [
        ("noisy", StepStatus::Pass),
        ("limit", StepStatus::Pass),
        ("fail", StepStatus::Fail),
        ("blocked", StepStatus::Blocked),
        ("mismatch", StepStatus::Blocked),
        ("overflow", StepStatus::Blocked),
        ("signal", StepStatus::Blocked),
        ("not-spawned", StepStatus::Blocked),
    ] {
        let scenario = Scenario {
            id: mode.into(),
            replay: CommandSpec {
                program: if mode == "not-spawned" {
                    root.path().join("fixture-private-program")
                } else {
                    recipe.clone()
                },
                args: vec![
                    mode.into(),
                    mode.into(),
                    "literal $HOME; echo split".into(),
                    String::new(),
                ],
                cwd: root.path().into(),
                timeout_ms: 5000,
            },
        };
        let result = replay::run_with_evidence(
            "checkout",
            &scenario,
            "disposable fixture",
            "replay-test",
            &mut evidence,
        );
        assert_eq!(result.status, status, "{mode}: {result:?}");
        assert!(!root.path().join("owned-fixture").exists());
        results.push(result);
    }
    assert_eq!(results[2].expected, Some(SafeValue::Redacted));
    assert_eq!(results[2].actual, Some(SafeValue::Redacted));
    assert_eq!(
        results[4].detail,
        Some(SafeValue::Diagnostic(Diagnostic::InvalidRecipeResult))
    );
    let report = render(
        &evidence,
        SuiteOutcome {
            scenarios: results,
            cleanup: Cleanup::NotRequired,
            diagnostic: None,
        },
    );
    for observed in [
        "stderr: truncated",
        "stdout: truncated",
        "exit code: 2",
        "signal: 9",
        "evidence missing: not attempted",
        "recipe-reported-step",
        "recipe-reported (not observed directly)",
    ] {
        assert!(report.contains(observed), "{observed}: {report}");
    }
    for private in [
        "fixture-private-stderr",
        "fixture-private-program",
        "verify-rejection",
        "literal $HOME",
        "confirmed",
        "Missing payment fixture",
    ] {
        assert!(!report.contains(private), "{private}: {report}");
    }
}

#[test]
fn managed_runtime_cleans_up_after_failed_readiness() {
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/replay/recipe.sh");
    let command = |mode: &str| CommandSpec {
        program: program.clone(),
        args: vec!["runtime".into(), mode.into()],
        cwd: root.path().into(),
        timeout_ms: 5000,
    };
    let profile = RuntimeProfile::Managed {
        target: "disposable fixture".into(),
        start: command("runtime-start"),
        readiness: command("runtime-unready"),
        stop: command("runtime-stop"),
    };
    let mut runtime = Runtime::new(&profile, ID);
    assert_eq!(
        runtime.prepare_with_evidence("checkout", &mut evidence),
        Err(Diagnostic::SetupFailed)
    );
    assert!(runtime.cleanup_required());
    assert!(root.path().join("runtime-owned").is_dir());
    assert_eq!(
        runtime.finish_with_evidence("checkout", &mut evidence),
        Ok(())
    );
    assert!(!root.path().join("runtime-owned").exists());
    let report = render(
        &evidence,
        SuiteOutcome {
            scenarios: Vec::new(),
            cleanup: Cleanup::Passed,
            diagnostic: Some(Diagnostic::SetupFailed),
        },
    );
    assert!(report.contains("start (setup): pass"));
    assert!(report.contains("readiness (setup): blocked"));
    assert!(report.contains("stop (cleanup): pass"));
    assert!(!report.contains("fixture-private-stderr"));
}

fn http_fixture(exchanges: &'static [(&str, &str, &str)]) -> (url::Url, thread::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let target = format!("http://{}/fixture-base", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        for &(request, status, body) in exchanges {
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(5))
                    }
                    Err(error) => panic!("waiting for {request}: {error}"),
                }
            };
            read_fixture_request(&mut socket, request);
            write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nSet-Cookie: fixture-private-cookie\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    (target, server)
}

fn read_fixture_request(socket: &mut std::net::TcpStream, expected: &str) {
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line.trim_end(), expected);
    let mut length = 0;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
    }
    reader.read_exact(&mut vec![0; length]).unwrap();
}

#[test]
fn direct_http_library_replays_the_selected_bearer_scenario_with_a_json_capture() {
    let (mut target, server) = http_fixture(&[
        (
            "POST /login HTTP/1.1",
            "200 OK",
            r#"{"token":"operator-token"}"#,
        ),
        (
            "POST /cleanup-login HTTP/1.1",
            "200 OK",
            r#"{"token":"cleanup-token"}"#,
        ),
        ("GET /cart HTTP/1.1", "200 OK", r#"{"cart":{"id":7}}"#),
        ("POST /checkout HTTP/1.1", "201 Created", ""),
        ("DELETE /cart HTTP/1.1", "204 No Content", ""),
    ]);
    let mut manifest = json!({
        "kind":"http", "id":"checkout",
        "authentication":[
            {"primitive":"user","primitive_id":"operator","source":{"type":"endpoint",
                "request":{"method":"POST","path":"/login","status":200},"token_pointer":"/token"}},
            {"primitive":"user","primitive_id":"reviewer","source":{"type":"endpoint",
                "request":{"method":"POST","path":"/reviewer-login","status":200},"token_pointer":"/token"}},
            {"primitive":"user","primitive_id":"cleaner","source":{"type":"endpoint",
                "request":{"method":"POST","path":"/cleanup-login","status":200},"token_pointer":"/token"}}
        ],
        "scenarios":[
            {"id":"review","steps":[{"id":"review","method":"GET","path":"/review","status":200,
                "auth":{"method":"bearer","primitive":"user","primitive_id":"reviewer"}}]},
            {"id":"purchase","steps":[
                {"id":"read","method":"GET","path":"/cart","status":200,
                    "auth":{"method":"bearer","primitive":"user","primitive_id":"operator"},
                    "capture":{"name":"cart","pointer":"/cart"}},
                {"id":"checkout","method":"POST","path":"/checkout","status":201,
                    "body":{"cart":null},"body_captures":{"/cart":"cart"}}
            ], "cleanup":{"id":"delete-cart","method":"DELETE","path":"/cart","status":204,
                "auth":{"method":"bearer","primitive":"user","primitive_id":"cleaner"}}}
        ]
    });
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let suite = serde_json::from_value(manifest.clone()).unwrap();
    // Verified recipes may use a base path. Direct targets must be origins.
    let invalid = http_replay::run_with_evidence(&suite, &target, Some("purchase"), &mut evidence);
    assert_eq!(invalid.diagnostic, Some(Diagnostic::BindingMismatch));
    target.set_path("/");
    let outcome = http_replay::run_with_evidence(&suite, &target, Some("purchase"), &mut evidence);
    assert_eq!(outcome.scenarios.len(), 1);
    assert_eq!(outcome.scenarios[0].status, StepStatus::Pass);
    assert_eq!(outcome.cleanup, Cleanup::Passed);
    server.join().unwrap();

    let mut invalid_step = manifest.clone();
    invalid_step["scenarios"][0]["steps"][0]["status"] = json!(100);

    let unselected_login = &mut manifest["authentication"][1]["source"]["request"];
    unselected_login["form"] = json!([["grant_type", "client_credentials"]]);
    unselected_login["headers"] = json!([["Content-Type", "application/json"]]);

    for invalid_manifest in [invalid_step, manifest] {
        let suite = serde_json::from_value(invalid_manifest).unwrap();
        let outcome =
            http_replay::run_with_evidence(&suite, &target, Some("purchase"), &mut evidence);
        assert_eq!(outcome.diagnostic, Some(Diagnostic::InvalidManifest));
        assert_eq!(outcome.scenarios[0].status, StepStatus::NotRun);
    }
}

#[test]
fn http_missing_created_id_blocks_cleanup_without_guessing_a_target() {
    let (target, server) = http_fixture(&[(
        "POST /fixture-base/cart HTTP/1.1",
        "201 Created",
        r#"{"other":"fixture-private-id"}"#,
    )]);
    let suite: HttpSuite = serde_json::from_value(json!({"id":"checkout", "scenarios":[
        {"id":"unaddressable", "steps":[
            {"id":"create", "method":"POST", "path":"/cart", "status":201, "capture":{"name":"cart", "pointer":"/id"}}
        ], "cleanup":{"id":"delete", "method":"DELETE", "path":"/cart/{cart}", "status":204}}
    ]})).unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let outcome = http_replay::run_with_evidence(&suite, &target, None, &mut evidence);
    server.join().unwrap();
    assert_eq!(outcome.scenarios[0].status, StepStatus::Blocked);
    assert_eq!(outcome.cleanup, Cleanup::Failed);
    assert_eq!(outcome.diagnostic, Some(Diagnostic::CleanupFailed));
    let report = render(&evidence, outcome);
    assert!(report.contains("create (replay): blocked"));
    assert!(report.contains("delete (cleanup): not_run"));
    assert!(!report.contains("fixture-private-id"));
}

#[test]
fn http_preserves_the_assertion_when_cleanup_fails_and_does_not_run_siblings() {
    let (target, server) = http_fixture(&[
        (
            "POST /fixture-base/fixture-private-cart HTTP/1.1",
            "201 Created",
            r#"{"id":"fixture-private-id"}"#,
        ),
        (
            "GET /fixture-base/after/fixture-private-id HTTP/1.1",
            "409 Conflict",
            "fixture-private-response",
        ),
        (
            "DELETE /fixture-base/fixture-private-cart/fixture-private-id HTTP/1.1",
            "503 Service Unavailable",
            "",
        ),
    ]);
    let suite: HttpSuite = serde_json::from_value(json!({"id":"checkout", "scenarios":[
        {"id":"sibling", "steps":[{"id":"sibling-probe", "method":"GET", "path":"/never", "status":200}]},
        {"id":"rejected", "steps":[
            {"id":"create", "method":"POST", "path":"/fixture-private-cart", "body":{"label":"fixture-private-body"}, "status":201, "capture":{"name":"cart", "pointer":"/id"}},
            {"id":"verify-rejection", "method":"GET", "path":"/after/{cart}", "status":409, "text":"fixture-private-expected"},
            {"id":"later", "method":"GET", "path":"/never", "status":200}
        ], "cleanup":{"id":"delete", "method":"DELETE", "path":"/fixture-private-cart/{cart}", "status":204}}
    ]})).unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let outcome = http_replay::run_with_evidence(&suite, &target, Some("rejected"), &mut evidence);
    server.join().unwrap();
    assert_eq!(outcome.scenarios.len(), 1);
    assert_eq!(outcome.cleanup, Cleanup::Failed);
    assert_eq!(outcome.diagnostic, Some(Diagnostic::CleanupFailed));
    let scenario = &outcome.scenarios[0];
    assert_eq!(scenario.status, StepStatus::Blocked);
    assert_eq!(
        scenario.failing_step.as_ref().unwrap().as_str(),
        "verify-rejection"
    );
    assert_eq!(scenario.expected, Some(SafeValue::Redacted));
    let report = render(&evidence, outcome);
    for observed in [
        "create (replay): pass",
        "verify-rejection (replay): fail",
        "later (replay): not_run",
        "delete (cleanup): blocked",
        "response: 503; body: unavailable",
        "path masked, 3 segments",
    ] {
        assert!(report.contains(observed), "{observed}: {report}");
    }
    for private in ["fixture-private", "fixture-base", "sibling-probe"] {
        assert!(!report.contains(private), "{private}: {report}");
    }
}
