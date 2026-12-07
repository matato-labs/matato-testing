# Interactive browser suites

Save a declarative `suite.json` at `.matato-testing/suites/<suite-id>/suite.json`. Set `kind: "interactive_browser"` and make the suite `id` match the directory name. Each scenario has an `id`, optional `description`, and ordered `steps`. Suites do not accept executable code or credentials.

## Use an existing instance

Omit `fixture`. Store navigation paths in the manifest and select the instance at execution:

```json
{
  "kind": "interactive_browser",
  "id": "bot-settings",
  "scenarios": [{
    "id": "bot-settings-open",
    "steps": [
      {"id":"open","action":"navigate","path":"/agents"},
      {"id":"ready","action":"assert_visible","selector":{"role":"heading","name":"Bot settings"}}
    ]
  }]
}
```

Use HTTP for loopback (`localhost`, an IPv4 loopback address, or `[::1]`). `localhost` over HTTP connects to `127.0.0.1`; use `[::1]` for an IPv6-only listener. Use HTTPS with a trusted certificate for a remote instance. An origin has no credentials, subpath, query string, or fragment. Do not pass `--url`, `--profile`, or `--fixture`.

```sh
matato-testing describe --id bot-settings
matato-testing execute --id bot-settings --origin http://localhost:18765 --verbose
```

