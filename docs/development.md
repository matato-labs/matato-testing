# Develop Matato Testing

Use Rust 1.95 or later with Cargo, rustfmt, and Clippy. Run these [CI checks](../.github/workflows/ci.yml) from the repository root. Fetch both lockfiles' dependencies before working offline.

```sh
cargo fmt --all -- --check
cargo fetch --locked
cargo fetch --locked --manifest-path examples/pilot/Cargo.toml
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline
cargo test --workspace --no-default-features --locked --offline
```

Expect no formatting differences, warnings, or failed tests. The second test configuration omits the browser adapter. Ordinary test runs skip ignored native browser cases. On a disposable Linux worker with the [browser prerequisites](browser-replay.md), run:

```sh
cargo test --locked --offline --test interactive_browser -- --include-ignored
cargo test --locked --offline --test verification browser_staged_and_saved_replay_use_operator_scope_and_application_state_evidence -- --ignored
```

CI also checks Matis findings against [matis.json](../matis.json). See the workflow for the pinned release and checksum.

## Trace a change

Start at [CLI parsing](../crates/matato-testing/src/cli_args.rs) and [catalog selection](../crates/matato-testing/src/contract/catalog.rs). Keep [offline descriptions](../crates/matato-testing/src/describe.rs) independent of target access. Follow [execution](../crates/matato-testing/src/execution.rs) into [HTTP replay](../crates/matato-testing/src/http_replay.rs) or [browser replay](../crates/matato-testing/src/browser_replay.rs). Check [snapshot storage](../crates/matato-testing/src/evidence/latest.rs) and [map rendering](../crates/matato-testing/src/report/map.rs) separately.

Add a regression case in the [integration tests](../crates/matato-testing/tests/). For a selection change, run `cargo test --locked --offline --test cli`. Test invalid input as well as successful replay. Use synthetic fixtures only. Update the [skill references](../skills/matato-testing/references/) when a public contract changes.

## Library verification

The CLI has no stage, verify, or revise commands. The [planning library](../crates/matato-testing/src/planning.rs) supports policy-gated HTTP and read-only browser drafts. Use the [draft and policy formats](../skills/matato-testing/references/cli.md#library-only-verification). Stage with `planning::stage`. Only call `planning::verify` with explicit authorization and an independent operator policy. Publication requires a full pass and required cleanup. Preserve the exact manifest bytes with `verification.json`.

Do not retry blocked runs or failed cleanup. After an assertion failure with successful cleanup, the operator must reset or replace the fixture at the same binding before a single `planning::revise`. Keep the same policy. Do not create a new draft to bypass the limit.

## Design decisions

Read the original [planning model](adrs/0001-agent-planning-and-deterministic-replay.md), [browser prototype](adrs/0002-playwright-rust-browser-replay-poc.md), and [execution and evidence design](adrs/0003-plan-execute-and-evidence.md) for historical context. See [bearer authentication](adrs/0004-http-bearer-authentication.md) and [selection and runtime origins](adrs/0005-cli-selection-and-runtime-origins.md) for later changes. Use current code and tests for runtime behavior.
