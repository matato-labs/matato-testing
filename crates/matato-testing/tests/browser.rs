use matato_testing::{contract::browser::BrowserSuite, evidence::Diagnostic};
use serde_json::{Value, json};

fn manifest(origin: &str, steps: Value) -> Value {
    json!({"id":"shop","kind":"browser","origin":origin,"fixture":"empty-shop",
        "fixture_check_path":"/fixture-status","scenarios":[{"id":"order","steps":steps}]})
}

fn parse(value: Value) -> Result<BrowserSuite, Diagnostic> {
    BrowserSuite::parse(&serde_json::to_vec(&value).unwrap(), "shop")
}

#[cucumber::when(expr = "I bind the shop to {word} with fixture {word}")]
fn bind_shop(world: &mut crate::World, url: String, fixture: String) {
    let origin = world.take::<String>();
    let suite = parse(manifest(&origin, json!([
        {"id":"home","action":"navigate","path":"/"},
        {"id":"heading","action":"assert_visible","selector":{"role":"heading","name":"Order"},"timeout_ms":300000},
        {"id":"visible","action":"assert_visible","selector":{"test_id":"confirmation"}},
        {"id":"message","action":"assert_text","selector":{"test_id":"confirmation"},"text":"Thanks"},
        {"id":"url","action":"assert_url","path":"/receipt"}
    ]))).unwrap();
    let fixture = (fixture != "absent").then_some(fixture.as_str());
    world.put(suite.resolve_binding(Some(&url), fixture).err());
}

#[cucumber::then(expr = "the shop binding result is {word}")]
fn check_binding(world: &mut crate::World, expected: String) {
    let diagnostic = match expected.as_str() {
        "accepted" => None,
        "mismatch" => Some(Diagnostic::BindingMismatch),
        "missing" => Some(Diagnostic::MissingBinding),
        _ => panic!("unknown result {expected}"),
    };
    assert_eq!(world.take::<Option<Diagnostic>>(), diagnostic);
}

#[cucumber::when(regex = r"^I parse the shop with steps (.+)$")]
fn parse_shop(world: &mut crate::World, steps: String) {
    let origin = world.take::<String>();
    world.put(parse(manifest(&origin, serde_json::from_str(&steps).unwrap())).err());
}

#[cucumber::then("the shop manifest is invalid")]
fn check_manifest(world: &mut crate::World) {
    assert_eq!(
        world.take::<Option<Diagnostic>>(),
        Some(Diagnostic::InvalidManifest)
    );
}

#[cfg(all(feature = "browser", target_os = "linux"))]
#[cucumber::when("I replay the shop without local browser provisioning")]
fn replay_unprovisioned(world: &mut crate::World) {
    use matato_testing::{browser_replay::run, evidence::Evidence};
    use std::net::TcpListener;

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
    world.put(result);
    world.put(listener);
}

#[cfg(all(feature = "browser", target_os = "linux"))]
#[cucumber::then("the replay is blocked without probing the fixture")]
fn check_unprovisioned(world: &mut crate::World) {
    use matato_testing::evidence::{StepStatus, SuiteOutcome};
    use std::{io::ErrorKind, net::TcpListener};
    let result = world.take::<SuiteOutcome>();
    let listener = world.take::<TcpListener>();
    assert_eq!(result.scenarios[0].status, StepStatus::Blocked);
    assert_eq!(result.diagnostic, Some(Diagnostic::PlatformUnavailable));
    assert_eq!(listener.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[cucumber::given("a shop manifest on the reviewed origin")]
fn reviewed_origin(world: &mut crate::World) {
    world.put(String::from("http://127.0.0.1:19435"));
}
