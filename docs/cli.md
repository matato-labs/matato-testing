# MatatoTesting CLI

New HTTP and WebSocket scenarios use one `suite.json`. The config describes the client steps; an explicit `execute` runs them. Do not generate test code or scripts.

## Set up

1. On Linux, build from the MatatoTesting checkout with Rust 1.89+ and a trusted, prefilled Cargo cache: `cargo build --locked --offline -p matato-testing`.
2. Add the absolute `target/debug/` directory to `PATH`. Run from the current project's Git worktree root, which must have a commit.
3. To use Pi, trust and load the package with `pi -e /absolute/path/to/matato-testing`. Ignore `.matato-testing/results/` in the project.

## Write an HTTP suite

To establish a baseline, use `/matato-testing plan <request>` in Pi and review the exact candidate and target before you approve its first run. See [Establish or replace a baseline](#establish-or-replace-a-baseline).

To run without a baseline, write [one HTTP config](http-suites.md) at `.matato-testing/suites/<suite-id>/suite.json`, then run `matato-testing execute <suite-id>`. No verification receipt or fixture policy is required. Only run trusted configs: requests can change the target.

## Library-only verification

The CLI does not stage, verify, or revise policy-gated drafts. This workflow is available through the Rust library for policy-gated HTTP, read-only browser, or pinned command suites. Existing verified suites still work with `describe` and `execute`.

Use `planning::stage` with the draft bundle below, then `planning::verify` with a separate [operator policy](#operator-fixture-policy). Run verification only with explicit authorization for the fixture and scope. Only a full pass with required cleanup writes the suite and its `verification.json` receipt.

Do not retry a blocked or cleanup-failed run. After an assertion failure with successful cleanup, use `planning::revise` once after the operator provides a fresh or reset fixture at the same binding. Verify the new ID with the same unchanged policy. The revision does not change assertions, inputs, or timing. Do not stage a new draft to bypass the limit.

### Draft bundle

Send one UTF-8 JSON object (up to 4 MiB). Use a positive revision and describe the target, initial state, inputs, checks, side effects, cleanup, and exclusions. Put the exact manifest text in `files["suite.json"].content`. Do not include secrets, executables, or receipts.

```json
{
  "id": "health-check",
  "revision": 1,
  "plan": "On the disposable fixture, GET /health and require 200. No setup writes or cleanup. Other endpoints are out of scope.",
  "binding": {"kind":"http","url":"http://127.0.0.1:18765"},
  "files": {
    "suite.json": {
      "content": "{\"version\":4,\"id\":\"health-check\",\"kind\":\"http\",\"recipe\":{\"version\":2,\"id\":\"health-check\",\"scenarios\":[{\"id\":\"health.ok\",\"steps\":[{\"id\":\"health\",\"method\":\"GET\",\"path\":\"/health\",\"status\":200}]}]}}"
    }
  }
}
```

For a browser draft, set `binding` to `{"kind":"browser","url":"http://127.0.0.1:18765","fixture":"shop"}` with the operator's actual fixture values.

### Operator fixture policy

The operator supplies a separate JSON file (max 64 KiB) for a disposable synthetic fixture at a numeric HTTP loopback origin with an explicit nondefault port. The binding must match. Do not generate, edit, or infer the policy from the draft or a prior approval. The operator owns fixture identity, initial state, and endpoint behavior. This is not a sandbox or authentication.

```json
{"url":"http://127.0.0.1:18765/","get":["/health"],"resources":{"/widgets":"/id"}}
```

- `get` lists literal bodyless GET paths the operator knows are read-only.
- `resources` maps a collection path to the JSON Pointer for its new ID. It authorizes one bodyless POST per scenario and one cleanup DELETE of the same ID at `<collection>/{capture}`. Only list a collection if POST creates a new owned resource and DELETE `204` removes it and its effects. Unknown IDs and incomplete cleanup block publication.
- Omit unused fields. Verification does not start or reset the fixture or send credentials.

### Browser policy: read-only fixtures

```json
{"url":"http://127.0.0.1:18765/","browser":{"fixture":"shop","fixture_check_path":"/state","get":["/"]}}
```

Pin the exact origin, fixture ID, state endpoint, and literal read-only page paths. Use self-contained synthetic pages. The runner checks the actual empty app state before replay and after browser cleanup. It does not reset the fixture.

### Command policy: existing pinned managed fixture

V4 command suites reuse an existing trusted harness. Use `kind: "command"`, a V1 `recipe`, and `binding: {"kind":"command","profile":"managed"}` with the actual profile ID. Only `suite.json` and `plan.md` may be new.

```text
{
  "profile": "managed",
  "target": "http://127.0.0.1:18765/",
  "files": {
    ".matato-testing/project.json": "<SHA-256 of exact profile bytes>",
    "fixture/entrypoint": "<SHA-256 of exact entrypoint bytes>"
  },
  "scenarios": {
    "widget": {"program":"fixture/entrypoint","args":["check"],"cwd":".","timeout_ms":1500}
  }
}
```

Pin the target, profile, lifecycle and replay entrypoints, and all helper files. Name extra inputs in the draft's `references`. Pin each invocation's program, args, cwd, and timeout. Do not edit the harness or depend on unpinned inputs or unknown host state. The [command contract](v1-contract.md) applies to staged and saved runs. Managed `stop` must verify that owned state is gone before exiting zero. V4 does not support external profiles.

## Describe

Review one scenario or all scenarios in a suite:

```sh
matato-testing describe publish-and-poll
matato-testing describe job-check
```

In Pi, use `/matato-testing describe <id>`. The command reads only the saved manifest. It requires no target binding and creates no report. It shows the scenario description and an ordered table of step descriptions. Execution and status omit these descriptions.

## Execute

Use a saved suite ID or unique scenario ID. A suite ID takes precedence. Verified suites require intact contents and the exact saved binding. Saved replay does not need the policy file or historical report.

| Suite | Required options |
| --- | --- |
| [Direct HTTP/WebSocket](http-suites.md) | Uses `base_url` from the config. `--url` overrides it. |
| Verified HTTP | `--url <base-url>` |
| Browser | `--url <origin> --fixture <id>` |
| [Command](v1-contract.md) | `--profile <id>` |

```sh
matato-testing execute health-check --url http://127.0.0.1:18765
matato-testing execute '*' --url http://127.0.0.1:18765
```

In Pi use `/matato-testing execute <id>` or `/matato-testing execute *` with the same options. Replay does not call an agent, edit assertions, or retry. Quote `'*'` in a shell. Wildcard runs in suite-ID order, includes direct HTTP suites, and skips verified suites that lack binding options. Invalid suites or no eligible suites block.

### Establish or replace a baseline

For a direct HTTP or WebSocket suite, stage the proposed manifest at `.matato-testing/results/candidates/<suite-id>.json`. Review its exact contents and every target it will contact. After approval, pass the SHA-256 digest of those exact bytes:

```sh
sha256sum .matato-testing/results/candidates/health-check.json
matato-testing execute health-check --approve-baseline <approved-sha256>
```

This mode accepts one suite ID and no binding overrides. It runs the whole candidate once. A full pass with successful required cleanup saves `suite.json` and `baseline.json` under `.matato-testing/suites/<suite-id>/`. Commit both together. Use the same ID when you approve a replan. A failed or blocked candidate leaves the saved plan and baseline unchanged.

### Current status

The terminal shows the verdict, first issue, and open regressions. Add `--verbose` for the step trace. The CLI writes one redacted, Git-ignored `.matato-testing/results/status.json` instead of a report for each run. A scenario-only run leaves sibling results unchanged. Existing reports stay untouched.

A regression is an assertion failure for a scenario that passed in the active baseline on the same suite revision and effective target. If there is no matching baseline, the CLI records the result without marking it as a regression. A blocked run or a run on a different target cannot clear an open regression. A comparable pass or an approved, passing replan clears it. Regular runs do not change tracked baselines. Policy-gated Rust library verification retains its own report as publication evidence.

| Exit | Result |
| --- | --- |
| `0` | Pass |
| `1` | Assertion failed |
| `2` | Blocked, including setup or cleanup failure |
| `3` | Invocation or runner error; no test verdict |

## Optional browser adapter

1. Build with Rust 1.95+ and prefilled dependencies: `PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo build --locked --offline -p matato-testing --features browser`.
2. Set `MATATO_BROWSER_DRIVER_DIR` to the absolute path of a trusted Playwright 1.65.1 bundle with `node`, `package/cli.js`, and `package/package.json`. Set `MATATO_BROWSER_CHROMIUM` to the absolute path to Chromium `159.0.8154.6`. Replay does not download either.
3. Set `version: 4`, `kind: "browser"`, `id`, `origin`, `fixture`, `fixture_check_path`, and ordered `scenarios` (`{id, steps}`) in `suite.json`. The state endpoint must return `200` and exactly `{"fixture":"<id>","state":"empty","synthetic":true}` for the actual app state.

Each step has `id`, `action`, and optional `timeout_ms` (1–300000; default 5000). Use `navigate` or `assert_url` with `path`, `assert_visible` with `selector`, or `assert_text` with `selector` and exact `text`. Selectors use `{test_id}` or `{role, name}` and must match once.

Browser replay allows only same-origin bodyless GET on allowed paths. JavaScript, service workers, downloads, redirects, and popups are disabled. Replay does not reset app data.
