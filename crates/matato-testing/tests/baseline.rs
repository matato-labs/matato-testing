use matato_testing::{
    baseline::{is_regression, publish_baseline, revision},
    contract::{Cleanup, RunReport, ScenarioResult, Status, VERSION},
    report,
};
use std::{fs, io::Read, path::Path, process::Command};

const SUITE: &str = "order-flow";
const PROFILE: &str = "local";
const TESTS: &str = ".matato-testing/suites/order-flow/tests";
const LATEST: &str = ".matato-testing/results/order-flow/latest.json";
const BASELINE: &str = ".matato-testing/results/order-flow/baseline/main.json";

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Baseline Test",
            "-c",
            "user.email=baseline@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
}

fn repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contract/valid");
    for path in [
        ".matato-testing/project.json",
        ".matato-testing/suites/order-flow/suite.json",
        ".matato-testing/suites/order-flow/plan.md",
        "recipes/not-run.sh",
    ] {
        let destination = root.join(path);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(fixture.join(path), destination).unwrap();
    }
    fs::write(
        root.join(".gitignore"),
        b"/.matato-testing/results/\n*.local\n",
    )
    .unwrap();
    git(root, &["init", "-b", "main"]);
    git(root, &["add", "."]);
    git(root, &["commit", "-m", "reviewed suite"]);
    repo
}

fn run(root: &Path, verdict: Status) -> RunReport {
    let start_revision = revision(root, SUITE, PROFILE).unwrap();
    let scenarios = [
        ("order.placed", Status::Pass),
        ("order.payment-declined", verdict),
    ]
    .map(|(scenario_id, status)| ScenarioResult {
        version: VERSION,
        scenario_id: scenario_id.into(),
        status,
        detail: None,
        failing_step: None,
        expected: None,
        actual: None,
    });
    RunReport {
        version: VERSION,
        suite_id: SUITE.into(),
        profile_id: PROFILE.into(),
        target_url: None,
        start_revision,
        end_revision: revision(root, SUITE, PROFILE).unwrap(),
        status: verdict,
        runtime_error: None,
        cleanup: Cleanup::Passed,
        scenarios: scenarios.into(),
    }
}

fn reject(root: &Path, previous: &[u8], cause: &str) {
    let error = publish_baseline(root, SUITE).unwrap_err();
    assert!(error.contains(cause), "expected {cause:?}, got {error:?}");
    assert_eq!(fs::read(root.join(BASELINE)).unwrap(), previous);
}

fn published(root: &Path) -> Vec<u8> {
    report::write_latest(root, &run(root, Status::Pass)).unwrap();
    publish_baseline(root, SUITE).unwrap();
    fs::read(root.join(BASELINE)).unwrap()
}

