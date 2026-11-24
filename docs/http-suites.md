# Run a JSON HTTP suite against a URL

Start a disposable test instance yourself and supply its HTTP or HTTPS URL.
Include the port in the URL when needed. The CLI does not build, start, or stop
the app. Do not use this mode on production or shared data.

```sh
matato-testing execute catalog-check --url http://127.0.0.1:18765
```

For new suites, draft a `version: 4` manifest with `id`, `kind: "http"`, and
`recipe` containing the V2 object below with the same ID. Follow the
[stage and verify flow](cli.md#draft-and-verify). Staged verification supports
only the [operator fixture policy subset](cli.md#operator-fixture-policy) of
this recipe format. The CLI publishes `suite.json` and `verification.json` after
full verification. Replay requires the exact saved binding. Existing approved
V3 suites still require their intact approval sidecar and exact normalized
base URL, including its base path. No command or browser tooling is needed.

Existing top-level V2 manifests still replay via `execute`. They do not
require a sidecar, but if one exists it must validate. Do not use the legacy
shape to author a new saved suite. The example is a V2 recipe object for a
read-only check against a disposable synthetic catalog:

```json
{
  "version": 2,
  "id": "catalog-check",
  "scenarios": [
    {
      "id": "catalog.empty",
      "steps": [
        {
          "id": "list-items",
          "method": "GET",
          "path": "/catalog",
          "status": 200,
          "json": { "/items": [] }
        }
      ]
    }
  ]
}
```

Scenarios and their steps run in file order. Each step needs a unique ID
within its scenario, a method (`GET`, `POST`, `PUT`, `PATCH`, or `DELETE`),
a path appended to the URL's base path, and the expected `status`. Paths use
slash-separated URI-unreserved segments. Do not include a query or fragment.
The target URL must not contain credentials, a query, or a fragment. The
client does not follow redirects or use the environment's proxy. This mode
supports no authentication or custom headers.

- `body` sends a JSON request body. `text` checks the entire response body.
  Instead of `text`, use `json` to compare selected response values by exact
  equality. Each key is a JSON Pointer. The empty pointer selects the entire
  response. A missing field does not match `null`.
- Set `precondition: true` on a read-only `GET` step to report an unmet
  prerequisite as `blocked` rather than `fail`. Put these checks before writes.
- A successful `POST` can use `"capture": {"name": "bot", "pointer": "/agent/id"}`.
  Later paths can use `/api/ui/agents/{bot}`. The ID must be an unsigned integer
  or a safe URI path segment. Captures do not carry over between scenarios.
- A scenario can add one `cleanup` step. It must use `DELETE` and a captured
  ID. The CLI attempts it after the scenario, including after an assertion
  fails, if it has the ID. If creation does not return a usable ID, inspect the
  disposable instance before replaying. The CLI cannot safely guess which
  resource to delete.
- `timeout_ms` defaults to 5000 per request (range 1–300000). Checked response
  bodies are limited to 1 MiB. The runner does not retry failed steps.
- Legacy V2 can retain optional inline `approval` with `revision`, `reference`,
  and `plan`. Inline metadata is not a substitute for a V3 approval or V4 verification sidecar.

`execute` requires the consuming Git root and preflights before any network
request. It verifies TLS for HTTPS. Read the fresh redacted run report under
`.matato-testing/results/runs/<run-id>/report.md`, not a legacy `latest.json`.
See [execute and report outcomes](cli.md#execute).
