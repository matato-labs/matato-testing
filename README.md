<p align="center">
  <img src="assets/matato-testing.png" width="480" alt="Two Matato inventors mixing a glowing potion in their workshop">
</p>

<h1 align="center">Matato Testing</h1>

<p align="center">
  <a href="https://github.com/matato-labs/matato-testing/actions/workflows/ci.yml"><img src="https://github.com/matato-labs/matato-testing/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
  <a href="https://github.com/matato-labs/matato-testing/releases"><img src="https://img.shields.io/github/v/release/matato-labs/matato-testing" alt="Latest release"></a>
</p>

Matato Testing is a Rust CLI for testing HTTP APIs, WebSocket messages, and browser workflows. Write a scenario in JSON or ask Pi to draft it. Review the steps offline, then replay the same checks locally or in CI without an AI agent.

## Install

On Linux x86_64, download `matato-testing-linux-x86_64.tar.gz` from [GitHub Releases](https://github.com/matato-labs/matato-testing/releases). Extract it and put `matato-testing` on your `PATH`.

On Linux or macOS, you can build from source with [Rust 1.95 or later](https://rustup.rs/):

```sh
git clone https://github.com/matato-labs/matato-testing.git
cd matato-testing
cargo install --path crates/matato-testing --locked
```

Make sure `~/.cargo/bin` is on your `PATH`. Browser replay requires Linux and a [separate browser and driver](skills/matato-testing/references/cli.md#browser-adapter). For HTTP and WebSocket tests only, add `--no-default-features` to the install command.

## Try the checkout example

The [order-flow suite](examples/pilot/.matato-testing/suites/order-flow/suite.json) tests a successful checkout and a declined payment. Each scenario creates and removes its own cart. The example app stores data in memory.

From the repository root, start the app with Cargo:

```sh
cargo run --locked --manifest-path examples/pilot/Cargo.toml
```

In a second terminal, start at the repository root. List the scenarios, run them against the app, and generate an HTML report:

```sh
cd examples/pilot
matato-testing describe --id order-flow --scenarios
matato-testing execute --id order-flow --origin http://127.0.0.1:18765
matato-testing report
```

Both scenarios should pass. Open the printed `run-map.html` path to see the steps and their results. Stop the app with `Ctrl+C`.

To see how a failure looks, restart the app with `PILOT_ASSERTION_FAILURE=1` before the `cargo run` command. Run `execute` and `report` again. The successful checkout scenario should now fail, but the declined payment scenario should still pass.

## Test your own project

Run the CLI from the directory that contains `.matato-testing/`. Save [HTTP and WebSocket scenarios](skills/matato-testing/references/http-suites.md) in `.matato-testing/scenarios/<scenario-id>/suite.json` and [interactive browser suites](skills/matato-testing/references/interactive-browser.md) in `.matato-testing/suites/<suite-id>/suite.json`.

For an existing app, store paths such as `/api/orders` in the suite. Supply the origin at runtime so you can use the same checks on different instances.

```sh
matato-testing describe --suites
matato-testing describe --scenarios
matato-testing describe --id create-order
matato-testing execute --id create-order --origin http://localhost:3000 --verbose
```

`describe` and `report` work offline. `execute` can change application data. Review the suite first and use a disposable target with synthetic data. Use `--all` instead of `--id create-order` to run eligible suites in sequence. Interactive browser suites always require an explicit ID.

### Draft scenarios with Pi

From the project you want to test, load this checkout as a [Pi package](package.json):

```sh
pi -e /absolute/path/to/matato-testing
```

In Pi, describe the behavior you want to check. For example:

```text
/matato-testing plan Check that a declined payment leaves the cart intact and creates no order.
```

Planning does not run the suite. Review the generated JSON and use the proposed `describe` command before you run `execute`. See the [Pi skill](skills/matato-testing/SKILL.md) for the full workflow.

## Review results

Each run replaces `.matato-testing/results/latest.json`. Run `matato-testing report` after each replay to refresh the offline map. Without a saved result, the map shows the declared steps without verdicts.

Browser runs also save step screenshots and a Markdown report under `.matato-testing/results/runs/`. Pass `--no-screenshots` to skip capture. Keep `.matato-testing/results/` out of Git.

See the [CLI reference](skills/matato-testing/references/cli.md) for exit codes, authentication, and managed fixtures. To run the app inside a prepared container, see [local replay with DevPod](skills/matato-testing/references/devpod.md).

## Development

Use Rust 1.95 or later with Cargo, rustfmt, and Clippy. Run these [CI checks](.github/workflows/ci.yml) from the repository root. Fetch both lockfiles' dependencies before working offline.

```sh
cargo fmt --all -- --check
cargo fetch --locked
cargo fetch --locked --manifest-path examples/pilot/Cargo.toml
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
cargo test --workspace --no-default-features --locked --offline
```

Expect no formatting differences, warnings, or failed tests. The second test configuration omits the browser adapter. Ordinary test runs skip ignored native browser cases. On a disposable Linux worker with the [browser prerequisites](docs/browser-replay.md), run:

```sh
cargo test --locked --offline --test interactive_browser -- --include-ignored
cargo test --locked --offline --test verification browser_staged_and_saved_replay_use_operator_scope_and_application_state_evidence -- --ignored
```

CI also checks Matis findings against [matis.json](matis.json). See the workflow for the pinned release and checksum.

### Trace a change

Start at [CLI parsing](crates/matato-testing/src/cli_args.rs) and [catalog selection](crates/matato-testing/src/contract/catalog.rs). Keep [offline descriptions](crates/matato-testing/src/describe.rs) independent of target access. Follow [execution](crates/matato-testing/src/execution.rs) into [HTTP replay](crates/matato-testing/src/http_replay.rs) or [browser replay](crates/matato-testing/src/browser_replay.rs). Check [snapshot storage](crates/matato-testing/src/evidence/latest.rs) and [map rendering](crates/matato-testing/src/report/map.rs) separately.

Add a regression case in the [integration tests](crates/matato-testing/tests/). For a selection change, run `cargo test --locked --offline --test cli`. Test invalid input as well as successful replay. Use synthetic fixtures only. Update the [skill references](skills/matato-testing/references/) when a public contract changes.

### Library verification

The CLI has no stage, verify, or revise commands. The [planning library](crates/matato-testing/src/planning.rs) supports policy-gated HTTP and read-only browser drafts. Use the [draft and policy formats](skills/matato-testing/references/cli.md#library-only-verification). Stage with `planning::stage`. Only call `planning::verify` with explicit authorization and an independent operator policy. Publication requires a full pass and required cleanup. Preserve the exact manifest bytes with `verification.json`.

Do not retry blocked runs or failed cleanup. After an assertion failure with successful cleanup, the operator must reset or replace the fixture at the same binding before a single `planning::revise`. Keep the same policy. Do not create a new draft to bypass the limit.

### Design decisions

Read the original [planning model](docs/adrs/0001-agent-planning-and-deterministic-replay.md), [browser prototype](docs/adrs/0002-playwright-rust-browser-replay-poc.md), and [execution and evidence design](docs/adrs/0003-plan-execute-and-evidence.md) for historical context. See [bearer authentication](docs/adrs/0004-http-bearer-authentication.md) and [selection and runtime origins](docs/adrs/0005-cli-selection-and-runtime-origins.md) for later changes. Use current code and tests for runtime behavior.
