# Run the HTTP pilot

This Linux example is a consuming-repository template. It is engineering
verification, not MAT-9 human approval. No credentials, database, or external
payment service are used. The fixture supports only bodyless HTTP requests on
IPv4 loopback and stores carts and orders in memory.

## Prebuild offline

From the MatatoTesting checkout, run:

```sh
export PATH=/home/leon/.cargo/bin:$PATH
cd examples/pilot
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --offline
```

Use an existing Rust toolchain with edition 2024 support. Cargo must already
have the trusted dependencies in `Cargo.lock` in its cache. If Cargo reports a
missing package, provision the trusted cache first. No command recipe invokes
Cargo or needs network access beyond loopback. `bin/pilot` expects the debug
binary at `target/debug/matato-http-pilot` and must run from this root.

## Managed runtime and standalone replay

The profile starts a server on a free loopback port. The run directory publishes
its address and scopes shutdown to that server. Use a private existing directory
outside tracked files for `PILOT_STATE_DIR` and a fresh `MATATO_RUN_ID` for each
manual run. The CLI supplies `MATATO_RUN_ID` and `MATATO_TARGET` itself.

From the pilot root, run this example in a subshell:

```sh
(
  set -eu
  export PILOT_STATE_DIR="$(mktemp -d)"
  export MATATO_RUN_ID=standalone MATATO_TARGET=pilot-managed
  unset PILOT_ASSERTION_FAILURE
  trap 'bin/pilot stop && rmdir "$PILOT_STATE_DIR"' EXIT
  bin/pilot start
  bin/pilot ready
  bin/pilot replay order.accepted
  bin/pilot replay order.payment-declined
)
```

For one scenario alone, run the same subshell with only that `replay` line.
Repeat the subshell without edits to replay both commands against fresh state.
Each replay prints one V1 JSON result. Both normal scenarios return `pass` and
exit 0, including the expected HTTP 422 payment rejection.

Set `PILOT_ASSERTION_FAILURE=1` on the `order.accepted` replay command to make
its checkout assertion return `fail` and exit 1. The recipe still deletes the
cart and checks that it is absent before it emits the failure. In a script,
handle exit 1 if you want to invoke the next replay on the same target. The
payment-declined recipe ignores this switch. A transport, setup, or cleanup
error returns `blocked` and exit 2. Abrupt process termination, or losing the
create response before the recipe knows the cart ID, can prevent recipe cleanup.
Use only a disposable fixture. Stopping the fixture discards all of its state.

## Connect-only and readiness failure

In one terminal, run `bin/pilot serve` from the pilot root. Leave it in the
foreground. It prints its address on stdout, for example `127.0.0.1:39123`.
In a second terminal in the pilot root, use the address it actually printed:

```sh
export PILOT_EXTERNAL_ADDR=127.0.0.1:39123
export MATATO_TARGET=pilot-external MATATO_RUN_ID=standalone-external
unset PILOT_ASSERTION_FAILURE
bin/pilot ready
bin/pilot replay order.accepted
bin/pilot replay order.payment-declined
```

The external profile does not start or stop anything. To stop the manual server,
press Ctrl+C in its terminal. The `unreachable` profile points at loopback port
0, which the fixture cannot bind as a service port. Run
`MATATO_TARGET=127.0.0.1:0 bin/pilot ready` to see bounded readiness retries,
a connection error, and exit 1. Running a recipe directly with the same target
returns `blocked` and exit 2. Under the V1 lifecycle, readiness failure blocks
both scenarios without invoking either recipe.

## CLI handoff

MAT-7 supports `validate` against this directory. For example, with a prebuilt
MAT-7 binary and the current directory set to the pilot root:

```sh
matato-testing validate . order-flow managed
```

Select `order-flow` for both recipes, `accepted` or `payment-declined` for one.
Select `managed`, `connect-only`, or `unreachable` as the runtime profile. The
suite manifests use the same Rust recipe entry points in all three suites.

MAT-7 does not implement CLI replay. With an integrated CLI, first copy the
committed `examples/pilot` tree to a disposable standalone Git repository and
commit it there. The pilot directory inside the MatatoTesting repository is not
a Git root. Prebuild again at that standalone root with the offline command
above. Then `matato-testing run . order-flow managed` reads the committed suite
and replaces its ignored `latest.json`. Export a private `PILOT_STATE_DIR`
for managed runs; for connect-only runs, export `PILOT_EXTERNAL_ADDR` instead.
The CLI should return 1 under `PILOT_ASSERTION_FAILURE=1` and 2 under profile
`unreachable`. These are MAT-10 integration checks, not evidence from this pilot.
