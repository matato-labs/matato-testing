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

Use an existing Rust toolchain (1.88 or later). Cargo must already
have the trusted dependencies in `Cargo.lock` in its cache. If Cargo reports a
missing package, provision the trusted cache first. No command recipe invokes
Cargo or needs network access beyond loopback. `bin/pilot` expects the debug
binary at `target/debug/matato-http-pilot` and must run from this root.

## Managed runtime and standalone replay

The profile starts a server on a free loopback port. The run directory publishes
its address and scopes shutdown to that server. Use a private existing directory
outside tracked files for `PILOT_STATE_DIR` and a fresh `MATATO_RUN_ID` for each
manual run. The CLI supplies `MATATO_RUN_ID` and `MATATO_TARGET` itself.
If the managed service reports a fatal error, readiness and stop surface its
message on stderr. Stop still removes that run directory. The stop marker
requests shutdown; the completion marker confirms the listener has closed.
The child outlives the start command and relies on the Linux process reaper.
In the verification environment, a systemd subreaper adopted it and its
`/proc` entry disappeared after stop.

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

For the failure check, replace the lines from `start` through the last `replay`
in the managed example with these lines. Keep the stop trap:

```sh
PILOT_ASSERTION_FAILURE=1 bin/pilot start
bin/pilot ready
code=0
bin/pilot replay order.accepted || code=$?
test "$code" -eq 1
bin/pilot replay order.payment-declined
```

Only the managed fixture reads the switch. Its accepted checkout still creates
an order, but returns `201 injected-acceptance-fault`. The unchanged recipe
expects `201 order-accepted`, deletes its cart, checks that it is absent, then
reports `fail` and exits 1. The payment-declined recipe still cleans up and
passes. A transport, setup, or cleanup error returns `blocked` and exit 2.
Abrupt process termination, or losing the create response before the recipe
knows the cart ID, can prevent recipe cleanup. Use only a disposable fixture.
Stopping the fixture discards all of its state.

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

Copy the committed `examples/pilot` tree to a disposable standalone Git
repository and commit it there. The pilot directory inside the MatatoTesting
repository is not a Git root. Prebuild again at the standalone root with the
offline command above. Use a prebuilt MatatoTesting CLI and run from that root.
Export a private `PILOT_STATE_DIR` for managed runs. For `connect-only`, start the
fixture yourself and export `PILOT_EXTERNAL_ADDR` instead.

```sh
matato-testing execute order-flow --profile managed
```

`order-flow` runs both recipes. `accepted` and `payment-declined` are separate
single-scenario suite IDs that reuse those recipe entry points. The scenario
IDs also occur in `order-flow`, so use a suite ID to avoid ambiguous lookup.
These saved V1 command suites replay through `execute`; they are not an
authoring example for newly approved suites. For the failure example, use
`PILOT_ASSERTION_FAILURE=1 matato-testing execute order-flow --profile managed`
(expected exit 1). For the readiness blocker, use
`matato-testing execute order-flow --profile unreachable` (expected exit 2).
Read the fresh redacted report at the printed
`.matato-testing/results/runs/<run-id>/report.md` path. This engineering example
does not establish human approval.
