use matato_testing::{
    contract::{Cleanup, Revision, RunReport, ScenarioResult, Status, VERSION},
    report,
};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const SUITE: &str = "order-flow";
const ARTIFACTS: &str = ".matato-testing/results/order-flow";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn result(id: &str, status: Status, detail: Option<&str>) -> ScenarioResult {
    ScenarioResult {
        version: VERSION,
        scenario_id: id.into(),
        status,
        detail: detail.map(str::to_owned),
        failing_step: None,
        expected: None,
        actual: None,
    }
}

fn failed() -> ScenarioResult {
    ScenarioResult {
        failing_step: Some("verify-rejection".into()),
        expected: Some("declined".into()),
        actual: Some("confirmed".into()),
        ..result("order.payment-declined", Status::Fail, None)
    }
}

fn run(scenarios: Vec<ScenarioResult>, cleanup: Cleanup, runtime_error: Option<&str>) -> RunReport {
    let revision = || Revision {
        commit: COMMIT.into(),
        branch: Some("main".into()),
        clean: true,
    };
    RunReport {
        version: VERSION,
        suite_id: SUITE.into(),
        profile_id: "local".into(),
        target_url: None,
        start_revision: revision(),
        end_revision: revision(),
        status: report::aggregate(&scenarios, runtime_error),
        runtime_error: runtime_error.map(str::to_owned),
        cleanup,
        scenarios,
    }
}

fn passed() -> ScenarioResult {
    result("order.placed", Status::Pass, None)
}

fn blocked() -> ScenarioResult {
    result(
        "order.cancelled",
        Status::Blocked,
        Some("fixture unavailable"),
    )
}

#[test]
fn records_business_verdicts_and_lifecycle_outcomes() {
    let cases = [
        (
            "pass",
            run(vec![passed()], Cleanup::Passed, None),
            0,
            "cleanup: passed",
        ),
        (
            "fail",
            run(vec![failed()], Cleanup::Passed, None),
            1,
            "step=\"verify-rejection\"; expected=\"declined\"; actual=\"confirmed\"",
        ),
        (
            "blocked",
            run(vec![blocked()], Cleanup::NotRequired, None),
            2,
            "detail=\"fixture unavailable\"",
        ),
        (
            "mixed",
            run(
                vec![
                    passed(),
                    result("order.payment-declined", Status::Fail, None),
                    blocked(),
                ],
                Cleanup::Passed,
                None,
            ),
            2,
            "1 passed, 1 failed, 1 blocked",
        ),
        (
            "setup-failure",
            run(
                vec![result(
                    "order.placed",
                    Status::Blocked,
                    Some("target not ready"),
                )],
                Cleanup::Passed,
                Some("readiness: target not ready"),
            ),
            2,
            "readiness: target not ready",
        ),
        (
            "cleanup-failure",
            run(vec![passed()], Cleanup::Failed, Some("stop: exit 1")),
            2,
            "cleanup: failed\n  runtime: \"stop: exit 1\"",
        ),
    ];
    let root = tempfile::tempdir().unwrap();
    for (name, run, code, diagnostic) in cases {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/fixtures/report/{name}.json"));
        let golden: Value = serde_json::from_slice(&fs::read(fixture).unwrap()).unwrap();
        report::write_latest(root.path(), &run).unwrap();
        let stored = fs::read(root.path().join(ARTIFACTS).join("latest.json")).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&stored).unwrap(),
            golden,
            "{name}"
        );
        assert_eq!(stored, report::json(&run).unwrap().as_bytes(), "{name}");
        let read = report::read_latest(root.path(), SUITE).unwrap();
        assert_eq!(read.status.exit_code(), code, "{name}");
        let summary = report::terminal_summary(&read);
        assert!(summary.contains(diagnostic), "{summary}");
        if name != "fail" {
            assert!(
                !summary.contains("expected=") && !summary.contains("actual="),
                "{summary}"
            );
        }
    }
}

