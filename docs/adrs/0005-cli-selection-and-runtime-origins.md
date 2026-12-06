# ADR 0005: Explicit CLI selection and runtime origins

**Status:** Accepted. **Baseline:** `edf6d59`.

## Decision

Separate three questions: **what is saved** (`describe`), **what may run** (`execute`), and **which app to test** (`--origin`). Make a clean replacement. Do not keep aliases, add migration warnings, detect retired syntax, or rewrite old manifests. This decision changes the CLI and the Pi slash command together.

### 1. Entry points: select before doing work

```mermaid
flowchart LR
  Shell --> Parse[Rust CLI parser]
  Pi[Pi slash command] --> Parse
  Parse --> Help[Help only]
  Parse --> Review[Describe request]
  Parse --> Run[Execute request]
```

1. Bare `execute` prints usage, exits successfully, and does not discover suites, start a target, or write a report. Show describe usage for bare `describe` too.
2. Use `--all` or `--id ID` instead of a positional selector. The selectors are mutually exclusive. `--id` first selects an exact catalog directory ID. Otherwise it selects a unique scenario across the catalog. An ambiguous scenario is an error; do not guess.
3. Keep parsing and help in Rust. Pi passes arguments through and shows matching usage. No shell expansion, quoting workaround, or agent call is needed.

| Command | Result |
| --- | --- |
| `describe --all` | Full descriptions of all saved suites and scenarios, including entries excluded from bulk execution. No bindings required. |
| `describe --id ID` | Full description of the selected suite or scenario. |
| `describe --scenarios` or `describe --all --scenarios` | Print only scenario IDs, including standalone scenarios and scenarios inside named suites. |
| `describe --id ID --scenarios` | Print only scenario IDs in that selection. |
| `describe --suites` | Print only named suite IDs from `.matato-testing/suites/`. Never list a standalone entry merely because its file is named `suite.json`. |
| `execute --id ID` | Run that selection with the bindings required for its kind. |
| `execute --all` | Run all eligible selections in catalog ID order. Interactive browser suites are never eligible for bulk execution. |

### 2. Domain: resolve the selection, then bind targets

```mermaid
flowchart TD
  Select[Catalog selection] --> Review{Describe?}
  Review -->|yes| Read[Read manifests without bindings]
  Review -->|no| Eligible[Apply selection rules]
  Eligible --> Check[Check required direct origin across selection]
  Check -->|missing| Stop[Stop before the first suite]
  Check -->|ready| Bind[Bind each suite by kind]
  Bind --> Replay[Replay one suite and one scenario at a time]
```

1. Reuse catalog discovery, ID validation, and exact-ID precedence. Retain the source layout when listing entries: the catalog spans both `suites/` and `scenarios/`, but `--suites` means only the former. Iterate in catalog ID order and retain scenario declaration order. Scenario listings print one ID per scenario, without headings or synthetic qualified IDs. Listing a duplicate does not make it selectable by an ambiguous ID.
2. Keep the existing bulk inclusion rules except for the new required direct HTTP binding. Exclude interactive browser suites even if `--origin` is present. Keep the verified-suite rules for missing bindings. If any selected direct HTTP suite needs `--origin` and it is absent, name an affected suite and stop **before any suite starts**, including suites that do not need an origin. An all-excluded selection still blocks; report the exclusion reason.
3. Run suites sequentially and scenarios in declared order. Remove suite-level parallel dispatch, the `--suite-mode` flag, and its tests. Do not add a manifest scheduling field. This decision concerns suites and scenarios, not repeated requests within one HTTP step.
4. Bind direct targets at execution, not while reading descriptions. A runtime origin supplies the scheme, host, and optional port, not an API path prefix. Put `/api` prefixes in the request paths. Preserve existing per-adapter transport restrictions. Paths must not replace the authority (for example via `//other-host`).

| Suite or operation | Target after this change |
| --- | --- |
| Direct HTTP steps and cleanup | Require `--origin`; remove manifest `base_url` and absolute destinations. Resolve paths against the runtime origin. |
| Direct WebSocket connect | Store a path. Derive `ws` from `http` or `wss` from `https`, retaining the app host and port. |
| HTTP endpoint-based bearer login | Store the login path. Resolve it against `--auth-origin`, defaulting to `--origin`. The override applies to login only. Environment-token identities do not contact a login endpoint. |
| Existing-app interactive browser | Remove manifest `origin`. An interactive manifest without `fixture` uses `--origin` and still requires `--id`. Preserve browser gateway restrictions. |
| Managed interactive browser | A manifest with `fixture` still uses the operator fixture policy and its owned target. A runtime origin cannot redirect it. |
| Verified replay and command suites | Preserve exact saved bindings, including the verified `--url` check where applicable. Do not reinterpret `--origin` as permission to override a receipt, fixture, or command profile. |

