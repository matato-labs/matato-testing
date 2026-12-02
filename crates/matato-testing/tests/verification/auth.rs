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

fn oauth_exchange(listener: TcpListener) {
    let mut stream = accept(&listener, "POST /token");
    let (headers, body) = read_request(&mut stream, "POST /token");
    assert!(!headers.contains_key("authorization"));
    assert_eq!(headers["content-type"], "application/x-www-form-urlencoded");
    assert_eq!(
        body,
        b"grant_type=client_credentials&client_secret=form+credential%2B%26%3D%25%C3%A9"
    );
    send_response(stream, 200, "", r#"{"access_token":"billing-token"}"#);
    unreachable_before_replay(listener);
}

#[test]
fn endpoint_token_is_shared_across_scenarios_but_selection_only_loads_its_identities() {
    let app = loopback();
    let oauth = loopback();
    let project = Project::new(&app);
    let login = login_identity(
        "client",
        "billing",
        json!({
            "method":"POST","url":format!("http://{}/token",oauth.local_addr().unwrap()),"status":200,
            "form":[["grant_type","client_credentials"],["client_secret",{"env":"MATATO_OAUTH_SECRET"}]]
        }),
    );
    let suite = json!({"version":5,"kind":"http","id":"widget-check","base_url":project.url,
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
    for (selector, full) in [("widget-check", true), ("first", false)] {
        let oauth = oauth.try_clone().unwrap();
        let login = thread::spawn(move || oauth_exchange(oauth));
        let app = app.try_clone().unwrap();
        let server = thread::spawn(move || {
            let calls = [
                ("GET /first", "Bearer billing-token", 200),
                ("DELETE /owned", "Bearer cleanup-token", 204),
                ("GET /second", "Bearer billing-token", 401),
                ("GET /owner", "Bearer owner-token", 200),
            ];
            for (line, bearer, status) in calls.into_iter().take(if full { 4 } else { 2 }) {
                let mut stream = accept(&app, line);
                assert_eq!(read_request(&mut stream, line).0["authorization"], bearer);
                send_response(stream, status, "", "");
            }
        });
        let mut command = project.cli_command(&["execute", selector, "--verbose"]);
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
        assert_eq!(
            report
                .matches("Authentication widget-check/client/billing (setup): pass")
                .count(),
            1
        );
        let snapshot: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            snapshot["suites"][0]["scenarios"].as_array().unwrap().len(),
            if full { 2 } else { 1 }
        );
        assert_eq!(snapshot["suites"][0]["cleanup"], "passed");
    }
    unreachable_before_replay(oauth);
    unreachable_before_replay(app);
}

#[test]
fn bad_suite_setup_skips_steps_and_cleanup_while_other_suites_run() {
    let listener = loopback();
    let project = Project::new(&listener);
    let suite = json!({"version":5,"kind":"http","id":"widget-check","base_url":project.url,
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
        &json!({"version":5,"kind":"http","id":"z-health","base_url":project.url,
            "scenarios":[{"id":"z-health","steps":[{"id":"check","method":"GET","path":"/health","status":200}]}]
        }),
    );
    let server = fixture(listener.try_clone().unwrap(), vec![HEALTH], |_| {});
    let output = project
        .cli_command(&["execute", "*", "--verbose"])
        .env_remove("MATATO_UNSET_TEST_TOKEN")
        .output()
        .unwrap();
    let (path, trace) = read_report(output, 2);
    server.join().unwrap();
    assert!(trace.contains("Authentication widget-check/user/missing (setup): blocked"));
    assert!(trace.contains("Step widget-check/work/delete (cleanup): not_run"));
    let snapshot: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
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

#[test]
fn login_redirects_and_invalid_tokens_block_without_bearer_traffic() {
    let app = loopback();
    let login = loopback();
    let project = Project::new(&app);
    save_suite(
        &project,
        &json!({"version":5,"kind":"http","id":"widget-check","base_url":project.url,
            "authentication":[login_identity("user", "operator", json!({"method":"POST",
                "url":format!("http://{}/token",login.local_addr().unwrap()),"status":200}))],
            "scenarios":[{"id":"work","steps":[read_step("read", "/work", auth("user", "operator"))]}]
        }),
    );
    for (code, diagnostic) in [
        (307, "unexpected HTTP status"),
        (200, "token missing or invalid"),
    ] {
        let login = login.try_clone().unwrap();
        let location = format!("Location: {}trap\r\n", project.url);
        let server = thread::spawn(move || {
            let stream = accept_request(&login, "POST /token");
            send_response(
                stream,
                code,
                &location,
                r#"{"access_token":"invalid secret value"}"#,
            );
        });
        let (path, trace) = read_report(project.cli(&["execute", "widget-check", "--verbose"]), 2);
        server.join().unwrap();
        let snapshot = fs::read_to_string(path).unwrap();
        assert!(trace.contains(diagnostic) && snapshot.contains(diagnostic));
        assert!(
            !trace.contains("invalid secret value") && !snapshot.contains("invalid secret value")
        );
    }
    unreachable_before_replay(app);
    unreachable_before_replay(login);
}

#[test]
fn an_absolute_bearer_request_cannot_send_to_the_old_origin_after_override() {
    let original = loopback();
    let target = loopback();
    let project = Project::new(&original);
    save_suite(
        &project,
        &json!({"version":5,"kind":"http","id":"widget-check","base_url":project.url,
            "authentication":[login_identity("user", "operator", json!({"method":"POST","path":"/login","status":200}))],
            "scenarios":[{"id":"work","steps":[{"id":"read","method":"GET","status":200,
                 "url":format!("{}private",project.url),"auth":auth("user", "operator")}]}]
        }),
    );
    let (_, trace) = read_report(
        project.cli(&[
            "execute",
            "widget-check",
            "--url",
            &format!("http://{}", target.local_addr().unwrap()),
            "--verbose",
        ]),
        2,
    );
    assert!(trace.contains("destination not allowed"));
    unreachable_before_replay(original);
    unreachable_before_replay(target);
}
