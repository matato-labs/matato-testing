# Run a JSON HTTP suite against a URL

Start a disposable test instance yourself and supply its HTTP or HTTPS URL.
Include the port in the URL when needed. The CLI does not build, start, or stop
the app. Do not use this mode on production or shared data.

```sh
matato-testing validate . bot-catalog --url http://localhost:5173
matato-testing run . bot-catalog --url http://localhost:5173
```

Save one file at `.matato-testing/suites/<suite-id>/suite.json`. A `version: 2`
suite needs no `project.json`, `plan.md`, executable, or browser tooling.
Existing version 1 suites continue to use a profile ID and the [V1 contract](v1-contract.md).

For example, this read-only scenario checks a fresh Matato Pi instance:

```json
{
  "version": 2,
  "id": "bot-catalog",
  "scenarios": [
    {
      "id": "catalog.empty",
      "steps": [
        {
          "id": "list-bots",
          "method": "GET",
          "path": "/api/ui/agents",
          "status": 200,
          "json": { "/agents": [] }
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
- For a reviewed suite, keep the exact approved plan and reference in
  `"approval": {"revision": 1, "reference": "…", "plan": "…"}`. The
  reference is review evidence, not an authentication token.

`validate` makes no network requests. `run` requires the consuming Git root.
It saves the report under `.matato-testing/results/<suite-id>/latest.json`,
records the target URL, and returns `0` for pass, `1` for assertion failure,
`2` for blocked (including connection and cleanup errors), or `3` for a CLI
error. URL runs do not qualify for baseline publication.
