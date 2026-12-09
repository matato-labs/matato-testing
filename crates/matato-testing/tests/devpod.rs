#![cfg(target_os = "linux")]

use std::{fs, process::Command};

#[test]
#[ignore = "requires a dedicated running vm/ DevPod; set MATATO_TEST_CONTAINER_ID"]
fn local_replay_imports_the_selected_containers_verdict_and_screenshots() {
    let container = std::env::var("MATATO_TEST_CONTAINER_ID").unwrap();
    let project = tempfile::tempdir().unwrap();
    let catalog = project.path().join(".matato-testing");
    let suite = catalog.join("suites/view");
    fs::create_dir_all(&suite).unwrap();
    fs::write(suite.join("suite.json"), r#"{"kind":"interactive_browser","id":"view","scenarios":[{"id":"title","steps":[{"id":"open","action":"navigate","path":"/"},{"id":"check","action":"assert_text","selector":{"test_id":"title"},"text":"Synthetic","timeout_ms":1000}]}]}"#).unwrap();
    fs::write(catalog.join("local.files"), "index.html\n").unwrap();
    fs::write(
        catalog.join("local.sh"),
        r#"set -eu
if [ "$1" = start ]; then
  python3 -m http.server 18765 --bind 127.0.0.1 </dev/null >app.log 2>&1 &
  echo $! > app.pid
  for i in {1..50}; do
    kill -0 "$(cat app.pid)" && curl -fsS http://127.0.0.1:18765/ >/dev/null 2>&1 && exit 0
    sleep .1
  done
  exit 1
fi
[ ! -f app.pid ] || kill "$(cat app.pid)"
"#,
    )
    .unwrap();
    for (heading, code, verdict) in [("Synthetic", 0, "pass"), ("Unexpected", 1, "fail")] {
        fs::write(
            project.path().join("index.html"),
            format!("<h1 data-testid='title'>{heading}</h1>"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_matato-testing"))
            .current_dir(project.path())
            .env("MATATO_BROWSER_SCREENSHOTS", "1")
            .args(["execute", "--local", &container, "--id", "title"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        let results = catalog.join("results");
        let report: serde_json::Value =
            serde_json::from_slice(&fs::read(results.join("latest.json")).unwrap()).unwrap();
        assert_eq!(report["status"], verdict);
        let evidence = results
            .join("runs")
            .join(report["run_id"].as_str().unwrap());
        assert!(evidence.join("report.md").is_file());
        assert!(
            fs::read(evidence.join("screenshot-000002.png"))
                .unwrap()
                .starts_with(b"\x89PNG")
        );
    }
}