#[test]
fn writing_a_run_is_isolated_and_explicit_publish_replaces_atomically() {
    let repo = repo();
    let root = repo.path();
    assert!(!root.join(BASELINE).exists());
    let old = published(root);
    let mut previous_reader = fs::File::open(root.join(BASELINE)).unwrap();
    report::write_latest(root, &run(root, Status::Fail)).unwrap();
    assert_eq!(fs::read(root.join(BASELINE)).unwrap(), old);
    publish_baseline(root, SUITE).unwrap();
    let new = fs::read(root.join(BASELINE)).unwrap();
    assert_ne!(new, old);
    assert_eq!(new, fs::read(root.join(LATEST)).unwrap());
    let mut previous = Vec::new();
    previous_reader.read_to_end(&mut previous).unwrap();
    assert_eq!(previous, old);
    assert_eq!(
        fs::read_dir(root.join(BASELINE).parent().unwrap())
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn refuses_dirty_non_main_and_changed_head_at_publication() {
    let repo = repo();
    let root = repo.path();
    let old = published(root);
    let script = root.join("recipes/not-run.sh");
    let original = fs::read(&script).unwrap();
    fs::write(&script, b"changed recipe").unwrap();
    reject(root, &old, "current revision");
    fs::write(&script, original).unwrap();
    git(root, &["branch", "candidate"]);
    git(root, &["symbolic-ref", "HEAD", "refs/heads/candidate"]);
    reject(root, &old, "current revision");
    git(root, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    git(root, &["commit", "--allow-empty", "-m", "new revision"]);
    reject(root, &old, "current revision");
}

#[test]
fn captures_untracked_and_ignored_harness_inputs_at_run_and_publish() {
    let repo = repo();
    let root = repo.path();
    let old = published(root);
    fs::create_dir_all(root.join(TESTS)).unwrap();
    for file in ["extra.sh", "extra.local"] {
        let extra = root.join(TESTS).join(file);
        fs::write(&extra, b"unreviewed input").unwrap();
        let recorded = run(root, Status::Pass);
        assert!(!recorded.start_revision.clean && !recorded.end_revision.clean);
        reject(root, &old, "committed harness inputs");
        report::write_latest(root, &recorded).unwrap();
        fs::remove_file(extra).unwrap();
        assert!(revision(root, SUITE, PROFILE).unwrap().clean);
        reject(root, &old, "recorded revisions");
        fs::write(root.join(LATEST), &old).unwrap();
    }
}

#[test]
fn ignored_command_outside_the_suite_is_not_a_committed_input() {
    let repo = repo();
    let root = repo.path();
    let old = published(root);
    fs::write(
        root.join(".gitignore"),
        b"/.matato-testing/results/\n/recipes/\n",
    )
    .unwrap();
    git(root, &["rm", "--cached", "recipes/not-run.sh"]);
    git(root, &["add", ".gitignore"]);
    git(root, &["commit", "-m", "ignore the executable"]);
    let mut run = run(root, Status::Pass);
    assert!(!run.start_revision.clean && !run.end_revision.clean);
    run.start_revision.clean = true;
    run.end_revision.clean = true;
    report::write_latest(root, &run).unwrap();
    reject(root, &old, "committed harness inputs");
}

#[test]
fn rejects_incomplete_or_inconsistent_recorded_evidence() {
    let repo = repo();
    let root = repo.path();
    let old = published(root);
    let original: serde_json::Value = serde_json::from_slice(&old).unwrap();
    let mut run = run(root, Status::Pass);
    run.scenarios.swap(0, 1);
    report::write_latest(root, &run).unwrap();
    reject(root, &old, "scenario IDs and order");
    run.scenarios.pop();
    report::write_latest(root, &run).unwrap();
    reject(root, &old, "scenario IDs and order");

    for (field, value, cause) in [
        (
            "/end_revision/commit",
            "1000000000000000000000000000000000000000".into(),
            "recorded revisions",
        ),
        (
            "/start_revision/branch",
            "candidate".into(),
            "recorded revisions",
        ),
        ("/profile_id", "missing".into(), "unknown profile"),
        ("/profile_id", "already-running".into(), "cleanup state"),
        ("/cleanup", "not_required".into(), "cleanup state"),
        ("/status", "fail".into(), "aggregate"),
    ] {
        let mut forged = original.clone();
        *forged.pointer_mut(field).unwrap() = value;
        fs::write(root.join(LATEST), serde_json::to_vec(&forged).unwrap()).unwrap();
        reject(root, &old, cause);
    }
    let mut incomplete = original;
    incomplete.as_object_mut().unwrap().remove("end_revision");
    fs::write(root.join(LATEST), serde_json::to_vec(&incomplete).unwrap()).unwrap();
    reject(root, &old, "end_revision");
}

#[cfg(unix)]
#[test]
fn failed_publication_does_not_follow_a_baseline_symlink() {
    let repo = repo();
    let root = repo.path();
    let old = published(root);
    let outside = tempfile::tempdir().unwrap();
    let previous = outside.path().join("previous.json");
    fs::rename(root.join(BASELINE), &previous).unwrap();
    std::os::unix::fs::symlink(&previous, root.join(BASELINE)).unwrap();
    report::write_latest(root, &run(root, Status::Fail)).unwrap();
    reject(root, &old, "no symlinks");
    assert_eq!(fs::read(&previous).unwrap(), old);
    assert!(
        fs::symlink_metadata(root.join(BASELINE))
            .unwrap()
            .is_symlink()
    );
}

#[test]
fn only_matching_assertions_at_a_suitable_revision_can_regress() {
    let repo = repo();
    let root = repo.path();
    let baseline: RunReport = serde_json::from_slice(&published(root)).unwrap();
    let mut current = run(root, Status::Fail);
    let scenario = "order.payment-declined";
    assert_eq!(is_regression(&baseline, &current, scenario), Some(true));
    assert_eq!(
        is_regression(&baseline, &current, "order.placed"),
        Some(false)
    );
    assert_eq!(is_regression(&baseline, &current, "order.cancelled"), None);
    current.profile_id = "already-running".into();
    current.cleanup = Cleanup::NotRequired;
    assert_eq!(is_regression(&baseline, &current, scenario), None);
    git(root, &["commit", "--allow-empty", "-m", "new revision"]);
    assert_eq!(
        is_regression(&baseline, &run(root, Status::Fail), scenario),
        None
    );
}
