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

3. In another terminal, from the pilot Git root, run `matato-testing execute order-flow`. Expect exit `0` and read the fresh report. Pass a different port to the fixture and use `--url` if port 18765 is busy. Stop the fixture when done.

To check failure reporting, restart the fixture with `PILOT_ASSERTION_FAILURE=1`. Expect exit `1`. The accepted checkout fails, the payment rejection still passes, and both carts are removed.
