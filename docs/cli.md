# Build and run the standalone CLI

Use Linux, Git, and an existing Rust toolchain (1.89 or newer). These commands
use the locked dependency versions and assume they are in your trusted Cargo
cache. Replay does not require Pi, `matato-pi`, an LLM, or credentials.

From the MatatoTesting Git root, build and install into a private directory:

```sh
work=$(mktemp -d)
export CARGO_TARGET_DIR="$work/cli-target"
cargo install --path crates/matato-testing --root "$work/install" --locked --offline
cli="$work/install/bin/matato-testing"
```

To test a running app without fixture scripts, use a [JSON HTTP suite](http-suites.md):

```sh
matato-testing run <root> <suite-id> --url http://localhost:5173
```

The rest of this guide covers version 1 command-based suites.

Run the committed HTTP pilot in a separate Git root. It uses only IPv4
loopback. The pilot directory inside the MatatoTesting checkout is not a Git
root and cannot be passed directly to `run`.

```sh
mkdir "$work/pilot" "$work/state"
git archive HEAD:examples/pilot | tar -x -C "$work/pilot"
git -C "$work/pilot" init -b pilot
git -C "$work/pilot" add .
git -C "$work/pilot" -c user.name=Pilot -c user.email=pilot@example.invalid commit -m 'Disposable HTTP pilot'
(
  cd "$work/pilot"
  CARGO_TARGET_DIR="$PWD/target" cargo build --locked --offline
  "$cli" validate . order-flow managed
  PILOT_STATE_DIR="$work/state" "$cli" run . order-flow managed
)
```

`validate` checks inputs without running commands. `run` prints the saved
`latest.json` report on stdout and a summary on stderr. Exit codes are `0`
(pass), `1` (assertion failed), `2` (blocked), and `3` (CLI error). For a
readiness failure, use the `unreachable` profile. To inject an assertion
failure in the pilot, set `PILOT_ASSERTION_FAILURE=1` on the managed invocation.
Press Ctrl+C to request cancellation and managed cleanup. Wait for the CLI to
finish before removing the private directory.

An ordinary run may use a dirty checkout. The report records the Git commit,
branch, and clean status before execution and after cleanup. `run` never
creates or changes the baseline. Use reviewed recipes and disposable targets:
recipe execution is not sandboxed.

To publish from a disposable clean `main` checkout, run the selected suite,
then explicitly run `matato-testing publish-baseline . <suite-id>` from its root.
The command rechecks the fixed latest report and the current revision. It
refuses ineligible reports without replacing the previous baseline. A report
is local evidence, not an attestation. See [the V1 contract](v1-contract.md).
