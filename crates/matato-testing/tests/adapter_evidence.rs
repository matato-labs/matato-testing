#![cfg(target_os = "linux")]

use matato_testing::{
    contract::{Cleanup, Status, http::HttpSuite},
    evidence::{Diagnostic, Evidence, SafeLabel, SafeValue, StepStatus, SuiteOutcome},
    http_replay,
    report::{RunSummary, SuiteRow, terminal_run},
};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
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

#[cucumber::given("a bearer endpoint with a captured checkout identifier")]
fn prepare_direct_http_library_replays_the_selected_bearer_scenario_with_a_json_capture(
    world: &mut crate::World,
) {
    let (target, server) = http_fixture(&[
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
    world.put((target, server));
}

fn checkout() -> serde_json::Value {
    json!({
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
    })
}

#[cucumber::when("I replay only the purchase on the base path and then the origin")]
fn replay_purchase(world: &mut crate::World) {
    let (mut target, server) = world.take::<(url::Url, thread::JoinHandle<()>)>();
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let suite = serde_json::from_value(checkout()).unwrap();
    // Verified recipes may use a base path. Direct targets must be origins.
    let invalid = http_replay::run_with_evidence(&suite, &target, Some("purchase"), &mut evidence);

    target.set_path("/");
    let outcome = http_replay::run_with_evidence(&suite, &target, Some("purchase"), &mut evidence);
    server.join().unwrap();
    world.put((invalid, outcome));
}

#[cucumber::then("only the origin passes the purchase and cleanup")]
fn check_purchase(world: &mut crate::World) {
    let (invalid, outcome) = world.take::<(SuiteOutcome, SuiteOutcome)>();
    assert_eq!(invalid.diagnostic, Some(Diagnostic::BindingMismatch));
    assert_eq!(outcome.scenarios.len(), 1);
    assert_eq!(outcome.scenarios[0].status, StepStatus::Pass);
    assert_eq!(outcome.cleanup, Cleanup::Passed);
}

#[cucumber::when(expr = "I replay the purchase with invalid {word} on an unselected scenario")]
fn invalid_purchase(world: &mut crate::World, issue: String) {
    let listener = world.take::<TcpListener>();
    let target = format!("http://{}", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let mut manifest = checkout();
    match issue.as_str() {
        "status" => manifest["scenarios"][0]["steps"][0]["status"] = json!(100),
        "login" => {
            let login = &mut manifest["authentication"][1]["source"]["request"];
            login["form"] = json!([["grant_type", "client_credentials"]]);
            login["headers"] = json!([["Content-Type", "application/json"]]);
        }
        _ => panic!("unknown issue {issue}"),
    }
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let suite = serde_json::from_value(manifest).unwrap();
    drop(listener);
    world.put(http_replay::run_with_evidence(
        &suite,
        &target,
        Some("purchase"),
        &mut evidence,
    ));
}

#[cucumber::then("the invalid checkout manifest prevents replay")]
fn invalid_checkout(world: &mut crate::World) {
    let outcome = world.take::<SuiteOutcome>();
    assert_eq!(outcome.diagnostic, Some(Diagnostic::InvalidManifest));
    assert_eq!(outcome.scenarios[0].status, StepStatus::NotRun);
}

#[cucumber::given("a creation response missing its identifier")]
fn prepare_http_missing_created_id_blocks_cleanup_without_guessing_a_target(
    world: &mut crate::World,
) {
    let (target, server) = http_fixture(&[(
        "POST /fixture-base/cart HTTP/1.1",
        "201 Created",
        r#"{"other":"fixture-private-id"}"#,
    )]);
    world.put((target, server));
}

#[cucumber::when("I replay the unaddressable cart")]
fn replay_missing_identifier(world: &mut crate::World) {
    let (target, server) = world.take::<(url::Url, thread::JoinHandle<()>)>();

    let suite: HttpSuite = serde_json::from_value(json!({"id":"checkout", "scenarios":[
        {"id":"unaddressable", "steps":[
            {"id":"create", "method":"POST", "path":"/cart", "status":201, "capture":{"name":"cart", "pointer":"/id"}}
        ], "cleanup":{"id":"delete", "method":"DELETE", "path":"/cart/{cart}", "status":204}}
    ]})).unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), ID).unwrap();
    let outcome = http_replay::run_with_evidence(&suite, &target, None, &mut evidence);
    server.join().unwrap();
    world.put((root, evidence, outcome));
}

#[cucumber::then("HTTP missing created id blocks cleanup without guessing a target")]
fn check_missing_identifier(world: &mut crate::World) {
    let (_root, evidence, outcome) = world.take::<(tempfile::TempDir, Evidence, SuiteOutcome)>();
    assert_eq!(outcome.scenarios[0].status, StepStatus::Blocked);
    assert_eq!(outcome.cleanup, Cleanup::Failed);
    assert_eq!(outcome.diagnostic, Some(Diagnostic::CleanupFailed));
    let report = render(&evidence, outcome);
    assert!(report.contains("create (replay): blocked"));
    assert!(report.contains("delete (cleanup): not_run"));
    assert!(!report.contains("fixture-private-id"));
}

#[cucumber::given("an endpoint failing both assertion and cleanup")]
fn prepare_http_preserves_the_assertion_when_cleanup_fails_and_does_not_run_siblings(
    world: &mut crate::World,
) {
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
    world.put((target, server));
}

#[cucumber::when("I replay only the rejected checkout")]
fn replay_rejected_checkout(world: &mut crate::World) {
    let (target, server) = world.take::<(url::Url, thread::JoinHandle<()>)>();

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
    world.put((root, evidence, outcome));
}

#[cucumber::then("HTTP preserves the assertion when cleanup fails and does not run siblings")]
fn check_rejected_checkout(world: &mut crate::World) {
    let (_root, evidence, outcome) = world.take::<(tempfile::TempDir, Evidence, SuiteOutcome)>();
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
