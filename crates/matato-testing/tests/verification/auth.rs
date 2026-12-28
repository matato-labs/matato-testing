use super::*;

fn save_suite(project: &Project, suite: &Value) {
    fs::create_dir_all(project.path(SUITE)).unwrap();
    fs::write(
        project.path(&format!("{SUITE}/suite.json")),
        suite.to_string(),
    )
    .unwrap();
}

fn auth(primitive: &str, id: &str) -> Value {
    json!({"method":"bearer","primitive":primitive,"primitive_id":id})
}

fn env_identity(primitive: &str, id: &str, var: &str) -> Value {
    json!({"primitive":primitive,"primitive_id":id,"source":{"type":"env","var":var}})
}

fn login_identity(primitive: &str, id: &str, request: Value) -> Value {
    json!({"primitive":primitive,"primitive_id":id,"source":{
        "type":"endpoint","request":request,"token_pointer":"/access_token"
    }})
}

fn read_step(id: &str, path: &str, auth: Value) -> Value {
    json!({"id":id,"method":"GET","path":path,"status":200,"auth":auth})
}

fn loopback() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn send_response(mut stream: TcpStream, status: u16, headers: &str, body: &str) {
    write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len()).unwrap();
}

#[cucumber::when("I describe and execute the authenticated publish and poll job")]
fn publish_job(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    fs::remove_file(project.path("fixture.json")).unwrap();
    let suite = json!({"kind":"http","id":"publish-and-poll",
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
        {"id":"poll","method":"POST","path":"/poll","query":[["view","full"]],
            "auth":{"method":"bearer","primitive":"client","primitive_id":"operator"},
            "body":{"job_id":null},"body_captures":{"/job_id":"job"},"status":200,
            "expect_body":{"state":"done","result":"widget","updated_at":"{{string}}"},
            "poll":{"timeout_ms":2000,"interval_ms":25}},
        {"id":"options","method":"OPTIONS","path":"/jobs/{job}","status":204}
    ]}]});
    let manifest = save_scenario(&project, &suite);
    let review = project.cli(&["describe", "--id", "publish-and-poll"]);
    let server = thread::spawn(move || serve_job(&listener));
    let output = project
        .cli_command(&["execute", "--all", "--origin", &project.url, "--verbose"])
        .env("MATATO_JOB_PASSWORD", "job-password-\"\\&+✓")
        .env("MATATO_JOB_KEY", "job-login-key")
        .env("MATATO_JOB_READER", "job-reader-token")
        .output()
        .unwrap();
    world.put((project, review, manifest, suite, output, server));
}

#[cucumber::then("the job passes without persisting or displaying credentials")]
fn check_publish_job(world: &mut crate::World) {
    let (_project, review, manifest, suite, output, server) =
        world.take::<(Project, Output, PathBuf, Value, Output, JoinHandle<()>)>();
    assert!(review.status.success(), "{review:?}");
    assert!(String::from_utf8_lossy(&review.stdout).contains("A job returns its original value."));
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

fn serve_job(listener: &TcpListener) {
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
        let mut stream = accept(listener, request);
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
        send_response(stream, status, "", response);
    }
}

