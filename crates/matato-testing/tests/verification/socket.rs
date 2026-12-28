use super::*;

#[cucumber::when("I describe the event scenario before replay")]
fn describe(world: &mut crate::World) {
    let http = world.take::<TcpListener>();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    http.set_nonblocking(true).unwrap();
    other.set_nonblocking(true).unwrap();
    let project = Project::new(&http);
    fs::remove_file(project.path("fixture.json")).unwrap();
    let suite = json!({"kind":"http","id":"widget-check",
    "scenarios":[{"id":"publish-and-consume","description":"Receive the event for the published widget.\nCheck the job ID.\u{001b}[31m","steps":[
        {"id":"open","connection":"events","websocket":{"action":"connect",
            "path":"/events",
            "headers":[["Authorization","Bearer fixture-only-secret"]]}},
        {"id":"subscribe","connection":"events","websocket":{"action":"send",
            "message":{"json":{"subscribe":"widgets"}}}},
        {"id":"publish","description":"Publish a widget and save its job ID.","method":"POST","path":"/publish","body":{"widget":"example"},
            "status":202,"capture":{"name":"job","pointer":"/id"}},
        {"id":"done","description":"Match the result to that job.","connection":"events","timeout_ms":2500,
            "websocket":{"action":"receive","json":{"/type":"completed"},
                "json_captures":{"/id":"job"},"capture":{"name":"result","pointer":"/result"}}},
        {"id":"acknowledge","method":"POST","path":"/ack","status":204,
            "body":{"result":null},"body_captures":{"/result":"result"}},
        {"id":"close","connection":"events","websocket":{"action":"close"}}
    ],"cleanup":{"id":"delete","method":"DELETE","path":"/jobs/{job}","status":204}}]});
    fs::create_dir_all(project.path(SUITE)).unwrap();
    fs::write(
        project.path(&format!("{SUITE}/suite.json")),
        suite.to_string(),
    )
    .unwrap();
    let review = project.cli(&["describe", "--id", "publish-and-consume"]);
    world.put((project, http, other, review));
}

#[cucumber::then("the description is ordered and sanitized without replay or results")]
fn check_describe(world: &mut crate::World) {
    let (project, http, other, review) =
        world.take::<(Project, TcpListener, TcpListener, Output)>();
    assert!(review.status.success(), "{review:?}");
    let text = String::from_utf8(review.stdout).unwrap();
    assert!(text.contains("Suite: widget-check"));
    assert!(text.contains("Scenario: publish-and-consume"));
    assert!(text.contains("Receive the event for the published widget. Check the job ID."));
    let publish = text.find("Publish a widget and save its job ID.").unwrap();
    let consume = text.find("Match the result to that job.").unwrap();
    assert!(publish < consume);
    assert!(!text.contains('\u{001b}') && !text.contains("fixture-only-secret"));
    assert!(!project.path(".matato-testing/results").exists());
    unreachable_before_replay(http.try_clone().unwrap());
    world.put((project, http, other));
}

#[cucumber::when("I replay the same event scenario on two origins and generate reports")]
fn replay_events(world: &mut crate::World) {
    let (project, http, other) = world.take::<(Project, TcpListener, TcpListener)>();
    let mut runs = Vec::new();
    for listener in [http, other] {
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || serve_events(listener));
        let output = project.cli(&[
            "execute",
            "--id",
            "widget-check",
            "--origin",
            &origin,
            "--verbose",
        ]);
        server.join().unwrap();
        let (_, report) = read_report(output, 0);
        let generated = project.cli(&["report"]);
        let html =
            fs::read_to_string(project.path(".matato-testing/results/run-map.html")).unwrap();
        runs.push((report, generated, html));
    }
    world.put((project, runs));
}

