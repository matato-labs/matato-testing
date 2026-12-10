# HTTP suites

1. Save one `suite.json` per scenario at `.matato-testing/scenarios/<scenario-id>/suite.json`. Set both the top-level `id` and the single scenario's `id` to the directory name. Use `kind: "http"` and store request paths, not origins.
2. Run `matato-testing execute --id publish-and-poll --origin http://127.0.0.1:18765` from the project directory containing `.matato-testing/`. Use `--all` instead of `--id publish-and-poll` to run all [eligible suites](cli.md#execute). No fixture policy, wrapper, or receipt is required. Only run trusted configs: requests can alter the target.

```text
.matato-testing/
└── scenarios/
    ├── publish-and-poll/suite.json
    └── read-job/suite.json
```

The named-suite layout, `.matato-testing/suites/<suite-id>/suite.json`, can contain multiple scenarios. Direct HTTP manifests in either layout must store paths, not `base_url` or absolute destinations. Supply the app origin with `--origin` when you execute a suite. Do not reuse a directory ID across both locations.

This example publishes a job, captures its ID, and polls for the result. Use endpoints and test data from your application.

```json
{
  "kind": "http",
  "id": "publish-and-poll",
  "scenarios": [{
    "id": "publish-and-poll",
    "description": "A published job reaches completion and returns the original message.",
    "steps": [
      {
        "id": "publish",
        "description": "Submit the job and capture its ID.",
        "method": "POST",
        "path": "/jobs",
        "body": {"message": "hello"},
        "status": 202,
        "capture": {"name": "job", "pointer": "/id"}
      },
      {
        "id": "wait",
        "description": "Wait for this job to finish and check its result.",
        "method": "POST",
        "path": "/job-status",
        "body": {"id": null},
        "body_captures": {"/id": "job"},
        "status": 200,
        "expect_body": {"state": "done", "result": "hello", "updated_at": "{{string}}"},
        "poll": {"timeout_ms": 5000, "interval_ms": 100}
      }
    ]
  }]
}
```

Use a short `description` on each scenario and step. The string is optional for existing suites. It appears only in [`describe`](cli.md#describe), not in execution or reports.

## Step fields

| Field | Use |
| --- | --- |
| `id`, `method`, `status` | Required. Use a unique step ID, an HTTP method, and the expected response status. |
| `path` | Resolve this path against `--origin`, including for cleanup. Start with a single `/` and include any API prefix, for example `/api/jobs`. Do not include a scheme or host. Use `{capture}` as a path segment for a safe string or unsigned integer. |
| `headers`, `query` | Lists of name/value pairs, for example `[["Accept","application/json"]]`. Repeated names are allowed. Do not commit credentials. |
| `auth` | Select a [bearer identity](#bearer-authentication) for this step or cleanup request. Do not set `Authorization` or `Host` on the same request. |
| `body`, `body_text`, `body_bytes` | One JSON value, text string, or array of bytes. JSON defaults to `application/json` unless you set the header. |
| `capture`, `body_captures` | Read a JSON Pointer from a successful response. Insert earlier captures into existing JSON body fields by pointer. Captures are scenario-local. |
| `text` or `json` | Assert exact response text or values at JSON Pointers. The empty pointer selects the whole response. A missing value does not match `null`. |
| `expect_body` | Assert the whole JSON response against a template. Do not combine with `text`. |
| `repeat` | Run the HTTP request a fixed number of times, sequentially or in parallel. |
| `timeout_ms`, `poll` | Request timeout defaults to 5000 ms. Poll repeats only on assertion mismatch until its deadline. Use it only on operations safe to repeat. Transport errors do not retry. |
| `precondition` | Report an assertion mismatch as blocked rather than failed. |

The runner follows scenario and step order. An optional scenario-level `cleanup` request runs after the scenario; it requires any captures it references. The report shows the last poll exchange. Checked response bodies are limited to 1 MiB. The client verifies TLS and does not follow redirects or use a proxy.

## Bearer authentication

Add an `authentication` array next to `scenarios` to define identities. An identity is the pair `(primitive, primitive_id)`, such as `(user, alice)` or `(client, billing)`. Matato does not interpret the primitive. Give each pair one token source:

```json
[
  {
    "primitive": "user",
    "primitive_id": "alice",
    "source": {"type": "env", "var": "MATATO_ALICE_TOKEN"}
  },
  {
    "primitive": "client",
    "primitive_id": "billing",
    "source": {
      "type": "endpoint",
      "request": {
        "method": "POST",
        "path": "/token",
        "status": 200,
        "form": [
          ["grant_type", "client_credentials"],
          ["client_id", "billing-test"],
          ["client_secret", {"env": "MATATO_BILLING_SECRET"}]
        ]
      },
      "token_pointer": "/access_token"
    }
  }
]
```

Set environment values before running Matato. An `env` source expects the raw token without a `Bearer` prefix. An `endpoint` source makes one request with an expected 2xx status and reads the token string at `token_pointer`. Set a fixed login `path`. It resolves against `--origin` unless you supply `--auth-origin` for login. You can also set `headers`, literal `query` pairs, and `timeout_ms`. Use one body format: JSON `body`, literal `body_text`, literal `body_bytes`, or URL-encoded `form`. Use `{"env":"VARIABLE_NAME"}` as a complete JSON body value, header value, or form value. Secrets are not substituted into URLs, query strings, or ordinary HTTP steps.

Select an identity on each HTTP step or cleanup request that needs it:

```json
{
  "id": "read-invoices",
  "method": "GET",
  "path": "/invoices",
  "status": 200,
  "auth": {"method": "bearer", "primitive": "client", "primitive_id": "billing"}
}
```

Matato loads all declared identities before running a full suite. If you select one scenario inside a multi-scenario suite, it loads only the identities used by that scenario and its cleanup. A setup failure blocks that suite before any scenario or cleanup runs. Tokens stay in memory for the suite run. Matato does not share them across manifests or refresh them on `401`.

For a separate login service, run `matato-testing execute --id publish-and-poll --origin https://api.example.test --auth-origin https://identity.example.test`. Only the login request receives login credentials. Only the app origin receives the bearer token. The login override never changes the destination of steps or cleanup. An environment-token identity makes no login request. Managed credentials and tokens require HTTPS, except for HTTP to a literal loopback address. Only use trusted manifests and targets. Managed bearer auth does not apply to WebSocket, browser, or verified HTTP tests. See [ADR 0004](https://github.com/matato-labs/matato-testing/blob/main/docs/adrs/0004-http-bearer-authentication.md) for credential boundaries and [ADR 0005](https://github.com/matato-labs/matato-testing/blob/main/docs/adrs/0005-cli-selection-and-runtime-origins.md) for runtime origins.

## Response templates and repetition

```json
{
  "id": "read-job",
  "method": "GET",
  "path": "/jobs/latest",
  "status": 200,
  "expect_body": {"state": "done", "updated_at": "{{string}}", "attempts": "{{number}}"},
  "repeat": {"count": 5, "mode": "parallel"}
}
```

A template matches exact object keys, array lengths and order, and literal values. Use `{{string}}`, `{{number}}`, or `{{boolean}}` as an entire value to match that JSON type. For example, `{{string}}` accepts a dynamic timestamp string without checking its format. Use `{{any}}` for any present value, including `null`. A missing field never matches. Use `json` for JSON Pointer checks or to compare a placeholder string literally. Reports redact response bodies.

Set `repeat.count` from 1 to 100. Set `mode` to `"parallel"` to start the requests together or `"sequential"` to wait for each response before starting the next. The default is sequential. Each response must pass the same checks. The runner finishes the iterations before it moves to the next step or to cleanup. The verbose trace lists each iteration. A repeated step cannot use `poll` or produce a `capture`. It can read earlier captures. Cleanup requests and WebSocket steps cannot repeat.

## WebSocket steps

Use the same config. In the example above, insert `open` and `subscribe` before `publish`. Replace the HTTP `wait` step with `wait-event` and `close`. This checks the event for the captured job ID.

```json
[
  {"id":"open","description":"Open the job event stream.","connection":"events","websocket":{"action":"connect","path":"/events"}},
  {"id":"subscribe","description":"Subscribe to job events.","connection":"events","websocket":{"action":"send","message":{"json":{"subscribe":"jobs"}}}},
  {"id":"wait-event","description":"Check completion for the captured job ID.","connection":"events","timeout_ms":5000,"websocket":{
    "action":"receive","json":{"/type":"completed"},"json_captures":{"/id":"job"},
    "capture":{"name":"result","pointer":"/result"}
  }},
  {"id":"close","description":"Close the event stream.","connection":"events","websocket":{"action":"close"}}
]
```

- `connect`: Set `path` on the app origin. HTTP uses `ws` and HTTPS uses `wss`, with the same host and port. Set `headers` as name/value pairs when needed. `wss://` verifies TLS.
- `send`: Use `message: {"text":"..."}`, `{"json":...}`, or `{"bytes":[...]}`.
- `receive`: Wait for exact `text`, exact `bytes`, or JSON Pointer matches. `json_captures` compares to earlier HTTP or WebSocket captures. Without checks, receive the next text or binary message. Nonmatching messages are skipped until the deadline; no match fails the assertion.
- `close`: Send a close frame. Open connections are dropped at scenario end, including on failure.

Each step uses its own `timeout_ms` (default 5000). Incoming messages are limited to 1 MiB. WebSocket message contents are redacted from reports.

## Verify HTTP against an operator policy

Use the separate [library-only verification workflow](cli.md#library-only-verification). It requires an [operator policy](cli.md#operator-fixture-policy) and supports only bodyless GET and one bodyless POST paired with captured-ID cleanup. Use the manifest from that workflow, not the direct suite format above.
