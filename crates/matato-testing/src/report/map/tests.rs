use crate::{
    contract::{Cleanup, Status},
    evidence::*,
    report::{self, RunSummary, SuiteRow},
};
use serde_json::json;
use std::{fs, os::unix::fs::symlink, path::Path, time::Duration};

const ID: &str = "0123456789abcdef0123456789abcdef";
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2, 0,
    0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0, 3, 1,
    1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
fn html(root: &Path) -> String {
    fs::read_to_string(super::generate(root).unwrap()).unwrap()
}

#[test]
fn snapshot_binds_images_to_owner_and_scope_and_fails_closed_after_changes() {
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
    let rendered = html(root);
    let (first, second) = rendered.split_once("<strong>second</strong>").unwrap();
    assert!(!first.contains("data:image/png"));
    assert!(second.contains("data:image/png;base64,iVBOR"));
    assert!(second.contains("32 ms") && second.contains("42 ms"));
    assert!(second.contains("Enlarge screenshot for open"));
    fs::remove_file(&path).unwrap();
    assert!(html(root).contains("<small>Screenshot unavailable or invalid</small>"));
    fs::write(&path, "<script>bad()</script>").unwrap();
    assert!(!html(root).contains("data:image/png"));
    let mut swapped = PNG.to_vec();
    swapped[45] ^= 1;
    assert!(png(&swapped));
    fs::write(&path, swapped).unwrap();
    assert!(!html(root).contains("data:image/png"));
    let outside = root.join("outside.png");
    fs::write(&outside, PNG).unwrap();
    fs::remove_file(&path).unwrap();
    symlink(outside, path).unwrap();
    assert!(!html(root).contains("data:image/png"));
}

#[test]
fn legacy_browser_rows_require_matching_run_suite_scenario_and_local_link() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let results = root.join(".matato-testing/results");
    let dir = results.join("runs").join(ID);
    fs::create_dir_all(&dir).unwrap();
    let snapshot = json!({"version":1,"run_id":ID,"selector":"shop","status":"pass",
        "runner_error":"</script><script>bad()</script>","suites":[{"id":"shop","status":"pass",
        "scenarios":[{"id":"home","status":"pass"}]}]});
    fs::write(results.join("latest.json"), snapshot.to_string()).unwrap();
    let plain = html(root);
    assert!(plain.contains("No recorded steps"));
    assert!(plain.contains("&lt;/script&gt;&lt;script&gt;bad()"));
    assert!(!plain.contains("<script>bad()"));
    fs::write(dir.join("screenshot-000001.png"), PNG).unwrap();
    let report = format!(
        "# Execution report (version 1)\n\n- Run {ID}: pass; selector: shop; duration: 123 ms\n\n## shop\n### Scenario home: pass\n- Step open (replay): pass; 7 ms; browser: Navigate; screenshot: [screenshot-000001.png](screenshot-000001.png)\n"
    );
    for wrong in [
        report.replace(ID, "other"),
        report.replace("## shop", "## other"),
        report.replace("home:", "wrong:"),
        report.replace("](screenshot", "](../screenshot"),
    ] {
        fs::write(dir.join("report.md"), wrong).unwrap();
        assert!(!html(root).contains("data:image/png"));
    }
    fs::write(dir.join("report.md"), report).unwrap();
    let recovered = html(root);
    assert!(recovered.contains("Only recognized browser steps"));
    assert!(recovered.contains("7 ms") && recovered.contains("data:image/png"));
}
