# Replay the legacy HTTP pilot

This engineering fixture is for replay only. It wraps an in-memory loopback app in a V1 command suite. Do not copy its Rust recipes to author a new suite. For new HTTP scenarios, use [one JSON config](../../docs/http-suites.md).

## Run

1. From the MatatoTesting checkout, copy the committed pilot into its own Git worktree:

   ```sh
   pilot=$(mktemp -d)
   git archive HEAD:examples/pilot | tar -x -C "$pilot"
   cd "$pilot"
   git init
   git add .
   git commit -m 'Add pilot fixture'
   ```

2. On Linux, use Rust 1.88+ and a trusted, prefilled Cargo cache:

   ```sh
   CARGO_TARGET_DIR="$PWD/target" cargo build --locked --offline
   ```

3. With `matato-testing` on `PATH`, run the saved suite:

   ```sh
   export PILOT_STATE_DIR="$(mktemp -d)"
   matato-testing execute order-flow --profile managed
   ```

   Expect exit `0`. The profile starts and stops the fixture. Use the `accepted` or `payment-declined` suite ID to run one scenario. Read the fresh report path.

## Check failures

- Assertion failure: `PILOT_ASSERTION_FAILURE=1 matato-testing execute order-flow --profile managed`. Expect exit `1`.
- Readiness failure: `matato-testing execute order-flow --profile unreachable`. Expect exit `2`; no recipe runs.
- After managed runs, remove the empty state directory with `rmdir "$PILOT_STATE_DIR"`.

For external replay, start `bin/pilot serve` in a separate terminal. Set `address` to the printed address and run `PILOT_EXTERNAL_ADDR="$address" matato-testing execute order-flow --profile connect-only` from the pilot worktree. Stop your server when done.
