use super::*;

const CLEAN: &str = r#"{"fixture":"widgets","state":"empty","synthetic":true}"#;
const DIRTY: &str = r#"{"fixture":"widgets","state":"dirty","synthetic":true}"#;
const PAGE: &str = r#"<!doctype html><h1 data-testid="heading">Synthetic widgets</h1>"#;

fn draft(project: &Project) -> Value {
    let manifest = json!({"kind":"browser","id":"widget-check","origin":project.url,
    "fixture":"widgets","fixture_check_path":"/state","scenarios":[{"id":"widget","steps":[
        {"id":"home","action":"navigate","path":"/"},
        {"id":"heading","action":"assert_text","selector":{"test_id":"heading"},"text":"Synthetic widgets"}
    ]}]});
    project.policy(json!({"url":project.url,"browser":{"fixture":"widgets","fixture_check_path":"/state","get":["/"]}}));
    json!({"id":"widget-check","revision":1,"plan":"Read synthetic page and check fixture state before and after.",
        "binding":{"kind":"browser","url":project.url,"fixture":"widgets"},"files":{"suite.json":{"content":manifest.to_string()}}})
}

fn fixture(listener: TcpListener, replies: Vec<(&'static str, &'static str)>) -> JoinHandle<()> {
    listener.set_nonblocking(true).unwrap();
    thread::spawn(move || {
        for (path, body) in replies {
            let request = format!("GET {path}");
            let mut stream = accept_request(&listener, &request);
            let kind = if path == "/state" {
                "application/json"
            } else {
                "text/html"
            };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    })
}

#[cucumber::when("I verify the browser draft under each fixture state and replay its saved suite")]
fn browser_verification(world: &mut crate::World) {
    let listener = world.take::<TcpListener>();
    let project = Project::new(&listener);
    let draft = draft(&project);
    let mut changed = draft.clone();
    change_manifest(&mut changed, |m| {
        m["scenarios"][0]["steps"][0]["path"] = json!("/other")
    });
    let (_, report) = project.verify(&project.stage(&changed), 2);
    let mut attempts = Vec::new();
    attempts.push((report, project.path(SUITE).exists()));
    let mut replies = vec![
        ("/state", DIRTY),
        ("/state", CLEAN),
        ("/", PAGE),
        ("/state", DIRTY),
    ];
    replies.extend([("/state", CLEAN), ("/", PAGE), ("/state", CLEAN)].repeat(3));
    // A same-origin asset outside the operator's page scope must never reach
    // the fixture, including on later saved replay.
    replies.extend([
        ("/state", CLEAN),
        (
            "/",
            concat!(
                "<!doctype html><h1 data-testid=heading>Synthetic widgets</h1>",
                "<img src=/unlisted-asset>"
            ),
        ),
        ("/state", CLEAN),
    ]);
    let server = fixture(listener, replies);
    let (_, report) = project.verify(&project.stage(&draft), 2);
    attempts.push((report, project.path(SUITE).exists()));
    let (_, report) = project.verify(&project.stage(&draft), 2);
    attempts.push((report, project.path(SUITE).exists()));
    changed = draft.clone();
    change_manifest(&mut changed, |m| {
        m["scenarios"][0]["steps"][1]["text"] = json!("wrong")
    });
    let (_, report) = project.verify(&project.stage(&changed), 1);
    attempts.push((report, project.path(SUITE).exists()));
    let (_, report) = project.verify(&project.stage(&draft), 0);
    world.put((attempts, report));
    fs::remove_file(project.path("fixture.json")).unwrap();
    let execute = || {
        project.cli(&[
            "execute",
            "--id",
            "widget-check",
            "--url",
            &project.url,
            "--fixture",
            "widgets",
            "--verbose",
        ])
    };
    let (latest, report) = read_report(execute(), 0);
    let latest: Value = serde_json::from_slice(&fs::read(latest).unwrap()).unwrap();
    let blocked = execute();
    world.put((project, latest, report, blocked, server));
}

#[cucumber::then("the saved replay records screenshots and blocks the unlisted asset")]
fn check_browser_verification(world: &mut crate::World) {
    let (project, latest, report, blocked, server) =
        world.take::<(Project, Value, String, Output, JoinHandle<()>)>();
    let (attempts, success) = world.take::<(Vec<(String, bool)>, String)>();
    {
        let (report, published) = &attempts[0];
        assert!(report.contains("operator fixture policy"));
        assert!(!published);
        let (report, published) = &attempts[1];
        assert!(report.contains("fixture-proof (setup): blocked"));
        assert!(!published);
        let (report, published) = &attempts[2];
        assert!(
            report.contains("browser-cleanup (cleanup): pass"),
            "{report}"
        );
        assert!(
            report.contains("fixture-cleanup (cleanup): blocked"),
            "{report}"
        );
        assert!(!published);
        let (report, published) = &attempts[3];
        assert!(report.contains("Scenario widget: fail"));
        assert!(report.contains("fixture-cleanup (cleanup): pass"));
        assert!(!published);
    }
    assert!(success.contains("fixture-cleanup (cleanup): pass"));
    assert!(report.contains("fixture-cleanup (cleanup): pass"));
    let run_id = latest["run_id"].as_str().unwrap();
    let dir = project.path(".matato-testing/results/runs").join(run_id);
    assert!(report.contains(&format!("Screenshot report: {:?}", dir.join("report.md"))));
    assert!(dir.join("screenshot-000001.png").is_file());
    assert!(dir.join("screenshot-000002.png").is_file());
    let (_, report) = read_report(blocked, 2);
    assert!(report.contains("Scenario widget: blocked"));
    assert!(!report.contains("Screenshot report:"));
    assert!(report.contains("fixture-cleanup (cleanup): pass"));
    server.join().unwrap();
}
