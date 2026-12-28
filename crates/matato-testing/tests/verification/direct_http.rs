use super::*;

#[cucumber::when("three parallel requests receive one malformed response before another suite")]
fn parallel(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    listener.set_nonblocking(true).unwrap();
    let project = Project::new(&listener);
    save_scenario(
        &project,
        &json!({
            "kind":"http","id":"a-repeat",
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
            "kind":"http","id":"b-ready",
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
        let mut ready = accept(&listener, "GET /ready");
        let (headers, _) = read_request(&mut ready, "GET /ready");
        assert_eq!(headers["authorization"], "Bearer right-token");
        ready
            .write_all(b"HTTP/1.1 204 Fixture\r\nConnection: close\r\n\r\n")
            .unwrap();
        listener
    });
    let (path, report) = read_report(
        project
            .cli_command(&["execute", "--all", "--origin", &project.url, "--verbose"])
            .env("MATATO_TEST_LEFT", "left-token")
            .env("MATATO_TEST_RIGHT", "right-token")
            .output()
            .unwrap(),
        1,
    );
    world.put((project, server, path, report));
}

#[cucumber::then("all iterations are reported and only the failing suite skips its next step")]
fn check_parallel(world: &mut crate::World) {
    let (_project, server, path, report) =
        world.take::<(Project, JoinHandle<TcpListener>, PathBuf, String)>();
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

#[cucumber::when("a sequential request waits on a delayed first reply")]
fn sequential(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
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
            &json!({"kind":"http","id":id,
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
        project.cli(&["execute", "--all", "--origin", &project.url, "--verbose"]),
        0,
    );
    world.put((server, report));
}

#[cucumber::then("the second iteration succeeds without overlapping the first")]
fn check_sequential(world: &mut crate::World) {
    let (server, report) = world.take::<(JoinHandle<bool>, String)>();
    assert!(report.contains("Step a-check/a-check/read [iteration 2] (replay): pass"));
    server.join().unwrap();
}

#[cucumber::when(expr = "I execute a scenario with {word}")]
fn invalid(world: &mut crate::World, defect: String) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let mut suite = json!({"kind":"http","id":"work",
        "scenarios":[{"id":"wrong","steps":[{"id":"read","method":"GET","path":"/work","status":200}]}]});
    if defect == "excessive-repeat" {
        suite["scenarios"][0]["id"] = json!("work");
        suite["scenarios"][0]["steps"][0]["repeat"] = json!({"count":101,"mode":"parallel"});
    }
    let path = save_scenario(&project, &suite);
    let (_, report) = read_report(
        project.cli(&["execute", "--id", "work", "--origin", &project.url]),
        2,
    );
    world.put((project, listener, path, suite, report));
}

#[cucumber::then("the CLI rejects the unchanged scenario without sending requests")]
fn check_invalid(world: &mut crate::World) {
    let (_project, listener, path, suite, report) =
        world.take::<(Project, TcpListener, PathBuf, Value, String)>();
    assert!(report.contains("invalid or unsupported suite manifest"));
    unreachable_before_replay(listener);
    assert_eq!(fs::read_to_string(path).unwrap(), suite.to_string());
}

#[cucumber::when("the polled job remains pending through the deadline")]
fn poll_timeout(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let suite = json!({"kind":"http","id":"widget-check",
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

#[cucumber::then("the poll fails and the next request is skipped")]
fn check_poll_timeout(world: &mut crate::World) {
    let (server, listener, report) = world.take::<(JoinHandle<bool>, TcpListener, String)>();
    assert!(report.contains("Scenario work: fail"));
    assert!(report.contains("Step widget-check/work/next (replay): not_run"));
    server.join().unwrap();
    unreachable_before_replay(listener);
}
