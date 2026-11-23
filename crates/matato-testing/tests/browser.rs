use matato_testing::{contract::browser::BrowserSuite, evidence::Diagnostic};
use serde_json::{Value, json};

fn manifest(origin: &str, steps: Value) -> Value {
    json!({"version":3,"id":"shop","kind":"browser","origin":origin,"fixture":"empty-shop",
        "fixture_check_path":"/fixture-status","scenarios":[{"id":"order","steps":steps}]})
}

fn parse(value: Value) -> Result<BrowserSuite, Diagnostic> {
    BrowserSuite::parse(&serde_json::to_vec(&value).unwrap(), "shop")
}

#[test]
fn browser_manifest_matches_only_the_reviewed_origin_and_fixture() {
    let suite = parse(manifest("http://127.0.0.1:19435", json!([
        {"id":"home","action":"navigate","path":"/"},
        {"id":"name","action":"fill","selector":{"test_id":"name"},"value":"Synthetic Buyer","timeout_ms":300000},
        {"id":"submit","action":"click","selector":{"role":"button","name":"Order"}},
        {"id":"visible","action":"assert_visible","selector":{"test_id":"confirmation"}},
        {"id":"message","action":"assert_text","selector":{"test_id":"confirmation"},"text":"Thanks"},
        {"id":"url","action":"assert_url","path":"/receipt"}
    ]))).unwrap();
    let bind = |url: &str, fixture: &str| suite.resolve_binding(Some(url), Some(fixture));
    assert!(bind("http://127.0.0.1:19435/", "empty-shop").is_ok());
    for url in [
        "http://127.0.0.1:19436",
        "https://127.0.0.1:19435",
        "http://127.0.0.1:19435/./",
        "http://@127.0.0.1:19435",
        "http://127.0.0.1:19435/?",
    ] {
        assert_eq!(
            bind(url, "empty-shop").unwrap_err(),
            Diagnostic::BindingMismatch
        );
    }
    assert_eq!(
        bind("http://127.0.0.1:19435", "used-shop").unwrap_err(),
        Diagnostic::BindingMismatch
    );
    assert_eq!(
        suite
            .resolve_binding(Some("http://127.0.0.1:19435"), None)
            .unwrap_err(),
        Diagnostic::MissingBinding
    );
}

#[test]
fn browser_manifest_rejects_untyped_or_ambiguous_steps() {
    for steps in [
        json!([{"id":"x","action":"navigate","path":"//127.0.0.1:7"}]),
        json!([{"id":"x","action":"navigate","path":"/\\127.0.0.1:7"}]),
        json!([{"id":"x","action":"navigate","path":"/","timeout_ms":0}]),
        json!([{"id":"x","action":"navigate","path":"/","timeout_ms":300001}]),
        json!([{"id":"x","action":"navigate","path":"/","script":"ignored?"}]),
        json!([{"id":"x","action":"evaluate","script":"unsupported"}]),
        json!([{"id":"x","action":"click","selector":{"role":"button","name":"Order","test_id":"x"}}]),
        json!([{"id":"x","action":"assert_url","path":"/"},{"id":"x","action":"assert_url","path":"/"}]),
    ] {
        assert_eq!(
            parse(manifest("http://127.0.0.1:19435", steps.clone())).unwrap_err(),
            Diagnostic::InvalidManifest,
            "{steps}"
        );
    }
}