#[test]
fn rejects_invalid_reports_without_replacing_latest() {
    let root = tempfile::tempdir().unwrap();
    let mut run = run(vec![passed()], Cleanup::Passed, None);
    report::write_latest(root.path(), &run).unwrap();
    let path = root.path().join(ARTIFACTS).join("latest.json");
    let old = fs::read(&path).unwrap();
    run.cleanup = Cleanup::Failed;
    let err = report::write_latest(root.path(), &run).unwrap_err();
    assert!(
        err.contains("cleanup") && err.contains("runtime_error"),
        "{err}"
    );
    assert_eq!(fs::read(&path).unwrap(), old);

    let value: Value = serde_json::from_slice(&old).unwrap();
    for (field, replacement, expected) in [
        ("version", 2.into(), "version"),
        ("suite_id", "other-suite".into(), "suite ID"),
        ("profile_id", "../local".into(), "invalid ID"),
        ("status", "fail".into(), "aggregate"),
        ("scenarios", serde_json::json!([]), "scenario results"),
        (
            "scenarios",
            serde_json::json!([value["scenarios"][0], value["scenarios"][0]]),
            "duplicate",
        ),
    ] {
        let mut invalid = value.clone();
        invalid[field] = replacement;
        fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
        let err = report::read_latest(root.path(), SUITE).unwrap_err();
        assert!(err.contains(expected), "{field}: {err}");
    }
    let mut missing = value;
    missing.as_object_mut().unwrap().remove("cleanup");
    fs::write(&path, serde_json::to_vec(&missing).unwrap()).unwrap();
    assert!(
        report::read_latest(root.path(), SUITE)
            .unwrap_err()
            .contains("cleanup")
    );
}

#[cfg(unix)]
#[test]
fn replaces_latest_without_mutating_open_files_or_baseline() {
    use std::io::Read;
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join(ARTIFACTS);
    fs::create_dir_all(dir.join("baseline")).unwrap();
    let baseline = dir.join("baseline/main.json");
    let latest = dir.join("latest.json");
    fs::write(&baseline, b"published baseline").unwrap();
    fs::hard_link(&baseline, &latest).unwrap();
    let mut old_handle = fs::File::open(latest).unwrap();
    report::write_latest(root.path(), &run(vec![passed()], Cleanup::Passed, None)).unwrap();
    assert_eq!(
        report::read_latest(root.path(), SUITE).unwrap().status,
        Status::Pass
    );
    let mut old = Vec::new();
    old_handle.read_to_end(&mut old).unwrap();
    assert_eq!(old, b"published baseline");
    assert_eq!(fs::read(baseline).unwrap(), old);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
}

