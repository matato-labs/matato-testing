use crate::scenarios::World;
use crate::{
    contract::{Cleanup, Status},
    evidence::*,
    report::{self, RunSummary, SuiteRow},
};
use cucumber::{given, then, when};
use serde_json::json;
use std::path::PathBuf;
use std::{fs, os::unix::fs::symlink, time::Duration};
use tempfile::TempDir;

const ID: &str = "0123456789abcdef0123456789abcdef";
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1,
    1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[when("I generate the run map")]
fn render(world: &mut World) {
    let path = report::map::generate(world.get::<TempDir>().path()).unwrap();
    world.put(fs::read_to_string(path).unwrap());
}

#[given("two scenarios reference a screenshot owned by the second")]
fn snapshot(world: &mut World) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let mut evidence = Evidence::open(root, ID).unwrap();
    let key = StepKey::new("shop", "second", "open");
    let screenshot = evidence.screenshot(&key, PNG);
    let scenarios = ["first", "second"].map(|id| {
        evidence.record(StepEvidence {
            key: StepKey::new("shop", id, "open"),
            phase: Phase::Replay,
            elapsed: Some(Duration::from_millis(32)),
            status: StepStatus::Pass,
            detail: None,
            expected: None,
            actual: None,
            payload: StepPayload::Browser {
                action: BrowserAction::Navigate,
                screenshot: screenshot.clone(),
            },
        });
        SafeScenarioResult {
            id: SafeLabel::id(id),
            status: StepStatus::Pass,
            elapsed: Some(Duration::from_millis(42)),
            detail: None,
            expected: None,
            actual: None,
            failing_step: None,
        }
    });
    let run = RunSummary {
        run_id: SafeLabel::id(ID),
        selector: SafeLabel::id("shop"),
        verdict: Status::Pass,
        elapsed: Duration::from_millis(84),
        start_revision: None,
        end_revision: None,
        suites: vec![SuiteRow {
            id: SafeLabel::id("shop"),
            binding: None,
            verdict: Some(Status::Pass),
            elapsed: None,
            diagnostic: None,
            cleanup: Cleanup::Passed,
            scenarios: scenarios.into(),
        }],
        diagnostic: None,
        runner_error: None,
    };
    report::finish_latest(root, &run, &evidence).unwrap();
    let path = report::finish(evidence, &run)
        .unwrap()
        .with_file_name("screenshot-000001.png");

    world.put(tmp);
    world.put(path);
}

#[then("only the second scenario shows the screenshot, zoom control and timings")]
fn owner(world: &mut World) {
    let rendered = world.get::<String>();
    let (first, second) = rendered.split_once("<strong>second</strong>").unwrap();
    assert!(!first.contains("data:image/png"));
    assert!(second.contains("data:image/png;base64,iVBOR"));
    assert!(second.contains("32 ms") && second.contains("42 ms"));
    assert!(second.contains("Enlarge screenshot for open"));
}

#[given(expr = "the screenshot is {string}")]
fn change_screenshot(world: &mut World, change: String) {
    let path = world.get::<PathBuf>();
    match change.as_str() {
        "missing" => fs::remove_file(path).unwrap(),
        "script text" => fs::write(path, "<script>bad()</script>").unwrap(),
        "a different PNG" => {
            let mut swapped = PNG.to_vec();
            swapped[45] ^= 1;
            assert!(png(&swapped));
            fs::write(path, swapped).unwrap();
        }
        "a symlink" => {
            let outside = world.get::<TempDir>().path().join("outside.png");
            fs::write(&outside, PNG).unwrap();
            fs::remove_file(path).unwrap();
            symlink(outside, path).unwrap();
        }
        _ => panic!("unknown screenshot change: {change}"),
    }
}

#[then("the map reports an unavailable screenshot")]
fn unavailable(world: &mut World) {
    assert!(
        world
            .get::<String>()
            .contains("<small>Screenshot unavailable or invalid</small>")
    );
}

#[then("the map embeds no screenshot")]
fn hidden(world: &mut World) {
    assert!(!world.get::<String>().contains("data:image/png"));
}

#[given("a legacy run with a script in its runner error")]
fn legacy(world: &mut World) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let results = root.join(".matato-testing/results");
    let dir = results.join("runs").join(ID);
    fs::create_dir_all(&dir).unwrap();
    let snapshot = json!({"version":1,"run_id":ID,"selector":"shop","status":"pass",
        "runner_error":"</script><script>bad()</script>","suites":[{"id":"shop","status":"pass",
        "scenarios":[{"id":"home","status":"pass"}]}]});
    fs::write(results.join("latest.json"), snapshot.to_string()).unwrap();

    world.put(tmp);
    world.put(dir);
}

#[then("the map shows no recorded steps and escapes the runner error")]
fn escaped(world: &mut World) {
    let plain = world.get::<String>();
    assert!(plain.contains("No recorded steps"));
    assert!(plain.contains("&lt;/script&gt;&lt;script&gt;bad()"));
    assert!(!plain.contains("<script>bad()"));
}

#[given(expr = "a legacy browser report with {string}")]
fn legacy_report(world: &mut World, case: String) {
    let dir = world.get::<PathBuf>();
    fs::write(dir.join("screenshot-000001.png"), PNG).unwrap();
    let report = format!(
        "# Execution report (version 1)\n\n- Run {ID}: pass; selector: shop; duration: 123 ms\n\n## shop\n### Scenario home: pass\n- Step open (replay): pass; 7 ms; browser: Navigate; screenshot: [screenshot-000001.png](screenshot-000001.png)\n"
    );

    let report = match case.as_str() {
        "a different run" => report.replace(ID, "other"),
        "a different suite" => report.replace("## shop", "## other"),
        "a different scenario" => report.replace("home:", "wrong:"),
        "a parent link" => report.replace("](screenshot", "](../screenshot"),
        "matching identifiers and a local link" => report,
        _ => panic!("unknown report case: {case}"),
    };
    fs::write(dir.join("report.md"), report).unwrap();
}

#[then("the map recovers the recognized browser step, duration and screenshot")]
fn recovered(world: &mut World) {
    let recovered = world.take::<String>();
    assert!(recovered.contains("Only recognized browser steps"));
    assert!(recovered.contains("7 ms") && recovered.contains("data:image/png"));
}
