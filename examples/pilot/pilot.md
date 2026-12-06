# Replay the HTTP pilot

The pilot uses a disposable, in-memory loopback app. The suite checks accepted checkout and declined payment. Each scenario creates and removes its own cart.

1. Copy the committed pilot into a temporary Git repository:

   ```sh
   pilot=$(mktemp -d)
   git archive HEAD:examples/pilot | tar -x -C "$pilot"
   cd "$pilot"
   git init
   git add .
   git commit -m 'Add pilot fixture'
   ```

2. Build offline and start the fixture:

   ```sh
   cargo build --locked --offline
   ./target/debug/matato-http-pilot
   ```

3. In another terminal, from the pilot Git root, list the saved scenarios and run the suite:

   ```sh
   matato-testing describe --id order-flow --scenarios
   matato-testing execute --id order-flow --origin http://127.0.0.1:18765
   ```

   Expect exit `0` and read the fresh report. If port 18765 is busy, start the fixture with a different port and pass that port in `--origin`. Stop the fixture when done.

To check failure reporting, restart the fixture with `PILOT_ASSERTION_FAILURE=1`. Expect exit `1`. The accepted checkout fails, the payment rejection still passes, and both carts are removed.
