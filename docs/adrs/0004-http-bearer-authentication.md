# ADR 0004: Suite-scoped bearer authentication for HTTP tests

Status: Implemented for direct HTTP V5 suites.

## Decision and scope

Add optional `authentication` to direct HTTP V5 manifests. Each entry defines how to obtain a bearer token for one identity, keyed by `(primitive, primitive_id)`. A primitive is a domain type such as `user`, `account`, or `client`. Matato does not interpret it. A step selects its identity explicitly. There is no default identity or inherited auth. A step without `auth` receives no automatic Authorization header.

Load tokens before the first selected scenario. Cache each token in memory for that suite execution, then drop the cache. Do not refresh, persist, or share tokens between suite manifests, including under `execute '*'`. Treat a failed login as a setup failure, not a test assertion. Keep browser login as a normal UI flow. Do not add managed auth to WebSocket steps, command suites, or the library-only verified HTTP format.

## Entry points: Manifest and selection

```mermaid
flowchart LR
    A[execute suite ID, scenario ID, or wildcard] --> B[Load and validate HTTP V5 manifest]
    B --> C[Resolve base URL and select scenarios]
    C --> D[Select identities for suite setup]
    E[describe] --> F[Read saved scenario and step descriptions only]
```

1. Keep the existing `execute` arguments, directory layouts, and suite selection rules. `describe` remains offline and does not resolve secrets.
2. Validate the full manifest before making requests. Use the existing ID grammar for primitive labels and IDs. Reject duplicate identity pairs, unknown references, unsupported auth methods, and `auth` combined with a manually set `Authorization` header (case-insensitive). Validate references on both ordinary HTTP steps and cleanup. An ID can occur under more than one primitive. Explicitly reject auth declarations and references in verified HTTP if it shares the same manifest types.
3. A full-suite execution loads all declared identities. Execution of one scenario from a multi-scenario suite loads only identities referenced by that scenario's steps or cleanup. Validate unselected declarations and references structurally, but do not read their secret values or call their endpoints.

Example `suite.json`:

```json
{
  "version": 5,
  "kind": "http",
  "id": "account-access",
  "base_url": "https://api.example.test",
  "authentication": [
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
          "url": "https://identity.example.test/oauth/token",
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
  ],
  "scenarios": [{
    "id": "read-account",
    "steps": [
      {
        "id": "read-profile",
        "method": "GET",
        "path": "/me",
        "status": 200,
        "auth": {"method": "bearer", "primitive": "user", "primitive_id": "alice"}
      },
      {
        "id": "read-invoices",
        "method": "GET",
        "path": "/invoices",
        "status": 200,
        "auth": {"method": "bearer", "primitive": "client", "primitive_id": "billing"}
      }
    ]
  }]
}
```

An endpoint source is one setup request, not a full scenario step. It supports the existing HTTP method, `path` or `url`, headers, literal query pairs, expected `status` (2xx), and optional `timeout_ms`. Author at most one body: `body` for JSON, `body_text` for literal text, `body_bytes` for literal bytes, or `form` for URL-encoded name/value pairs. A complete `{"env":"NAME"}` value refers to one environment variable in a header value, JSON body value, or form value. In JSON, the substituted value is a string. There is no substring interpolation or substitution in field names, URLs, query strings, or ordinary scenario steps. Resolve form values before encoding them; use `application/x-www-form-urlencoded`. Use the usual JSON content-type default for JSON bodies. Supply login credentials through environment variables, not literal secret values in Git.

Do not accept scenario captures, polling, repetition, or an `auth` reference on a login request. `token_pointer` is a JSON Pointer into the successful response body. Both sources must produce a nonempty bearer token that conforms to the bearer token syntax. Reject missing, empty, or invalid credential values before use. A header value must also pass normal HTTP header validation.

## Domain: Setup and replay

```mermaid
sequenceDiagram
    participant R as HTTP runner
    participant S as Suite auth setup
    participant L as Login endpoint
    participant T as Suite target
    R->>S: Load selected identities once
    alt Identity uses an environment token
        S->>S: Read and validate token
    else Identity uses a login endpoint
        S->>L: Send request with resolved credentials
        L-->>S: Return expected status and JSON token
    end
    alt All required identities are ready
        S-->>R: Read-only token cache
        R->>T: Run scenario requests with a bearer header only where configured
        R->>T: Run required cleanup with its own auth reference
        R->>R: Drop token cache at suite end
    else An identity cannot load
        S-->>R: Safe setup failure
        R->>R: Block the suite without starting steps or cleanup
    end
```

