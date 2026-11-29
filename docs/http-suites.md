# HTTP suites

1. Use a disposable HTTP fixture on numeric loopback with an explicit nondefault port.
2. Write one `suite.json` with `version: 4`, `kind: "http"`, and a V2 `recipe` with the same ID. No test code or runtime profile is needed.
3. [Stage and verify](cli.md#draft-and-verify) with an [operator policy](cli.md#operator-fixture-policy). Then replay with the exact saved URL: `matato-testing execute catalog-check --url http://127.0.0.1:18765`.

```json
{
  "version": 4,
  "id": "catalog-check",
  "kind": "http",
  "recipe": {
    "version": 2,
    "id": "catalog-check",
    "scenarios": [{
      "id": "catalog.empty",
      "steps": [{
        "id": "list-items",
        "method": "GET",
        "path": "/catalog",
        "status": 200,
        "json": {"/items": []}
      }]
    }]
  }
}
```

## Step options

| Field | Use |
| --- | --- |
| `id`, `method`, `path`, `status` | Required. Step IDs are unique within a scenario. Use literal paths with URI-unreserved segments, no query or fragment. |
| `text` or `json` | Assert full response text or exact JSON Pointer values. The empty pointer selects the whole response. Missing values do not match `null`. |
| `precondition` | Set to `true` on a read-only GET before writes. A failed precondition blocks the scenario. |
| `capture` | On POST, capture the created ID with `{"name":"item","pointer":"/id"}`. Use `{item}` in later paths in the same scenario. IDs must be unsigned integers or safe path segments. |
| `timeout_ms` | 1–300000 per request; default 5000. |

V4 allows bodyless GET and one bodyless POST per scenario. Pair POST with a scenario-level `cleanup` DELETE of the captured ID; expect `204`. The CLI attempts cleanup after failure if it has the ID. If the ID is missing after a possible write, inspect the disposable fixture. Do not guess the cleanup target.

The CLI runs scenarios and steps in order. Checked response bodies are limited to 1 MiB. It does not use authentication, custom headers, redirects, proxies, or retries.

## Replay legacy suites

V2 and previously approved V3 still replay. Their recipe also accepts PUT, PATCH, DELETE, and JSON request `body`. Paths append to the supplied HTTP or HTTPS base URL. V3 requires its original approval and exact saved binding. V2 inline approval is optional. Use V4 for new drafts.
