use matato_testing::{contract::browser::BrowserSuite, evidence::Diagnostic};
use serde_json::{Value, json};

fn manifest(origin: &str, steps: Value) -> Value {
    json!({"id":"shop","kind":"browser","origin":origin,"fixture":"empty-shop",
        "fixture_check_path":"/fixture-status","scenarios":[{"id":"order","steps":steps}]})
}

fn parse(value: Value) -> Result<BrowserSuite, Diagnostic> {
    BrowserSuite::parse(&serde_json::to_vec(&value).unwrap(), "shop")
}

#[cucumber::then("browser manifest matches only the reviewed origin and fixture")]
fn browser_manifest_matches_only_the_reviewed_origin_and_fixture(world: &mut crate::World) {
    let origin = world.take::<String>();
    let suite = parse(manifest(&origin, json!([
        {"id":"home","action":"navigate","path":"/"},
        {"id":"heading","action":"assert_visible","selector":{"role":"heading","name":"Order"},"timeout_ms":300000},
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

#[cucumber::then("browser manifest rejects untyped or ambiguous steps")]
fn browser_manifest_rejects_untyped_or_ambiguous_steps(world: &mut crate::World) {
    let origin = world.take::<String>();
    for steps in [
        json!([{"id":"x","action":"navigate","path":"//127.0.0.1:7"}]),
        json!([{"id":"x","action":"navigate","path":"/\\127.0.0.1:7"}]),
        json!([{"id":"x","action":"navigate","path":"/","timeout_ms":0}]),
        json!([{"id":"x","action":"navigate","path":"/","timeout_ms":300001}]),
        json!([{"id":"x","action":"navigate","path":"/","script":"ignored?"}]),
        json!([{"id":"x","action":"evaluate","script":"unsupported"}]),
        json!([{"id":"x","action":"click","selector":{"role":"button","name":"Order"}}]),
        json!([{"id":"x","action":"assert_visible","selector":{"role":"button","name":"Order","test_id":"x"}}]),
        json!([{"id":"x","action":"assert_url","path":"/"},{"id":"x","action":"assert_url","path":"/"}]),
    ] {
        assert_eq!(
            parse(manifest(&origin, steps.clone())).unwrap_err(),
            Diagnostic::InvalidManifest,
            "{steps}"
        );
    }
}

#[cfg(all(feature = "browser", target_os = "linux"))]
#[cucumber::then("missing local provision blocks without a fixture probe")]
fn missing_local_provision_blocks_without_a_fixture_probe(world: &mut crate::World) {
    use matato_testing::{
        browser_replay::run,
        evidence::{Evidence, StepStatus},
    };
    use std::{io::ErrorKind, net::TcpListener};

    let listener = world.take::<TcpListener>();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let suite = parse(manifest(
        &origin,
        json!([{"id":"home","action":"navigate","path":"/"}]),
    ))
    .unwrap();
    let binding = suite
        .resolve_binding(Some(&origin), Some("empty-shop"))
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let mut evidence = Evidence::open(root.path(), "00000000000000000000000000000000").unwrap();
    let result = run(&suite, &binding, None, None, &mut evidence);
    assert_eq!(result.scenarios[0].status, StepStatus::Blocked);
    assert_eq!(result.diagnostic, Some(Diagnostic::PlatformUnavailable));
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[cucumber::given("a shop manifest on the reviewed origin")]
fn reviewed_origin(world: &mut crate::World) {
    world.put(String::from("http://127.0.0.1:19435"));
}
