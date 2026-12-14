# Write HTTP and WebSocket scenarios

Start with the [pilot app](getting-started.md) running. In a separate scratch project, create `.matato-testing/scenarios/pilot-ready/suite.json`. Match the directory, suite, and scenario IDs:

```json
{
  "kind": "http",
  "id": "pilot-ready",
  "scenarios": [{
    "id": "pilot-ready",
    "description": "Check that the pilot can serve requests.",
    "steps": [{
      "id": "read-ready",
      "method": "GET",
      "path": "/ready",
      "status": 200,
      "text": "pilot-ready"
    }]
  }]
}
```

From the scratch project root:

```sh
matato-testing describe --id pilot-ready
matato-testing execute --id pilot-ready --origin http://127.0.0.1:18765
```

Expect one pass. The [pilot route](../examples/pilot/src/http.rs) returns the exact text. Keep prefixes such as `/api` in paths, not in the origin. To group related scenarios, use `.matato-testing/suites/<suite-id>/suite.json` instead. Never reuse a directory ID across both locations.

## Check state after a write

Follow the [order-flow example](../examples/pilot/.matato-testing/suites/order-flow/suite.json). Capture the new cart ID from the response. The empty JSON Pointer selects the whole response; use `/id` for an object with an `id` field. Reference the capture as a path segment in `/carts/{cart}`. Check the resulting state even when the app rejects a request. Use scenario-level `cleanup` to delete only the cart you created. If creation succeeds but capture fails, the runner may not know what to delete.

Use `json` to check selected pointers. Use `expect_body` to check all keys and array order. A placeholder such as `"{{string}}"` checks type, not format. Use `poll` only for a safe, repeatable check that can eventually match. Use `repeat` for a fixed number of requests that must each pass. Do not combine `repeat` with `poll` or a new capture. See the [step fields and examples](../skills/matato-testing/references/http-suites.md).

## Select a bearer identity

For direct HTTP, declare `authentication` at suite level. Reference the same `primitive` and `primitive_id` in each protected step's `auth`, including cleanup. Supply a raw token through an environment variable or use an endpoint login. Never commit tokens. Use HTTPS except on literal loopback addresses. Confirm a separate login service before setting `--auth-origin`. It changes login only, not the app destination. See [bearer examples](../skills/matato-testing/references/http-suites.md#bearer-authentication).

## Correlate an event with an HTTP request

Use an app with an event stream, not the pilot. In the same `http` scenario, connect and subscribe **before** the HTTP write so you do not miss the event. Capture the ID from the HTTP response. On the same named connection, use `receive` with `json_captures` to match that ID, then `close`. The runner skips unrelated messages until the deadline. The app origin determines `ws` or `wss`. HTTP bearer identities do not apply. See the [complete WebSocket steps](../skills/matato-testing/references/http-suites.md#websocket-steps).