1. Prepare auth inside the per-suite HTTP adapter, after manifest validation and scenario selection. Preserve the selection mode in both CLI execution and the HTTP library entry point. Validate resolved destinations and resolve required environment inputs before sending login requests. Fetch endpoint tokens once per identity in manifest order. Stop on failure or cancellation. Never run cleanup for a scenario that did not start. Other suites continue unless the run is cancelled.
2. Reuse the existing HTTP transport, timeout defaults and bounds, no redirects, no proxy, TLS verification, and the 1 MiB response limit. Use the existing JSON Pointer semantics, but keep tokens separate from scenario captures. Do not make token values available to path or body capture substitution.
3. Resolve a login `path` against the effective suite `base_url`. An explicitly configured login `url` may use a separate origin and is not rewritten by `--url`. Only send managed credentials and bearer tokens over HTTPS, except for HTTP to literal loopback addresses for local tests.
4. Check the final request URL at the common send boundary before attaching `Authorization: Bearer <token>`. Require an exact origin match (scheme, host, port) with the effective suite `base_url`. Reject a custom `Host` header on requests with managed auth or on login requests; use the URL authority. Check static authenticated destinations before any suite traffic and enforce the check at send time too. Unauthenticated steps keep their existing destination rules.
5. Use the same read-only cache for ordinary steps, poll attempts, sequential and parallel repeats, and cleanup. Keep it available for required cleanup after failure or cancellation. Do not retry login or refresh on `401`. A scenario response still follows the saved assertion, so an expected `401` can pass and an unexpected `401` fails the assertion.

Before this change, the direct HTTP adapter starts scenario replay after target resolution. After the change, suite auth is a separate setup stage before replay when configured. Suites without auth still follow the original path.

## Outputs: Verdict and evidence

```mermaid
flowchart LR
    A[Suite auth result] --> B[Safe setup status and diagnostic]
    C[Scenario and cleanup results] --> D[Suite outcome]
    B --> D
    D --> E[Terminal and saved run report]
```

1. Report auth setup failures as `blocked` (exit 2 for a run blocked by auth). Put a fixed reason on the suite outcome so it reaches the terminal and `latest.json`. Reasons include missing environment input, rejected login status, invalid token response, and disallowed destination. Show validated identity labels in suite setup evidence, not in a fake scenario. Mark selected scenarios as not run in progress and reports. Mark cleanup as not required because no scenario started.
2. Keep credentials, token values, environment values, full login URLs, query strings, and login bodies out of terminal output and reports, including verbose output. Prefer status and timing to request or response body details for auth setup. Never render raw HTTP or parsing errors. Use the existing evidence projection for scenario traffic, which already masks paths and excludes Authorization header values. Do not enable HTTP wire tracing with secrets. This controls Matato's managed credentials and output, not logs on the receiving server.

## Implementation map

```text
crates/matato-testing/
├── src/contract/http.rs          MODIFIED: direct-suite config and reference checks
├── src/contract/http/auth.rs     ADDED: typed sources, identity references, login validation
├── src/execution.rs              MODIFIED: preserve whole-suite vs single-scenario selection
├── src/http_replay.rs            MODIFIED: setup gate and shared request path
├── src/http_replay/auth.rs       ADDED: secret resolution, login and token cache
├── src/http_replay/exchange.rs   ADDED: shared URL resolution and HTTP transport
├── src/http_replay/repeat.rs     MODIFIED: pass auth context to repeat attempts
├── src/evidence.rs               MODIFIED: suite setup evidence scope
├── src/evidence/diagnostic.rs    MODIFIED: safe auth diagnostics
├── src/report/                   MODIFIED: show suite setup without a fake scenario
└── tests/                        MODIFIED: exercise saved HTTP execution and reports
docs/http-suites.md               MODIFIED: document auth authoring and examples
```

Keep the auth configuration and runtime secret handling in separate modules. This keeps validation offline and avoids exposing secrets to manifest review, discovery, or the verified fixture-policy workflow. Reuse HTTP request mechanics rather than introducing a second HTTP client or a second auth-specific assertion engine.

## Acceptance checks

Use local HTTP fixtures and synthetic secrets passed to the CLI process. Verify that two identities send the correct bearer headers, that endpoint tokens are obtained once per suite and reused across scenarios, and that cleanup, poll attempts, and repeats use the selected identity without reauthenticating. Check that credential values with special characters arrive intact in JSON and URL-encoded forms, and that header credentials pass through header validation. Execute a single scenario with only its inputs available, including cleanup inputs. Run suites with matching identity labels under a wildcard and verify that each sends its own token.

Verify that a missing environment input, login error, malformed token, or invalid destination blocks the suite without scenario or cleanup traffic, and that a separate suite can still run. Check that the runner does not follow a login redirect, rejects an off-origin bearer destination (including after a `--url` override), and never sends the token there. Check that known synthetic credentials and tokens do not appear in verbose output or the saved run report. Keep existing unauthenticated suites and verified-format restrictions intact.
