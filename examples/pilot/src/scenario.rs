use std::{env, net::SocketAddr, process::ExitCode};

use serde_json::{Value, json};

use crate::{http::request, runtime::address};

struct Problem(u8, Value);

impl Problem {
    fn blocked(step: &str, error: impl std::fmt::Display) -> Self {
        Self(
            2,
            json!({"status": "blocked", "failing_step": step, "detail": error.to_string()}),
        )
    }

    fn check(
        step: &str,
        (status, body): (u16, String),
        (expected_status, expected_body): (u16, &str),
    ) -> Result<(), Self> {
        if status == expected_status && body == expected_body {
            return Ok(());
        }
        Err(Self(
            1,
            json!({
                "status": "fail", "failing_step": step,
                "expected": format!("{expected_status} {expected_body}"),
                "actual": format!("{status} {body}")
            }),
        ))
    }
}

pub fn replay(id: &str) -> std::io::Result<ExitCode> {
    let rejected = match id {
        "order.accepted" => false,
        "order.payment-declined" => true,
        _ => return Err(std::io::Error::other("unknown pilot scenario")),
    };
    let (code, mut result) = match exercise(rejected) {
        Ok(()) => (0, json!({"status": "pass"})),
        Err(Problem(code, result)) => (code, result),
    };
    result["version"] = json!(1);
    result["scenario_id"] = json!(id);
    println!("{result}");
    Ok(code.into())
}

fn exercise(rejected: bool) -> Result<(), Problem> {
    let address = address().map_err(|error| Problem::blocked("create-cart", error))?;
    let (status, id) = request(address, "POST", "/carts")
        .map_err(|error| Problem::blocked("create-cart", error))?;
    if status != 201 || id.parse::<u64>().is_err() {
        return Err(Problem::blocked(
            "create-cart",
            "expected 201 and a numeric cart ID",
        ));
    }
    let cart = format!("/carts/{id}");
    let outcome = checkout(address, &cart, rejected);
    if let Err(error) = cleanup(address, &cart) {
        if let Err(Problem(_, ref result)) = outcome {
            eprintln!("checkout before cleanup failure: {result}");
        }
        return Err(Problem::blocked("delete-cart", error));
    }
    outcome
}

fn checkout(address: SocketAddr, cart: &str, rejected: bool) -> Result<(), Problem> {
    let (payment, expected, persisted) = if rejected {
        ("decline", (422, "payment-declined"), "cart-open")
    } else {
        ("approve", (201, "order-accepted"), "order-accepted")
    };
    let expected = if !rejected && env::var("PILOT_ASSERTION_FAILURE").as_deref() == Ok("1") {
        (201, "forced-mismatch")
    } else {
        expected
    };
    let actual = request(address, "POST", &format!("{cart}/checkout/{payment}"))
        .map_err(|error| Problem::blocked("checkout", error))?;
    Problem::check("checkout", actual, expected)?;
    let actual =
        request(address, "GET", cart).map_err(|error| Problem::blocked("verify-cart", error))?;
    Problem::check("verify-cart", actual, (200, persisted))
}

fn cleanup(address: SocketAddr, cart: &str) -> std::io::Result<()> {
    if request(address, "DELETE", cart)? != (204, String::new()) {
        return Err(std::io::Error::other("cart deletion did not return 204"));
    }
    if request(address, "GET", cart)? != (404, "cart-not-found".into()) {
        return Err(std::io::Error::other("cart still visible after deletion"));
    }
    Ok(())
}