fn oauth_exchange(listener: TcpListener) {
    let mut stream = accept(&listener, "POST /token");
    let (headers, body) = read_request(&mut stream, "POST /token");
    assert!(!headers.contains_key("authorization"));
    assert_eq!(
        headers["content-type"],
        "Application/X-WWW-Form-Urlencoded; charset=UTF-8"
    );
    assert_eq!(
        body,
        b"grant_type=client_credentials&client_secret=form+credential%2B%26%3D%25%C3%A9"
    );
    send_response(stream, 200, "", r#"{"access_token":"billing-token"}"#);
    unreachable_before_replay(listener);
}

struct AuthReplay {
    app: TcpListener,
    login: TcpListener,
    trace: String,
    snapshot: String,
}

#[cucumber::when(expr = "I execute {word} with only its required credentials")]
fn selected(world: &mut crate::World, selector: String) {
    let app = world.take::<TcpListener>();
    let oauth = loopback();
    let project = Project::new(&app);
    let login = login_identity(
        "client",
        "billing",
        json!({
            "method":"POST","path":"/token","status":200,
            "headers":[["Content-Type","Application/X-WWW-Form-Urlencoded; charset=UTF-8"]],
            "form":[["grant_type","client_credentials"],["client_secret",{"env":"MATATO_OAUTH_SECRET"}]]
        }),
    );
    let suite = json!({"kind":"http","id":"widget-check",
        "authentication":[login,
            env_identity("account", "cleanup", "MATATO_CLEANUP_TOKEN"),
            env_identity("user", "owner", "MATATO_OWNER_TOKEN")],
        "scenarios":[
            {"id":"first","steps":[read_step("open", "/first", auth("client", "billing"))],
             "cleanup":{"id":"delete","method":"DELETE","path":"/owned","status":204,
                 "auth":auth("account", "cleanup")}},
            {"id":"second","steps":[{"id":"denied","method":"GET","path":"/second","status":401,
                "auth":auth("client", "billing")}, read_step("owner", "/owner", auth("user", "owner"))]}
        ]
    });
    save_suite(&project, &suite);
    let login_origin = format!("http://{}", oauth.local_addr().unwrap());
    let full = selector == "widget-check";
    let token_listener = oauth.try_clone().unwrap();
    let login = thread::spawn(move || oauth_exchange(token_listener));
    let peer = app.try_clone().unwrap();
    let server = thread::spawn(move || {
        let calls = [
            ("GET /first", "Bearer billing-token", 200),
            ("DELETE /owned", "Bearer cleanup-token", 204),
            ("GET /second", "Bearer billing-token", 401),
            ("GET /owner", "Bearer owner-token", 200),
        ];
        for (line, bearer, status) in calls.into_iter().take(if full { 4 } else { 2 }) {
            let mut stream = accept(&peer, line);
            let (headers, body) = read_request(&mut stream, line);
            assert_eq!(headers["authorization"], bearer);
            assert!(body.is_empty());
            send_response(stream, status, "", "");
        }
    });
    let mut command = project.cli_command(&[
        "execute",
        "--id",
        &selector,
        "--origin",
        &project.url,
        "--auth-origin",
        &login_origin,
        "--verbose",
    ]);
    command
        .env("MATATO_OAUTH_SECRET", "form credential+&=%é")
        .env("MATATO_CLEANUP_TOKEN", "cleanup-token");
    if full {
        command.env("MATATO_OWNER_TOKEN", "owner-token");
    } else {
        command.env_remove("MATATO_OWNER_TOKEN");
    }
    let (path, report) = read_report(command.output().unwrap(), 0);
    login.join().unwrap();
    server.join().unwrap();
    world.put(AuthReplay {
        app,
        login: oauth,
        trace: report,
        snapshot: fs::read_to_string(path).unwrap(),
    });
}

#[cucumber::then(expr = "one login serves {int} selected scenarios and cleanup succeeds")]
fn check_selected(world: &mut crate::World, count: usize) {
    let replay = world.take::<AuthReplay>();
    assert_eq!(
        replay
            .trace
            .matches("Authentication widget-check/client/billing (setup): pass")
            .count(),
        1
    );
    let snapshot: Value = serde_json::from_str(&replay.snapshot).unwrap();
    assert_eq!(
        snapshot["suites"][0]["scenarios"].as_array().unwrap().len(),
        count
    );
    assert_eq!(snapshot["suites"][0]["cleanup"], "passed");
    unreachable_before_replay(replay.login);
    unreachable_before_replay(replay.app);
}

#[cucumber::when("I replay two suites with a missing credential in the first")]
fn missing_credential(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let suite = json!({"kind":"http","id":"widget-check",
        "authentication":[
            login_identity("user", "first", json!({"method":"POST","path":"/login","status":200})),
            env_identity("user", "missing", "MATATO_UNSET_TEST_TOKEN")
        ],
        "scenarios":[{"id":"work","steps":[read_step("read", "/work", auth("user", "first"))],
            "cleanup":{"id":"delete","method":"DELETE","path":"/owned","status":204,
                "auth":auth("user", "first")}}]
    });
    save_suite(&project, &suite);
    save_scenario(
        &project,
        &json!({"kind":"http","id":"z-health",
            "scenarios":[{"id":"z-health","steps":[{"id":"check","method":"GET","path":"/health","status":200}]}]
        }),
    );
    let server = fixture(listener.try_clone().unwrap(), vec![HEALTH], |_| {});
    let output = project
        .cli_command(&["execute", "--all", "--origin", &project.url, "--verbose"])
        .env_remove("MATATO_UNSET_TEST_TOKEN")
        .output()
        .unwrap();
    world.put((project, output, server, listener));
}

#[cucumber::then("the first suite skips replay and cleanup while the second passes")]
fn check_missing_credential(world: &mut crate::World) {
    let (_project, output, server, listener) =
        world.take::<(Project, Output, JoinHandle<bool>, TcpListener)>();
    let (path, trace) = read_report(output, 2);
    server.join().unwrap();
    assert!(
        trace.contains("First issue: Authentication widget-check/user/missing (setup): blocked")
    );
    assert!(trace.contains("Step widget-check/work/delete (cleanup): not_run"));
    let snapshot: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert!(
        snapshot["first_issue"]
            .as_str()
            .unwrap()
            .contains("widget-check/user/missing")
    );
    assert_eq!(snapshot["suites"][0]["status"], "blocked");
    assert_eq!(snapshot["suites"][0]["cleanup"], "not_required");
    assert_eq!(snapshot["suites"][0]["scenarios"][0]["status"], "not_run");
    assert!(
        snapshot["suites"][0]["diagnostic"]
            .as_str()
            .unwrap()
            .contains("environment input")
    );
    assert_eq!(snapshot["suites"][1]["status"], "pass");
    unreachable_before_replay(listener);
}

#[cucumber::when("I interrupt the CLI during login")]
fn cancel_login(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    save_suite(
        &project,
        &json!({"kind":"http","id":"widget-check",
            "authentication":[login_identity("user", "operator", json!({
                "method":"POST","path":"/login","status":200,"timeout_ms":1000
            }))],
            "scenarios":[{"id":"work","steps":[read_step("read", "/work", auth("user", "operator"))],
                "cleanup":{"id":"delete","method":"DELETE","path":"/owned","status":204}}]
        }),
    );
    let worker = project
        .cli_command(&["execute", "--id", "widget-check", "--origin", &project.url])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let login = accept_request(&listener, "POST /login");
    // SAFETY: the worker is our own child and has not been reaped.
    let signal = unsafe { libc::kill(worker.id() as libc::pid_t, libc::SIGINT) };
    let output = worker.wait_with_output().unwrap();
    drop(login);
    world.put((project, output, signal, listener));
}

#[cucumber::then("the report records cancellation and no replay requests follow")]
fn check_cancel_login(world: &mut crate::World) {
    let (_project, output, signal, listener) = world.take::<(Project, Output, i32, TcpListener)>();
    assert_eq!(signal, 0);
    let (path, summary) = read_report(output, 2);
    assert!(
        summary.contains("First issue: Authentication widget-check/user/operator"),
        "{summary}"
    );
    let snapshot: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert!(
        snapshot["first_issue"]
            .as_str()
            .unwrap()
            .contains("run cancelled")
    );
    assert_eq!(snapshot["suites"][0]["diagnostic"], "run cancelled");
    assert_eq!(snapshot["suites"][0]["cleanup"], "not_required");
    assert_eq!(snapshot["suites"][0]["scenarios"][0]["status"], "not_run");
    unreachable_before_replay(listener);
}

#[cucumber::when(expr = "login returns HTTP {int} with an invalid token and a redirect location")]
fn bad_token(world: &mut crate::World, code: u16) {
    let app = world.take::<TcpListener>();
    let login = loopback();
    let project = Project::new(&app);
    save_suite(
        &project,
        &json!({"kind":"http","id":"widget-check",
            "authentication":[login_identity("user", "operator", json!({"method":"POST",
                "path":"/token","status":200}))],
            "scenarios":[{"id":"work","steps":[read_step("read", "/work", auth("user", "operator"))]}]
        }),
    );
    let login_origin = format!("http://{}", login.local_addr().unwrap());
    let peer = login.try_clone().unwrap();
    let location = format!("Location: {}trap\r\n", project.url);
    let server = thread::spawn(move || {
        let stream = accept_request(&peer, "POST /token");
        send_response(
            stream,
            code,
            &location,
            r#"{"access_token":"invalid secret value"}"#,
        );
    });
    let (path, trace) = read_report(
        project.cli(&[
            "execute",
            "--id",
            "widget-check",
            "--origin",
            &project.url,
            "--auth-origin",
            &login_origin,
            "--verbose",
        ]),
        2,
    );
    server.join().unwrap();
    world.put(AuthReplay {
        app,
        login,
        trace,
        snapshot: fs::read_to_string(path).unwrap(),
    });
}

#[cucumber::then(expr = "the {word} diagnostic excludes the token and no bearer request follows")]
fn check_bad_token(world: &mut crate::World, failure: String) {
    let AuthReplay {
        app,
        login,
        trace,
        snapshot,
    } = world.take::<AuthReplay>();
    let diagnostic = match failure.as_str() {
        "status" => "unexpected HTTP status",
        "token" => "token missing or invalid",
        _ => panic!("unknown failure"),
    };
    assert!(trace.contains(diagnostic) && snapshot.contains(diagnostic));
    assert!(!trace.contains("invalid secret value") && !snapshot.contains("invalid secret value"));
    unreachable_before_replay(app);
    unreachable_before_replay(login);
}

#[cucumber::when(expr = "I use localhost for the {word} origin")]
fn preflight(world: &mut crate::World, origin: String) {
    let app = world.take::<TcpListener>();
    let oauth = loopback();
    let project = Project::new(&app);
    let suite = json!({"kind":"http","id":"widget-check",
        "authentication":[login_identity("user", "operator", json!({
            "method":"POST","path":"/login","status":200
        }))],
        "scenarios":[{"id":"work","steps":[read_step("read", "/work", auth("user", "operator"))]}]
    });
    save_suite(&project, &suite);
    let login = format!("http://{}", oauth.local_addr().unwrap());
    // HTTP bearer traffic requires a literal loopback address, not a DNS name.
    let (app_origin, login_origin) = match origin.as_str() {
        "app" => (project.url.replace("127.0.0.1", "localhost"), login),
        "login" => (project.url.clone(), login.replace("127.0.0.1", "localhost")),
        _ => panic!("unknown origin"),
    };
    let (_, trace) = read_report(
        project.cli(&[
            "execute",
            "--id",
            "work",
            "--origin",
            &app_origin,
            "--auth-origin",
            &login_origin,
            "--verbose",
        ]),
        2,
    );
    world.put((oauth, app, trace));
}

#[cucumber::then("preflight rejects the destination before login or replay")]
fn check_preflight(world: &mut crate::World) {
    let (oauth, app, trace) = world.take::<(TcpListener, TcpListener, String)>();
    assert!(trace.contains("authentication request destination not allowed"));
    unreachable_before_replay(oauth);
    unreachable_before_replay(app);
}

#[cucumber::when("I execute an authenticated request with an authority in its path")]
fn authority(world: &mut crate::World) {
    let app = world.take::<TcpListener>();
    let login = loopback();
    let project = Project::new(&app);
    let login_host = login.local_addr().unwrap();
    let suite = json!({"kind":"http","id":"widget-check",
        "authentication":[login_identity("user", "operator", json!({"method":"POST","path":"/login","status":200}))],
        "scenarios":[{"id":"work","steps":[read_step("read", &format!("//{login_host}/private"), auth("user", "operator"))]}]
    });
    save_suite(&project, &suite);
    let (_, trace) = read_report(
        project.cli(&[
            "execute",
            "--id",
            "widget-check",
            "--origin",
            &project.url,
            "--auth-origin",
            &format!("http://{login_host}"),
            "--verbose",
        ]),
        2,
    );
    world.put((app, login, trace));
}

#[cucumber::then("manifest validation prevents both login and replay")]
fn check_authority(world: &mut crate::World) {
    let (app, login, trace) = world.take::<(TcpListener, TcpListener, String)>();
    assert!(trace.contains("invalid or unsupported suite manifest"));
    unreachable_before_replay(login);
    unreachable_before_replay(app);
}

#[cucumber::given("a nonblocking loopback endpoint for authenticated replay")]
fn prepare_endpoint(world: &mut crate::World) {
    world.put(loopback());
}