#[cfg(all(feature = "browser", target_os = "linux"))]
mod native {
    use super::*;
    use matato_testing::{
        browser_replay::{Provision, run},
        contract::Cleanup,
        evidence::{Evidence, StepStatus},
    };
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::{Ipv4Addr, TcpListener, TcpStream},
        path::PathBuf,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        },
        thread,
        time::Duration,
    };

    #[test]
    fn missing_local_provision_blocks_without_a_fixture_probe() {
        let fixture = Fixture::start();
        let suite = parse(manifest(
            &fixture.origin,
            json!([{"id":"home","action":"navigate","path":"/"}]),
        ))
        .unwrap();
        let binding = suite
            .resolve_binding(Some(&fixture.origin), Some("empty-shop"))
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut evidence = Evidence::open(root.path(), "00000000000000000000000000000000").unwrap();
        let result = run(&suite, &binding, None, None, &mut evidence);
        assert_eq!(result.scenarios[0].status, StepStatus::Blocked);
        assert_eq!(result.diagnostic, Some(Diagnostic::PlatformUnavailable));
        assert_eq!(fixture.probes.load(SeqCst), 0);
    }

    #[test]
    #[ignore = "requires explicitly provisioned Playwright 1.65.1 and sandboxed Chromium 159.0.8154.6"]
    fn native_replay_checks_verdicts_evidence_and_fixture_state() {
        let driver_dir = PathBuf::from(
            std::env::var_os("MATATO_TEST_BROWSER_DRIVER_DIR")
                .expect("explicit local driver bundle"),
        );
        let chromium = PathBuf::from(
            std::env::var_os("MATATO_TEST_BROWSER_CHROMIUM").expect("explicit local Chromium"),
        );
        let provision = Provision {
            driver_dir: &driver_dir,
            chromium: &chromium,
            screenshot_paths: &["/", "/receipt"],
        };
        let fixture = Fixture::start();
        let root = tempfile::tempdir().unwrap();
        let id = "00000000000000000000000000000000";
        let mut evidence = Evidence::open(root.path(), id).unwrap();
        let run_steps = |steps, evidence: &mut Evidence| {
            let suite = parse(manifest(&fixture.origin, steps)).unwrap();
            let binding = suite
                .resolve_binding(Some(&fixture.origin), Some("empty-shop"))
                .unwrap();
            run(&suite, &binding, Some("order"), Some(&provision), evidence)
        };
        let failed = run_steps(
            json!([
                {"id":"home","action":"navigate","path":"/"},
                {"id":"exact-text","action":"assert_text","selector":{"test_id":"heading"},"text":"Synthetic"}
            ]),
            &mut evidence,
        );
        assert_eq!(failed.scenarios[0].status, StepStatus::Fail);
        assert_eq!(failed.cleanup, Cleanup::Passed);
        let redirected = run_steps(
            json!([{"id":"redirect","action":"navigate","path":"/redirect"}]),
            &mut evidence,
        );
        assert_eq!(redirected.scenarios[0].status, StepStatus::Blocked);
        assert_eq!(fixture.redirect_hits.load(SeqCst), 0);
        let passed = run_steps(
            json!([
                {"id":"home","action":"navigate","path":"/"},
                {"id":"name","action":"fill","selector":{"test_id":"name"},"value":"Synthetic Buyer"},
                {"id":"submit","action":"click","selector":{"role":"button","name":"Order"}},
                {"id":"visible","action":"assert_visible","selector":{"test_id":"receipt"}},
                {"id":"text","action":"assert_text","selector":{"test_id":"receipt"},"text":"Synthetic order received"},
                {"id":"url","action":"assert_url","path":"/receipt"}
            ]),
            &mut evidence,
        );
        assert_eq!(passed.scenarios[0].status, StepStatus::Pass);
        assert_eq!(passed.cleanup, Cleanup::Passed);
        assert!(fixture.ordered.load(SeqCst));
        let blocked = run_steps(
            json!([{"id":"home","action":"navigate","path":"/"}]),
            &mut evidence,
        );
        assert_eq!(blocked.scenarios[0].status, StepStatus::Blocked);
        assert_eq!(blocked.cleanup, Cleanup::NotRequired);
        assert_eq!(fixture.probes.load(SeqCst), 4);
        let results = root.path().join(".matato-testing/results/runs").join(id);
        assert!(results.join("screenshot-000001.png").is_file());
    }

    struct Fixture {
        origin: String,
        ordered: Arc<AtomicBool>,
        probes: Arc<AtomicUsize>,
        redirect_hits: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl Fixture {
        fn start() -> Self {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            listener.set_nonblocking(true).unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let mut fixture = Self {
                origin,
                ordered: Arc::default(),
                probes: Arc::default(),
                redirect_hits: Arc::default(),
                stop: Arc::default(),
                handle: None,
            };
            let (ordered, probes, redirect_hits, stop) = (
                fixture.ordered.clone(),
                fixture.probes.clone(),
                fixture.redirect_hits.clone(),
                fixture.stop.clone(),
            );
            fixture.handle = Some(thread::spawn(move || {
                while !stop.load(SeqCst) {
                    match listener.accept() {
                        Ok((stream, _)) => serve(stream, &ordered, &probes, &redirect_hits),
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5))
                        }
                        Err(err) => panic!("fixture accept failed: {err}"),
                    }
                }
            }));
            fixture
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            self.stop.store(true, SeqCst);
            self.handle.take().unwrap().join().unwrap();
        }
    }

    fn serve(
        mut stream: TcpStream,
        ordered: &AtomicBool,
        probes: &AtomicUsize,
        redirect_hits: &AtomicUsize,
    ) {
        let bound = Some(Duration::from_secs(1));
        stream.set_read_timeout(bound).unwrap();
        stream.set_write_timeout(bound).unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut start = String::new();
        if reader.read_line(&mut start).unwrap_or(0) == 0 {
            return;
        }
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let (status, headers, response) = match start.split_whitespace().take(2).collect::<Vec<_>>().as_slice() {
            ["GET", "/fixture-status"] => {
                probes.fetch_add(1, SeqCst);
                let state = if ordered.load(SeqCst) { "used" } else { "empty" };
                ("200 OK", "Content-Type: application/json\r\n", json!({"fixture":"empty-shop","synthetic":true,"state":state}).to_string())
            }
            ["GET", "/"] => ("200 OK", "Content-Type: text/html\r\n", r#"<h1 data-testid="heading">Synthetic shop</h1><form method="post" action="/receipt"><input data-testid="name" name="buyer"><button>Order</button></form>"#.into()),
            ["POST", "/receipt"] if body == b"buyer=Synthetic+Buyer" => {
                ordered.store(true, SeqCst);
                ("200 OK", "Content-Type: text/html\r\n", r#"<p data-testid="receipt">Synthetic order received</p>"#.into())
            }
            ["GET", "/redirect"] => ("302 Found", "Location: /redirect-hit\r\n", String::new()),
            ["GET", "/redirect-hit"] => {
                redirect_hits.fetch_add(1, SeqCst);
                ("200 OK", "Content-Type: text/html\r\n", "not allowed".into())
            }
            _ => ("404 Not Found", "", String::new()),
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{response}",
            response.len()
        );
    }
}
