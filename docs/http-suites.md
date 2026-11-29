# HTTP suites

1. Save one `suite.json` at `.matato-testing/suites/<suite-id>/suite.json`. Match the directory ID. Use `version: 5`, `kind: "http"`, and an explicit `base_url`.
2. Run `matato-testing execute job-check` from the project Git root. No fixture policy, wrapper, or receipt is required. Only run trusted configs: requests can alter the target.

This example publishes a job, captures its ID, and polls for the result. Use endpoints and test data from your application.

```json
{
  "version": 5,
  "kind": "http",
  "id": "job-check",
  "base_url": "http://127.0.0.1:18765",
  "scenarios": [{
    "id": "publish-and-poll",
    "steps": [
      {
        "id": "publish",
        "method": "POST",
        "path": "/jobs",
        "body": {"message": "hello"},
        "status": 202,
        "capture": {"name": "job", "pointer": "/id"}
      },
      {
        "id": "wait",
        "method": "POST",
        "path": "/job-status",
        "body": {"id": null},
        "body_captures": {"/id": "job"},
        "status": 200,
        "json": {"/state": "done", "/result": "hello"},
        "poll": {"timeout_ms": 5000, "interval_ms": 100}
      }
    ]
  }]
}
```

## Step fields

| Field | Use |
| --- | --- |
| `id`, `method`, `status` | Required. Use a unique step ID, an HTTP method, and the expected response status. |
| `path` or `url` | Append a path to `base_url`, or use an absolute HTTP(S) URL. Use `{capture}` as a path segment for a safe string or unsigned integer. `--url` overrides `base_url`, not absolute step URLs. |
| `headers`, `query` | Lists of name/value pairs, for example `[["Accept","application/json"]]`. Repeated names are allowed. Do not commit credentials. |
| `body`, `body_text`, `body_bytes` | One JSON value, text string, or array of bytes. JSON defaults to `application/json` unless you set the header. |
| `capture`, `body_captures` | Read a JSON Pointer from a successful response. Insert earlier captures into existing JSON body fields by pointer. Captures are scenario-local. |
| `text` or `json` | Assert exact response text or values at JSON Pointers. The empty pointer selects the whole response. A missing value does not match `null`. |
| `timeout_ms`, `poll` | Request timeout defaults to 5000 ms. Poll repeats only on assertion mismatch until its deadline. Use it only on operations safe to repeat. Transport errors do not retry. |
| `precondition` | Report an assertion mismatch as blocked rather than failed. |

The runner follows scenario and step order. An optional scenario-level `cleanup` request runs after the scenario; it requires any captures it references. The report shows the last poll exchange. Checked response bodies are limited to 1 MiB. The client verifies TLS and does not follow redirects or use a proxy. WebSockets are not supported.

## V4 verification and legacy replay

[V4 verification](cli.md#draft-and-verify) remains available. A V4 HTTP manifest wraps ordered `scenarios` in a V2 `recipe` with the same ID. It uses an [operator policy](cli.md#operator-fixture-policy) and only supports bodyless GET and one bodyless POST paired with captured-ID cleanup. It cannot use V5 step options. V2 and formerly approved V3 suites still replay with their original rules.
