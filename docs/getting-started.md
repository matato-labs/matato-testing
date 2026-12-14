# Run the checkout example

Use Linux or macOS with Git, Rust 1.95 or later, and Cargo. Start in a checkout of this repository. Put `~/.cargo/bin` on your `PATH`.

```sh
cargo install --path crates/matato-testing --locked
```

For HTTP and WebSocket only, add `--no-default-features`. Linux x86_64 users can also [install the release binary](../skills/matato-testing/references/cli.md#set-up). You still need Cargo to run this example app. You do not need Pi or a browser driver.

## Review the test before you start the app

In one terminal, run:

```sh
cd examples/pilot
matato-testing describe --id order-flow --scenarios
matato-testing describe --id order-flow
```

Expect `order.accepted` and `order.payment-declined`. Read the [manifest](../examples/pilot/.matato-testing/suites/order-flow/suite.json). Each scenario creates its own cart, submits a payment, reads the cart, and deletes it. A declined payment should return `422`. That response counts as a pass.

## Replay against disposable data

In a second terminal at the repository root, start the in-memory app:

```sh
cargo run --locked --manifest-path examples/pilot/Cargo.toml
```

Wait for `127.0.0.1:18765`. In the first terminal, still in `examples/pilot`, run:

```sh
matato-testing execute --id order-flow --origin http://127.0.0.1:18765
matato-testing report
```

Expect two passes and exit code `0`. Open the printed `run-map.html` path. Select `order-flow` to inspect the two paths. Stop the app with Ctrl+C.

## See a real assertion failure

Restart the app in the second terminal:

```sh
PILOT_ASSERTION_FAILURE=1 cargo run --locked --manifest-path examples/pilot/Cargo.toml
```

Repeat the two commands in the first terminal. This time `execute` exits `1`. Only `order.accepted` fails. Stop the app. See [how to preserve each result](running-tests.md) or [write another check](api-scenarios.md). For an isolated copy, follow the [pilot instructions](../examples/pilot/pilot.md).
