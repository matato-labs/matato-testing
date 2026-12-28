use matato_testing::{contract::Revision, report};
use std::{fs, path::Path, process::Command};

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

#[cucumber::when("Git provenance is read across checkout changes")]
fn provenance_distinguishes_clean_dirty_and_detached_checkouts(world: &mut crate::World) {
    if let Some(root) = std::env::var_os("MATATO_REPORT_TEST_ROOT") {
        world.put(report::revision(Path::new(&root)).unwrap());
        return;
    }
    let root = world.take::<tempfile::TempDir>();
    let root = root.path();
    assert!(report::revision(root).is_err());
    git(root, &["init", "-b", "main"]);
    assert!(report::revision(root).is_err());
    fs::write(root.join(".gitignore"), b"/.matato-testing/results/\n").unwrap();
    git(root, &["add", ".gitignore"]);
    git(root, &["commit", "-m", "initial"]);
    let clean = report::revision(root).unwrap();
    assert_eq!(clean.commit, git(root, &["rev-parse", "HEAD"]));
    assert_eq!(clean.branch.as_deref(), Some("main"));
    assert!(clean.clean);
    let probe = Command::new(std::env::current_exe().unwrap())
        .args(["--name", "Provenance distinguishes"])
        .env_remove("CUCUMBER_FILTER_TAGS")
        .env("MATATO_REPORT_TEST_ROOT", root)
        .env("GIT_DIR", root.join("wrong-git-dir"))
        .env("GIT_WORK_TREE", root.join("wrong-worktree"))
        .env("GIT_INDEX_FILE", root.join("wrong-index"))
        .output()
        .unwrap();
    assert!(probe.status.success(), "{probe:?}");
    fs::create_dir(root.join("nested")).unwrap();
    assert_eq!(report::revision(&root.join("nested")).unwrap(), clean);
    fs::remove_dir(root.join("nested")).unwrap();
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
    world.put(report::revision(root).unwrap());
}

#[cucumber::then("the final revision reflects the working tree")]
fn final_revision(world: &mut crate::World) {
    let revision = world.take::<Revision>();
    if std::env::var_os("MATATO_REPORT_TEST_ROOT").is_some() {
        assert!(revision.clean);
        assert_eq!(revision.branch.as_deref(), Some("main"));
    } else {
        assert!(!revision.clean);
    }
}

#[cfg(target_os = "linux")]
mod execute_reports {
    use super::*;
    use matato_testing::contract::{Cleanup, Status};
    use matato_testing::evidence::*;
    use report::{BindingLabel, RunSummary, SuiteRow};
    use std::{
        os::unix::fs::{PermissionsExt, symlink},
        time::Duration,
    };

    const SUITE: &str = "order-flow";
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 0,
        3, 1, 1, 0, 201, 254, 146, 239, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    // The screenshot budget test on main still uses the old recipe payload as a
    // placeholder. Keep that name local to these tests, not in the evidence API.
    trait PlaceholderPayload {
        #[allow(non_upper_case_globals)]
        const RecipeReported: Self;
    }

    impl PlaceholderPayload for StepPayload {
        const RecipeReported: Self = Self::None(MissingReason::NotApplicable);
    }

