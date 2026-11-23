use std::{net::SocketAddr, process::ExitCode};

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
    let run = match id {
        "order.accepted" => exercise(|address, cart| checkout(address, cart, false)),
        "order.payment-declined" => exercise(|address, cart| checkout(address, cart, true)),
        "order.duplicate-checkout" => exercise(duplicate_checkout),
        _ => return Err(std::io::Error::other("unknown pilot scenario")),
    };
    let (code, mut result) = match run {
        Ok(()) => (0, json!({"status": "pass"})),
        Err(Problem(code, result)) => (code, result),
    };
    result["version"] = json!(1);
    result["scenario_id"] = json!(id);
    println!("{result}");
    Ok(code.into())
}

fn exercise(check: impl FnOnce(SocketAddr, &str) -> Result<(), Problem>) -> Result<(), Problem> {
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
    let outcome = check(address, &cart);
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
    check_response(
        address,
        "POST",
        &format!("{cart}/checkout/{payment}"),
        "checkout",
        expected,
    )?;
    check_response(address, "GET", cart, "verify-cart", (200, persisted))
}

fn duplicate_checkout(address: SocketAddr, cart: &str) -> Result<(), Problem> {
    let path = format!("{cart}/checkout/approve");
    check_response(
        address,
        "POST",
        &path,
        "first-checkout",
        (201, "order-accepted"),
    )?;
    check_response(
        address,
        "POST",
        &path,
        "duplicate-checkout",
        (409, "already-ordered"),
    )?;
    check_response(address, "GET", cart, "verify-cart", (200, "order-accepted"))
}

fn check_response(
    address: SocketAddr,
    method: &str,
    path: &str,
    step: &str,
    expected: (u16, &str),
) -> Result<(), Problem> {
    let actual = request(address, method, path).map_err(|error| Problem::blocked(step, error))?;
    Problem::check(step, actual, expected)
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