The runner uses the supplied origin and does not start, stop, or reset the app. It requires the same [browser provision](cli.md#browser-adapter) as managed fixtures, but no fixture policy. Run only trusted suites against instances you control. The app can make real writes on that origin, including requests it starts automatically. Use test data and declare UI actions that remove what the suite creates. If a failure stops replay before those steps, the data can remain.

Screenshots are off by default for an existing instance. If the suite displays only synthetic data, set `MATATO_BROWSER_SCREENSHOTS=1` for the run:

```sh
MATATO_BROWSER_SCREENSHOTS=1 matato-testing execute --id bot-settings --origin http://localhost:18765
```

Open the printed `Screenshot report` for links to the numbered images. See [Reports](cli.md#reports) for storage and retention.

Direct replay uses the same isolated Chromium and bounded HTTP gateway as managed replay. It allows up to 128 requests or socket attempts, with same-origin GET and POST, PUT, PATCH or DELETE requests. Reads can use query strings; writes cannot. Redirects, credentials, cookies, downloads, popups and upstream WebSocket traffic are not supported. Same-origin sockets close locally, so this mode does not test live updates. Do not use it to test login or authenticated sessions.

## Use a managed fixture

Set `fixture` to the operator's fixture ID. Only the operator policy sets the target; a runtime origin cannot redirect it. See the [synthetic CRUD manifest](../crates/matato-testing/tests/fixtures/browser/crud.json) and the [operator policy](#operator-fixture-policy).

## Steps for both targets

Each step has an `id`, `action`, optional `description`, and optional `timeout_ms` (1–30000; default 5000). A suite contains up to 16 scenarios. Each scenario contains 1–64 steps, starts with `navigate`, and includes at least one assertion.

| Action | Fields | Behavior |
| --- | --- | --- |
| `navigate` | `path` | Navigate to a scoped fixture page. |
| `fresh_context` | `path` | Close the current browser context and navigate in a new one with empty browser storage. The server fixture stays running. |
| `reload` | — | Reload the current page in the same context. |
| `click`, `check`, `uncheck` | `selector` | Apply one interaction to a unique element. |
| `fill`, `select` | `selector`, `value` | Fill a field or select an option by its value, not its label. |
| `assert_visible` | `selector` | Require one visible match. |
| `assert_absent` | `selector` | Require zero matches, not just a hidden test-ID match. |
| `assert_text` | `selector`, `text` | Require one match with exact text content. |
| `assert_value` | `selector`, `value` | Require one match with the exact input value. |
| `assert_url` | `path` | Require the exact fixture origin, path, and query string if specified. |

Use `{ "role": "button", "name": "Save" }` or `{ "test_id": "widget-name" }`. Role names are exact accessible names. Use literal paths relative to the fixture origin (for example, `/widgets?view=saved`). Query strings use unencoded `key=value` pairs in the exact order expected, with no duplicate keys. Do not use fragments, encoding, or patterns in a step. Wait for a meaningful completion state before asserting absence or changing contexts. Only read-only assertions poll for a result. The runner sends each interaction once; Playwright may wait for actionability before dispatch. Context creation and teardown have separate infrastructure bounds.

Use text, selectors, and values from synthetic fixtures only. `describe` shows action names and any descriptions, not inputs or expected values. Do not copy sensitive data into IDs or descriptions. Replay does not save request bodies, DOM values as text, or raw Playwright errors. Managed fixtures capture [step screenshots](cli.md#browser-adapter) by default.

## Operator fixture policy

Create a separate trusted JSON policy. Set `MATATO_INTERACTIVE_FIXTURE_POLICY` to its absolute path. Do not generate or modify the policy from suite content. The policy and its executable files are trusted infrastructure; keep them outside the suite and prevent untrusted changes in CI. The fixture must not have production data, credentials, or external dependencies.

```json
{
  "version": 1,
  "fixture": "widget-fixture",
  "ready_path": "/ready",
  "get": ["/", "/app.js", "/widget"],
  "write": { "POST": ["/widget"], "PATCH": ["/widget"], "DELETE": ["/widget"] },
  "runtime": {
    "kind": "managed",
    "target": "http://127.0.0.1:18765",
    "start": { "program": "fixture", "args": ["start"], "cwd": ".", "timeout_ms": 3000 },
    "readiness": { "program": "fixture", "args": ["ready"], "cwd": ".", "timeout_ms": 3000 },
    "stop": { "program": "fixture", "args": ["stop"], "cwd": ".", "timeout_ms": 3000 }
  }
}
```

Paths in lifecycle commands are relative to the policy directory. The fixture must bind a dedicated numeric HTTP loopback origin with an explicit nondefault port. Use the existing [managed lifecycle contract](v1-contract.md): `start` creates fresh state owned by `MATATO_RUN_ID`, `readiness` waits for it, and `stop` verifies removal of the owned service and data, including after a partial setup. The runner supplies only `MATATO_TARGET` and `MATATO_RUN_ID` to these commands. Do not attach to an existing service or destroy resources with a different owner. After readiness, `ready_path` must return HTTP 200 and exactly `{"run_id":"<actual fixture run ID>","state":"empty","synthetic":true}`. Read it from the real fixture state; do not copy it from a request. The runner starts and stops a separate fixture for each scenario.

List bodyless read-only GET targets under `get`. A target without a query string never matches one with a query string. To allow reads of generated fixture IDs, use one whole `{id}` segment after a fixed prefix, for example `/sessions/{id}/browser?view=saved`. An ID is 1–64 ASCII letters, digits, hyphens, or underscores. The rest of the target must match exactly. `write` maps each allowed method (`POST`, `PUT`, `PATCH`, `DELETE`) to exact paths, without queries or patterns. Do not list the readiness or teardown endpoints in the browser scope. The gateway adds `X-Matato-Run-Id` to each forwarded request. The fixture must check it against its own run ID **before** serving browser requests or mutating state. The ID is an ownership marker, not a credential. The browser does not choose this header. A write can be bodyless or use a bounded JSON, URL-encoded form, or `text/plain;charset=UTF-8` body. The gateway forwards no browser credentials, cookies, or arbitrary headers.

Interactive replay uses an isolated Linux network namespace for the driver and browser, with the Chromium sandbox left enabled. The native gateway is the only HTTP path to the host fixture. It forwards same-origin main-frame traffic with limits of 64 requests per scenario by default, 64 KiB per request body, and 2 MiB per response. The operator can set `request_limit` from 1 to 128 for the scenario, including offline WebSocket attempts. It rejects redirects and strips cookies and other response headers except content type. A main-page navigation requires a successful HTTP response. Other scoped requests can receive application client errors. The gateway adds a restrictive content security policy: use named, scoped same-origin script assets, not inline scripts. It disables popups, workers, downloads, and all upstream WebSocket access. If the suite does not test a notification channel, the operator can list its exact same-origin path under `offline_websocket`, for example `["/api/notifications"]`. The runner closes that socket locally without contacting the fixture. The socket query string is not used or sent. Any other intercepted socket blocks replay. Do not use this option to test live updates. Manifests have no script evaluation or browser settings. Verified read-only browser suites do not run JavaScript.

The runner reserves a marker next to the canonical policy file (`policy.json` → `policy.interactive-active`) before starting any scenario. It removes the marker only after safe cleanup. Do not reuse a policy or remove its marker after unsafe teardown, a supervisor crash, or `SIGKILL` until an operator verifies that the fixture and browser are gone. Use one canonical policy per owned target. A different file is not a way to bypass a stale marker. `SIGINT` and `SIGTERM` stop replay and allow bounded cleanup; allow enough termination grace for browser and fixture teardown.

## Run a managed fixture unattended

Follow the [browser replay requirements](cli.md#browser-adapter). Use a disposable worker and configure the trusted policy separately from the manifest:

```sh
export MATATO_BROWSER_DRIVER_DIR=/absolute/path/to/driver
export MATATO_BROWSER_CHROMIUM=/absolute/path/to/chrome
export MATATO_INTERACTIVE_FIXTURE_POLICY=/absolute/path/to/policy.json

matato-testing describe --id widget-crud
matato-testing execute --id widget-crud --fixture widget-fixture --verbose
```

Select a suite or scenario explicitly. `execute --all` excludes interactive browser suites even when you supply `--origin`. Do not pass `--url` or `--profile`: the target and lifecycle come only from the operator policy. No staged verification, agent, healing, or retries are required. A mismatch exits `1`. A missing fixture or browser, denied scope, uncompleted interaction, cancellation, or unsafe cleanup exits `2`. Cleanup still runs after an assertion failure, and unsafe cleanup stops further scenarios. Use the current console result and `.matato-testing/results/latest.json` as described in the [CLI docs](cli.md#reports).