    fn summary(id: &str, verdict: Status) -> RunSummary {
        RunSummary {
            run_id: SafeLabel::id(id),
            selector: SafeLabel::selector("--all"),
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

    fn record_http_fixture(verdict: Status, evidence: &mut Evidence) -> SuiteRow {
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
            row.scenarios.push(SafeScenarioResult {
                id: SafeLabel::id("order.placed"),
                status: verdict.into(),
                elapsed: None,
                detail: Some(SafeValue::unknown(Some("synthetic-secret"))),
                failing_step: (verdict == Status::Fail).then(|| SafeLabel::id("create-order")),
                expected: None,
                actual: None,
            });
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
        row
    }

    struct RenderedReport {
        id: String,
        terminal: String,
        path: std::path::PathBuf,
        verdict: Status,
        label: &'static str,
    }

    #[cucumber::when("pass fail and blocked runs are rendered")]
    fn fresh_human_reports_keep_verdicts_and_safe_diagnostics(world: &mut crate::World) {
        let root = world.take::<tempfile::TempDir>();
        let mut reports = Vec::new();
        for (verdict, label) in [
            (Status::Pass, "pass"),
            (Status::Fail, "fail"),
            (Status::Blocked, "blocked"),
        ] {
            let id = new_run_id().unwrap();
            let mut evidence = Evidence::open(root.path(), &id).unwrap();
            let mut run = summary(&id, verdict);
            run.suites.push(record_http_fixture(verdict, &mut evidence));
            let terminal = report::terminal_run(&run, Some(&evidence));
            let path = report::finish(evidence, &run).unwrap();
            reports.push(RenderedReport {
                id,
                terminal,
                path,
                verdict,
                label,
            });
        }
        world.put(root);
        world.put(reports);
    }

    #[cucumber::then("each report preserves its verdict and masks sensitive diagnostics")]
    fn rendered_reports(world: &mut crate::World) {
        let root = world.take::<tempfile::TempDir>();
        for RenderedReport {
            id,
            terminal,
            path,
            verdict,
            label,
        } in world.take::<Vec<RenderedReport>>()
        {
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

    #[cucumber::when("a second run finishes without matching screenshot evidence")]
    fn attachments_are_local_completed_run_and_step_evidence_only(world: &mut crate::World) {
        let root = world.take::<tempfile::TempDir>();
        let id = new_run_id().unwrap();
        let mut evidence = Evidence::open(root.path(), &id).unwrap();
        let mut shot = |id, png: &[u8]| {
            let key = StepKey::new(SUITE, "order.placed", id);
            let artifact = evidence.screenshot(&key, png);
            evidence.record(step(
                id,
                StepStatus::Pass,
                StepPayload::Browser {
                    action: BrowserAction::Navigate,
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
                action: BrowserAction::Navigate,
                screenshot: removed,
            },
        ));
        let markdown =
            fs::read_to_string(report::finish(evidence, &summary(&second, Status::Pass)).unwrap())
                .unwrap();
        world.put(markdown);
    }

    #[cucumber::then("the second report links no screenshots")]
    fn no_stale_links(world: &mut crate::World) {
        let markdown = world.take::<String>();
        assert!(!markdown.contains("](screenshot-"));
    }

    #[cucumber::when("screenshots reach the step capture limit")]
    fn screenshot_storage_stops_before_the_first_omitted_step(world: &mut crate::World) {
        let root = world.take::<tempfile::TempDir>();
        let id = new_run_id().unwrap();
        let mut evidence = Evidence::open(root.path(), &id).unwrap();
        let name = "a_".repeat(2047) + "a";
        // Leave room for one more long step, but not for the short step after it.
        for _ in 0..117 {
            evidence.record(step(
                &name,
                StepStatus::Pass,
                StepPayload::None(MissingReason::NotApplicable),
            ));
        }
        let mut last = step(&name, StepStatus::Pass, StepPayload::RecipeReported);
        let screenshot = evidence.screenshot(&last.key, PNG);
        assert!(matches!(screenshot, Artifact::Link(_)));
        last.payload = StepPayload::Browser {
            action: BrowserAction::Navigate,
            screenshot,
        };
        evidence.record(last);
        let mut omitted = step(
            "omitted-step",
            StepStatus::Pass,
            StepPayload::RecipeReported,
        );
        let screenshot = evidence.screenshot(&omitted.key, PNG);
        assert!(matches!(
            screenshot,
            Artifact::Missing(MissingReason::Budget)
        ));
        omitted.payload = StepPayload::Browser {
            action: BrowserAction::Navigate,
            screenshot,
        };
        evidence.record(omitted);

        let path = report::finish(evidence, &summary(&id, Status::Pass)).unwrap();
        world.put((root, path));
    }

    #[cucumber::then("only the retained step has a stored screenshot")]
    fn stored_screenshots(world: &mut crate::World) {
        let (_root, path) = world.take::<(tempfile::TempDir, std::path::PathBuf)>();
        let dir = path.parent().unwrap();
        assert!(dir.join("screenshot-000001.png").is_file());
        assert!(!dir.join("screenshot-000002.png").exists());
        let markdown = fs::read_to_string(path).unwrap();
        assert!(markdown.contains("[screenshot-000001.png](screenshot-000001.png)"));
        assert!(markdown.contains("1 step records omitted at capture"));
    }

    #[cucumber::when("a failure is rendered after exhausting the capture budget")]
    fn capture_budget_preserves_verdict_and_first_failure(world: &mut crate::World) {
        let root = world.take::<tempfile::TempDir>();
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
        world.put((id, markdown));
    }

    #[cucumber::then("the bounded report retains the verdict and first failure")]
    fn bounded_report(world: &mut crate::World) {
        let (id, markdown) = world.take::<(String, String)>();
        assert!(markdown.len() <= TEXT_LIMIT);
        assert!(markdown.contains("First issue:") && markdown.contains("verify-rejection"));
        assert!(
            markdown.contains("assertion mismatch")
                && markdown.contains("step records omitted at capture")
        );
        assert!(markdown.contains(&format!("Run {id}: fail")));
    }

    #[cucumber::when("report storage is redirected or reused")]
    fn refuses_redirected_or_reused_run_storage_without_claiming_a_fresh_path(
        world: &mut crate::World,
    ) {
        let outside = world.take::<tempfile::TempDir>();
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
        world.put((root, outside, dir, fallback));
    }

    #[cucumber::then("the fallback claims no fresh path and historical evidence is intact")]
    fn fallback_report(world: &mut crate::World) {
        let (_root, outside, dir, fallback) = world.take::<(
            tempfile::TempDir,
            tempfile::TempDir,
            std::path::PathBuf,
            String,
        )>();
        let marker = outside.path().join("report.md");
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
