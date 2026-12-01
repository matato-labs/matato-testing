use matato_testing::contract::{ScenarioResult, Status};

#[test]
fn ties_recipe_verdict_to_the_requested_scenario() {
    let mut result: ScenarioResult = serde_json::from_str(
        r#"{
        "version":1,"scenario_id":"order.payment-declined","status":"fail",
        "failing_step":"verify-rejection","expected":"declined","actual":"confirmed"
    }"#,
    )
    .unwrap();
    result.validate_for("order.payment-declined").unwrap();
    assert_eq!(result.status.exit_code(), 1);
    assert!(result.validate_for("order.placed").is_err());
    result.status = Status::Blocked;
    assert!(result.validate_for("order.payment-declined").is_err());
    result.detail = Some("No declined-payment fixture is available".into());
    result.validate_for("order.payment-declined").unwrap();
    assert_eq!(result.status.exit_code(), 2);
    result.version = 2;
    assert!(result.validate_for("order.payment-declined").is_err());
}