#[cucumber::then("both runs consume the matching event and redact sensitive evidence")]
fn check_events(world: &mut crate::World) {
    let (_project, runs) = world.take::<(Project, Vec<(String, Output, String)>)>();
    assert_eq!(runs.len(), 2);
    for (report, generated, html) in runs {
        assert!(generated.status.success());
        let terminal = &report;
        assert!(!terminal.contains("published widget") && !terminal.contains("Match the result"));

        assert!(report.contains("Scenario publish-and-consume: pass"));
        assert!(report.contains("websocket: Receive"));
        assert!(!report.contains("fixture-only-secret"));
        assert!(!report.contains("fixture-event-content"));
        assert!(html.contains("WebSocket send · client to server"));
        assert!(html.contains("WebSocket receive · server to client"));
        assert!(html.contains("captured value comparisons: 1"));
        assert!(html.contains("Expected status</dt><dd>202"));
        assert!(html.contains("Actual status</dt><dd>202"));
        assert!(html.contains("HTTP DELETE"));
        for secret in [
            "fixture-only-secret",
            "fixture-event-content",
            "/jobs/42",
            "/publish",
            "subscribe\":",
        ] {
            assert!(!html.contains(secret), "{secret}");
        }
    }
}

fn serve_events(http: TcpListener) {
    use tungstenite::{Message, accept_hdr, handshake::server::Request};

    #[expect(
        clippy::result_large_err,
        reason = "tungstenite fixes the callback signature"
    )]
    let mut socket = accept_hdr(
        accept(&http, "WebSocket handshake"),
        |request: &Request, response| {
            assert_eq!(request.uri().path(), "/events");
            assert_eq!(
                request.headers()["authorization"],
                "Bearer fixture-only-secret"
            );
            Ok(response)
        },
    )
    .unwrap();
    let subscription: Value =
        serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(subscription, json!({"subscribe":"widgets"}));
    json_exchange(
        &http,
        "POST /publish",
        json!({"widget":"example"}),
        202,
        r#"{"id":42}"#,
    );
    for event in [
        json!({"type":"completed","id":7,"result":"wrong-event"}),
        json!({"type":"completed","id":42,"result":"fixture-event-content"}),
    ] {
        socket.send(Message::text(event.to_string())).unwrap();
    }
    json_exchange(
        &http,
        "POST /ack",
        json!({"result":"fixture-event-content"}),
        204,
        "",
    );
    assert!(socket.read().unwrap().is_close());
    let mut stream = accept_request(&http, "DELETE /jobs/42");
    write!(
        stream,
        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
}

fn json_exchange(
    listener: &TcpListener,
    request: &str,
    expected: Value,
    status: u16,
    response: &str,
) {
    let mut stream = accept(listener, request);
    let (_, body) = read_request(&mut stream, request);
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
    write!(
        stream,
        "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
        response.len()
    )
    .unwrap();
}

#[cucumber::when("the peer sends only an unrelated event before the deadline")]
fn timeout(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    listener.set_nonblocking(true).unwrap();
    let project = Project::new(&listener);
    let suite = json!({"kind":"http","id":"widget-check",
    "scenarios":[{"id":"stream","steps":[
        {"id":"open","connection":"events","websocket":{"action":"connect",
            "path":"/events"}},
        {"id":"wait","connection":"events","timeout_ms":400,
            "websocket":{"action":"receive","text":"expected"}},
        {"id":"next","method":"POST","path":"/next","status":204}
    ]}]});
    fs::create_dir_all(project.path(SUITE)).unwrap();
    fs::write(
        project.path(&format!("{SUITE}/suite.json")),
        suite.to_string(),
    )
    .unwrap();
    let peer = listener.try_clone().unwrap();
    let server = thread::spawn(move || {
        let mut socket = tungstenite::accept(accept(&peer, "WebSocket handshake")).unwrap();
        socket
            .send(tungstenite::Message::text("unrelated"))
            .unwrap();
        assert!(matches!(
            socket.read(),
            Err(tungstenite::Error::Protocol(
                tungstenite::error::ProtocolError::ResetWithoutClosingHandshake
            ))
        ));
    });
    let (_, report) = read_report(
        project.cli(&[
            "execute",
            "--id",
            "widget-check",
            "--origin",
            &project.url,
            "--verbose",
        ]),
        1,
    );
    world.put((server, listener, report));
}

#[cucumber::then("the socket is dropped and replay skips the next request")]
fn check_timeout(world: &mut crate::World) {
    let (server, listener, report) = world.take::<(JoinHandle<()>, TcpListener, String)>();
    assert!(report.contains("Scenario stream: fail"));
    assert!(report.contains("Step widget-check/stream/next (replay): not_run"));
    server.join().unwrap();
    unreachable_before_replay(listener);
}