#[cfg(unix)]
#[test]
fn refuses_artifact_symlinks_without_touching_their_targets() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    let sentinel = outside.path().join("sentinel");
    fs::write(&sentinel, b"unchanged").unwrap();
    let run = run(vec![passed()], Cleanup::Passed, None);
    for path in [
        ".matato-testing",
        ".matato-testing/results",
        ARTIFACTS,
        ".matato-testing/results/order-flow/latest.json",
    ] {
        let root = tempfile::tempdir().unwrap();
        let link = root.path().join(path);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        symlink(
            if path.ends_with(".json") {
                &sentinel
            } else {
                outside.path()
            },
            &link,
        )
        .unwrap();
        assert!(
            report::write_latest(root.path(), &run)
                .unwrap_err()
                .contains("no symlinks")
        );
        assert!(
            report::read_latest(root.path(), SUITE)
                .unwrap_err()
                .contains("no symlinks")
        );
        assert!(fs::symlink_metadata(link).unwrap().is_symlink());
    }
    assert_eq!(fs::read(&sentinel).unwrap(), b"unchanged");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(root)
        .args([
            "-c",
            "user.name=Report Test",
            "-c",
            "user.email=report@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().into()
}

#[test]
fn provenance_distinguishes_clean_dirty_and_detached_checkouts() {
    if let Some(root) = std::env::var_os("MATATO_REPORT_TEST_ROOT") {
        let revision = report::revision(Path::new(&root)).unwrap();
        assert!(revision.clean);
        assert_eq!(revision.branch.as_deref(), Some("main"));
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    assert!(report::revision(root).is_err());
    git(root, &["init", "-b", "main"]);
    assert!(report::revision(root).is_err());
    fs::write(root.join(".gitignore"), b"/.matato-testing/results/\n").unwrap();
    git(root, &["add", ".gitignore"]);
    git(root, &["commit", "-m", "initial"]);
    report::write_latest(root, &run(vec![passed()], Cleanup::Passed, None)).unwrap();
    let clean = report::revision(root).unwrap();
    assert_eq!(clean.commit, git(root, &["rev-parse", "HEAD"]));
    assert_eq!(clean.branch.as_deref(), Some("main"));
    assert!(clean.clean);
    let probe = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "provenance_distinguishes_clean_dirty_and_detached_checkouts",
        ])
        .env("MATATO_REPORT_TEST_ROOT", root)
        .env("GIT_DIR", root.join("wrong-git-dir"))
        .env("GIT_WORK_TREE", root.join("wrong-worktree"))
        .env("GIT_INDEX_FILE", root.join("wrong-index"))
        .output()
        .unwrap();
    assert!(probe.status.success(), "{probe:?}");
    assert!(report::revision(&root.join(ARTIFACTS)).is_err());
    fs::write(root.join("untracked"), b"evidence").unwrap();
    assert!(!report::revision(root).unwrap().clean);
    fs::remove_file(root.join("untracked")).unwrap();
    git(root, &["switch", "--detach"]);
    let detached = report::revision(root).unwrap();
    assert_eq!(
        detached,
        Revision {
            branch: None,
            ..clean
        }
    );
    fs::write(root.join(".gitignore"), b"new contents").unwrap();
    git(root, &["add", ".gitignore"]);
    assert!(!report::revision(root).unwrap().clean);
}

