# MatatoTesting CLI

Save declarative HTTP, WebSocket, or interactive browser scenarios in `suite.json`. Review them with `describe`. Only an explicit `execute` runs them. Do not generate test code or scripts.

## Set up

1. On Linux or macOS, install from the MatatoTesting checkout with Rust 1.95+: `cargo install --path crates/matato-testing --locked`. This build includes the browser adapter. Browser replay requires Linux. To omit the adapter, add `--no-default-features`.
2. Make sure the Cargo binary directory is on `PATH`. Run from the project directory containing `.matato-testing/`. Git and commits are optional. The project can be a subdirectory of a repository.
3. To use Pi, trust and load the package with `pi -e /absolute/path/to/matato-testing`. Ignore `.matato-testing/results/` in the project.

## Write an HTTP suite

1. Use `/matato-testing plan <request>` in Pi, or write [one HTTP config per scenario](http-suites.md) at `.matato-testing/scenarios/<scenario-id>/suite.json`.
2. Run `matato-testing execute <scenario-id>` from the project root. No verification receipt or fixture policy is required. Only run trusted configs: requests can change the target.

## Library-only verification

The CLI does not stage, verify, or revise drafts. This workflow is available through the Rust library for policy-gated HTTP, read-only browser, or pinned command suites.

Remove `version` from older `suite.json` files and nested `recipe` objects. For verified suites, the old receipt covers the original manifest bytes. Archive the old suite outside the suite catalog before you stage and verify the updated suite under the same ID.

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
      "content": "{\"id\":\"health-check\",\"kind\":\"http\",\"recipe\":{\"id\":\"health-check\",\"scenarios\":[{\"id\":\"health.ok\",\"steps\":[{\"id\":\"health\",\"method\":\"GET\",\"path\":\"/health\",\"status\":200}]}]}}"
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

Command suites reuse an existing trusted harness. Use `kind: "command"`, a `recipe`, and `binding: {"kind":"command","profile":"managed"}` with the actual profile ID. Only `suite.json` and `plan.md` may be new.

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

Pin the target, profile, lifecycle and replay entrypoints, and all helper files. Name extra inputs in the draft's `references`. Pin each invocation's program, args, cwd, and timeout. Do not edit the harness or depend on unpinned inputs or unknown host state. The [command contract](v1-contract.md) applies to staged and saved runs. Managed `stop` must verify that owned state is gone before exiting zero. Command suites do not support external profiles.

## Describe

Review one scenario or all scenarios in a suite:

```sh
matato-testing describe publish-and-poll
```

In Pi, use `/matato-testing describe <id>`. The command reads only the saved manifest. It requires no target binding and creates no report. It shows the scenario description and an ordered table of step descriptions. Execution and reports omit these descriptions.

## Execute

Use a saved suite ID or unique scenario ID. A suite ID takes precedence. Verified suites require intact contents and the exact saved binding. Saved replay does not need the policy file or historical report.

| Suite | Required options |
| --- | --- |
| [Direct HTTP/WebSocket](http-suites.md) | Uses `base_url` from the config. `--url` overrides it. |
| Verified HTTP | `--url <base-url>` |
| Verified read-only browser | `--url <origin> --fixture <id>` |
| [Existing browser instance](interactive-browser.md#use-an-existing-instance) | Uses the saved `origin`. No binding options or fixture policy. Explicit suite or scenario selection only. |
| [Managed interactive browser](interactive-browser.md#use-a-managed-fixture) | `--fixture <id>` and an operator fixture policy. Explicit suite or scenario selection only. |
| [Command](v1-contract.md) | `--profile <id>` |

```sh
matato-testing execute health-check --url http://127.0.0.1:18765
matato-testing execute '*' --suite-mode sequential
matato-testing execute '*' --suite-mode parallel
```

In Pi use `/matato-testing execute <id>` or `/matato-testing execute *` with the same options. Replay does not call an agent, edit assertions, or retry. Quote `'*'` in a shell. Wildcard discovers both `.matato-testing/scenarios/` and `.matato-testing/suites/`. It includes direct HTTP suites, skips verified suites that lack binding options, and excludes interactive browser suites. Invalid suites or no eligible suites block.

`--suite-mode sequential` is the default and runs suites in ID order. Use `--suite-mode parallel` to run up to eight suites at a time in ID-ordered batches. The report stays in ID order. Use parallel mode only when the suites can run concurrently without changing each other's state. This option does not change the order of steps inside each suite. Set [`repeat.mode`](http-suites.md#response-templates-and-repetition) to control requests within a repeated step.

### Reports

`execute` prints the suite ID, scenario ID, result, and elapsed time to stderr as each scenario finishes. In parallel mode, rows appear in completion order. The final summary on stdout still shows the scenario table in report order and the first issue, if any. Add `--verbose` to `execute` for the step trace. Each run replaces `.matato-testing/results/latest.json` with a redacted snapshot of its verdict, scenarios, and optional Git provenance. Missing Git metadata does not block execution or change its exit code; unavailable revisions are `null`. A partial run replaces the previous snapshot, too. The snapshot does not contain step traces, screenshots, baselines, or regression history. If saving fails, use the terminal result, not an earlier snapshot. HTTP replay and JSON result saving work on Linux and macOS. Rust library verification still writes a separate Markdown report.

| Exit | Result |
| --- | --- |
| `0` | Pass |
| `1` | Assertion failed |
| `2` | Blocked, including setup or cleanup failure |
| `3` | Invocation or runner error; no test verdict |

## Browser adapter

The default build includes the browser adapter. Browser replay runs on Linux and still requires a separately provisioned browser and driver. Interactive replay also requires `/usr/bin/unshare` and enabled unprivileged user and network namespaces. This applies to both an [existing instance](interactive-browser.md#use-an-existing-instance) and a [managed fixture](interactive-browser.md#use-a-managed-fixture).

Set `MATATO_BROWSER_DRIVER_DIR` to the absolute path of a trusted Playwright 1.65.1 bundle with `node`, `package/cli.js`, and `package/package.json`. Set `MATATO_BROWSER_CHROMIUM` to the absolute path to Chromium `159.0.8154.6`. Installation from the checkout and replay do not download either.

For verified read-only browser suites, set `kind: "browser"`, `id`, `origin`, `fixture`, `fixture_check_path`, and ordered `scenarios` (`{id, steps}`) in `suite.json`. The state endpoint must return `200` and exactly `{"fixture":"<id>","state":"empty","synthetic":true}` for the actual app state.

Each step has `id`, `action`, and optional `timeout_ms` (1–300000; default 5000). Use `navigate` or `assert_url` with `path`, `assert_visible` with `selector`, or `assert_text` with `selector` and exact `text`. Selectors use `{test_id}` or `{role, name}` and must match once.

Browser replay allows only same-origin bodyless GET on allowed paths. JavaScript, service workers, downloads, redirects, and popups are disabled. Replay does not reset app data.