Keep login credentials scoped to the login request and bearer tokens scoped to the app origin. Preserve HTTPS and loopback rules, preflight checks, send-time origin checks, no redirects, and redaction. An auth override does not authorize an API request or a browser navigation to that origin.

### 3. Outputs: distinguish inventory from execution evidence

```mermaid
flowchart LR
  Help[Help] --> Stdout[stdout]
  Read[Read manifests] --> Details[Descriptions or newline-delimited IDs]
  Details --> Stdout
  Replay[Sequential replay] --> Progress[Scenario progress on stderr]
  Replay --> Summary[Terminal summary and latest.json]
```

1. Help and inventory are read-only. Neither contacts a target, resolves credentials, nor replaces `.matato-testing/results/latest.json`. Descriptions no longer print a saved direct browser origin.
2. Preserve execution progress, result ordering, redaction, and verdict reporting. Distinguish a missing required origin from having no eligible suites. Do not describe a skipped interactive suite as a failed browser test.

## Before and after: one saved browser suite

```mermaid
flowchart LR
  Old[Positional suite ID] --> Saved[Origin from suite.json] --> Browser[Browser replay]
  New[--id web-settings] --> Runtime[Origin from --origin] --> Browser
```

```sh
matato-testing describe --suites
matato-testing describe --id web-settings --scenarios
matato-testing execute --id web-settings --origin http://localhost:4001
matato-testing execute --all --origin https://api.example.test --auth-origin https://login.example.test
```

The last example can run eligible direct HTTP suites. It does **not** run the four interactive `matato-pi` suites. To move those manifests to the new format, remove the saved `origin` and supply it when explicitly executing each suite. Updating another repository is separate work.

## Implementation map

```text
[ADDED]    docs/adrs/0005-cli-selection-and-runtime-origins.md
[MODIFY]   extensions/matato-testing.ts                 Pi usage and argument forwarding checks
[MODIFY]   crates/matato-testing/src/
           cli_args.rs, main.rs                         typed selectors, help, inventory, bindings
           contract/{catalog,review,load,interactive}.rs discovery, target-independent manifest reads
           contract/http.rs, contract/http/             path-only direct HTTP, login and WebSocket inputs
           describe.rs                                  full catalog and ID-only outputs
           execution.rs, execution/                     selection preflight and sequential dispatch
           http_replay/, browser_replay/                runtime endpoint resolution and adapter handoff
[MODIFY]   crates/matato-testing/tests/                 CLI, catalog, HTTP/auth/socket and browser coverage
[MODIFY]   docs/{cli,http-suites,interactive-browser}.md CLI and manifest reference
[MODIFY]   skills/matato-testing/, examples/pilot/       authoring guidance and runnable examples
```

Use the existing parser → service → catalog/adapter split. Do not put manifest parsing or target policy in the Pi extension. Remove suite-level parallel code without deleting helpers still used by HTTP repeat. Do not add a new scheduling service or a compatibility layer.

## Acceptance checks

- Bare `execute` succeeds, prints help, sends no requests, and leaves an earlier report untouched. Every describe and inventory form works offline with no origin or secrets.
- Given one standalone scenario and one named suite with two scenarios, `--suites` prints only the named suite ID; `--scenarios` prints all three scenario IDs. Test suite-ID precedence and ambiguous scenario lookup separately.
- With a mixed catalog, `execute --all` without a required direct origin starts **zero** suites. With the origin supplied, eligible suites run in ID order, interactive suites remain excluded, and steps keep declaration order.
- Run an unchanged path-only suite against two test origins. Check the recipient and path for HTTP, cleanup, and WebSocket traffic. Test the default and separate login origins. Verify that only login credentials reach the login endpoint and only the app receives the bearer token.
- Execute a named existing-app browser suite with `--origin`. Confirm managed and verified replay still require their own trusted bindings. Update CLI help, Pi usage, authored manifests, and examples together.

## History

[PR #6](https://github.com/matato-labs/matato-testing/pull/6) introduced the standalone catalog layout and parallel suite mode. [PR #11](https://github.com/matato-labs/matato-testing/pull/11) made interactive replay explicit and sequential. [PR #9](https://github.com/matato-labs/matato-testing/pull/9) separated login credentials from bearer-token recipients. [PR #12](https://github.com/matato-labs/matato-testing/pull/12) added existing-app browser replay with a saved origin. This decision keeps explicit interactive selection and the credential boundaries, removes suite-level parallelism, and moves direct target selection to execution.