#[cfg(target_os = "linux")]
mod execute_reports {
    use super::*;
    use matato_testing::evidence::*;
    use report::{BindingLabel, RunSummary, SuiteRow};
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        time::Duration,
    };

    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0,
        3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    fn summary(id: &str, verdict: Status) -> RunSummary {
        RunSummary {
            run_id: SafeLabel::id(id),
            selector: SafeLabel::selector("*"),
            verdict,
            elapsed: Duration::from_millis(17),
            start_revision: None,
            end_revision: None,
            suites: Vec::new(),
            diagnostic: None,
            runner_error: None,
        }
    }

    fn step(id: &str, status: StepStatus, payload: StepPayload) -> StepEvidence {
        StepEvidence {
            key: StepKey::new(SUITE, "order.placed", id),
            phase: Phase::Replay,
            elapsed: Some(Duration::from_millis(9)),
            status,
            detail: None,
            expected: None,
            actual: None,
            payload,
        }
    }

    #[test]
    fn fresh_human_reports_keep_verdicts_and_safe_diagnostics() {
        let root = tempfile::tempdir().unwrap();
        for (verdict, label) in [
            (Status::Pass, "pass"),
            (Status::Fail, "fail"),
            (Status::Blocked, "blocked"),
        ] {
            let id = new_run_id().unwrap();
            let mut evidence = Evidence::open(root.path(), &id).unwrap();
            let mut run = summary(&id, verdict);
            let mut row = SuiteRow {
                id: SafeLabel::id(SUITE),
                binding: Some(BindingLabel::Http),
                verdict: Some(verdict),
                elapsed: None,
                diagnostic: None,
                cleanup: Cleanup::Passed,
                scenarios: Vec::new(),
            };
            if verdict == Status::Blocked {
                row.cleanup = Cleanup::NotRequired;
                row.diagnostic = Some(Diagnostic::FixtureUnavailable);
            } else {
                let mut ignored = result(
                    "order.placed",
                    verdict,
                    Some("\x1b[31m<script>synthetic-secret</script>"),
                );
                ignored.failing_step =
                    (verdict == Status::Fail).then(|| "[secret](https://example.invalid)".into());
                row.scenarios
                    .push(SafeScenarioResult::from_verified_recipe(&ignored, None));
                let mut observed = step(
                    "create-order",
                    verdict.into(),
                    StepPayload::Http {
                        request: Some(HttpRequest::observed(
                            "POST",
                            "/order/synthetic-secret?token=synthetic-secret",
                            SafeHeaders::default(),
                            SafeValue::bytes(Some(24), false),
                        )),
                        response: Some(HttpResponse {
                            status: 201,
                            headers: SafeHeaders::default(),
                            body: SafeValue::Truncated,
                        }),
                    },
                );
                if verdict == Status::Fail {
                    observed.detail = Some(SafeValue::Diagnostic(Diagnostic::AssertionMismatch));
                    observed.expected = Some(SafeValue::Number(409));
                    observed.actual = Some(SafeValue::Number(201));
                }
                evidence.record(observed);
                if verdict == Status::Fail {
                    evidence.record(StepEvidence::not_run(
                        StepKey::new(SUITE, "order.placed", "verify-order"),
                        Phase::Replay,
                    ));
                }
            }
            run.suites.push(row);
            let terminal = report::terminal_run(&run, Some(&evidence));
            let path = report::finish(evidence, &run).unwrap();
            assert!(report::terminal_report(Ok(&path)).contains(&id));
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(path.parent().unwrap())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            let markdown = fs::read_to_string(path).unwrap();
            assert!(markdown.starts_with("# Execution report (version 1)"));
            for rendered in [terminal, markdown] {
                assert!(rendered.contains(&format!("Run {id}: {label}")));
                assert!(rendered.contains("17 ms"));
                assert!(
                    !rendered.contains("synthetic-secret") && !rendered.contains("example.invalid")
                );
                assert!(!rendered.contains('<') && !rendered.contains('\x1b'));
                if verdict == Status::Blocked {
                    assert!(rendered.contains("fixture unavailable"));
                    assert!(!rendered.contains("request:"));
                } else {
                    assert!(rendered.contains("path masked, 2 segments"));
                    assert!(rendered.contains("redacted (24 bytes)"));
                    assert!(rendered.contains("body: truncated"));
                }
                if verdict == Status::Fail {
                    assert!(rendered.contains("expected: 409; actual: 201"));
                    assert!(rendered.contains(
                        "verify-order (replay): not_run; evidence missing: not attempted"
                    ));
                }
            }
        }
        assert_eq!(
            fs::read_dir(root.path().join(".matato-testing/results/runs"))
                .unwrap()
                .count(),
            3
        );
    }

    #[test]
    fn attachments_are_local_completed_run_and_step_evidence_only() {
        let root = tempfile::tempdir().unwrap();
        let id = new_run_id().unwrap();
        let mut evidence = Evidence::open(root.path(), &id).unwrap();
        let mut shot = |id, png: &[u8]| {
            let key = StepKey::new(SUITE, "order.placed", id);
            let artifact = evidence.screenshot(&key, png);
            evidence.record(step(
                id,
                StepStatus::Pass,
                StepPayload::Browser {
                    action: BrowserAction::Click,
                    screenshot: artifact.clone(),
                },
            ));
            artifact
        };
        assert!(matches!(shot("click", PNG), Artifact::Link(_)));
        let removed = shot("next-click", PNG);
        assert!(matches!(
            shot("invalid", b"<script>synthetic</script>"),
            Artifact::Missing(MissingReason::InvalidPng)
        ));
        assert!(matches!(
            shot("large", &vec![0; 2 * 1024 * 1024 + 1]),
            Artifact::Missing(MissingReason::Budget)
        ));
        let dir = root.path().join(".matato-testing/results/runs").join(&id);
        let outside = root.path().join("outside.png");
        fs::write(&outside, b"untouched").unwrap();
        let replaced = dir.join("screenshot-000002.png");
        fs::remove_file(&replaced).unwrap();
        symlink(&outside, replaced).unwrap();
        let file = report::finish(evidence, &summary(&id, Status::Pass)).unwrap();
        let markdown = fs::read_to_string(file).unwrap();
        assert!(markdown.contains("[screenshot-000001.png](screenshot-000001.png)"));
        assert!(!markdown.contains("screenshot-000002.png"));
        assert!(markdown.contains("artifact storage unavailable"));
        assert!(markdown.contains("evidence budget exhausted"));
        assert!(markdown.contains("invalid or unsupported PNG"));
        let valid = dir.join("screenshot-000001.png");
        assert_eq!(fs::read(&valid).unwrap(), PNG);
        assert_eq!(
            fs::metadata(valid).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");

        let second = new_run_id().unwrap();
        let mut evidence = Evidence::open(root.path(), &second).unwrap();
        evidence.record(step(
            "next-click",
            StepStatus::Pass,
            StepPayload::Browser {
                action: BrowserAction::Click,
                screenshot: removed,
            },
        ));
        let markdown =
            fs::read_to_string(report::finish(evidence, &summary(&second, Status::Pass)).unwrap())
                .unwrap();
        assert!(!markdown.contains("](screenshot-"));
    }

    #[test]
    fn capture_budget_preserves_verdict_and_first_failure() {
        let root = tempfile::tempdir().unwrap();
        let id = new_run_id().unwrap();
        let mut evidence = Evidence::open(root.path(), &id).unwrap();
        let name = "a_".repeat(2047) + "a";
        for _ in 0..300 {
            evidence.record(step(
                &name,
                StepStatus::Pass,
                StepPayload::None(MissingReason::NotApplicable),
            ));
        }
        let mut failing = step(
            "verify-rejection",
            StepStatus::Fail,
            StepPayload::RecipeReported,
        );
        failing.detail = Some(SafeValue::Diagnostic(Diagnostic::AssertionMismatch));
        evidence.record(failing);
        let path = report::finish(evidence, &summary(&id, Status::Fail)).unwrap();
        let markdown = fs::read_to_string(path).unwrap();
        assert!(markdown.len() <= TEXT_LIMIT);
        assert!(markdown.contains("First issue:") && markdown.contains("verify-rejection"));
        assert!(
            markdown.contains("assertion mismatch")
                && markdown.contains("step records omitted at capture")
        );
        assert!(markdown.contains(&format!("Run {id}: fail")));
    }

    #[test]
    fn refuses_redirected_or_reused_run_storage_without_claiming_a_fresh_path() {
        let outside = tempfile::tempdir().unwrap();
        let marker = outside.path().join("report.md");
        fs::write(&marker, b"historical").unwrap();
        for parent in [
            ".matato-testing",
            ".matato-testing/results",
            ".matato-testing/results/runs",
        ] {
            let root = tempfile::tempdir().unwrap();
            let parent = root.path().join(parent);
            fs::create_dir_all(parent.parent().unwrap()).unwrap();
            symlink(outside.path(), parent).unwrap();
            assert!(matches!(
                Evidence::open(root.path(), &new_run_id().unwrap()),
                Err(ReportError::UnsafeDirectory)
            ));
        }
        let root = tempfile::tempdir().unwrap();
        let id = new_run_id().unwrap();
        let evidence = Evidence::open(root.path(), &id).unwrap();
        assert!(matches!(
            Evidence::open(root.path(), &id),
            Err(ReportError::CreateRun)
        ));
        let dir = root.path().join(".matato-testing/results/runs").join(&id);
        symlink(&marker, dir.join("report.md")).unwrap();
        let mut run = summary(&id, Status::Fail);
        run.runner_error = Some(Diagnostic::ProvenanceUnavailable);
        let terminal = report::terminal_run(&run, Some(&evidence));
        let error = report::finish(evidence, &run).unwrap_err();
        let fallback = terminal + &report::terminal_report(Err(&error));
        assert!(fallback.contains("fail") && fallback.contains("Git provenance unavailable"));
        assert!(fallback.contains("no fresh report path") && !fallback.contains(".md"));
        assert_eq!(fs::read(&marker).unwrap(), b"historical");
        assert!(
            fs::symlink_metadata(dir.join("report.md"))
                .unwrap()
                .is_symlink()
        );
        assert!(!dir.join("report.tmp").exists());
    }
}
