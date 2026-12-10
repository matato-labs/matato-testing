# MatatoTesting CLI

Save declarative HTTP, WebSocket, or interactive browser scenarios in `suite.json`. Review them with `describe`. Only an explicit `execute` runs them. Do not generate test code or scripts.

## Set up

1. On Linux x86_64, download `matato-testing-linux-x86_64.tar.gz` from [GitHub Releases](https://github.com/matato-labs/matato-testing/releases). Extract it with `tar -xzf matato-testing-linux-x86_64.tar.gz`. The binary is built on Ubuntu 24.04. Each `main-<commit>` release identifies the commit that passed CI. Alternatively, on Linux or macOS, install from the checkout with Rust 1.95+: `cargo install --path crates/matato-testing --locked`. Both builds include the browser adapter. [Browser replay](#browser-adapter) requires Linux and a separately installed browser and driver. To omit the adapter when building from source, add `--no-default-features`.
2. Put the extracted `matato-testing` binary in a directory on `PATH`, or make sure the Cargo binary directory is on `PATH` if you installed from source. Run from the project directory containing `.matato-testing/`. Git and commits are optional. The project can be a subdirectory of a repository.
3. To use Pi, trust and load the package with `pi -e /absolute/path/to/matato-testing`. Ignore `.matato-testing/results/` in the project.

## Open a suite run map

Run `matato-testing report` from the directory containing `.matato-testing/`. Open the printed `.matato-testing/results/run-map.html` file and select a suite. The map shows its declared paths and the verdicts from `latest.json`. Without a saved result, it shows declarations only. Run the command again to refresh the same file. It does not execute tests, contact a target, or require Node.js.

## Write an HTTP suite

1. Use `/matato-testing plan <request>` in Pi, or write [one HTTP config per scenario](http-suites.md) at `.matato-testing/scenarios/<scenario-id>/suite.json`.
2. Run `matato-testing execute --id <scenario-id> --origin <app-origin>` from the project root. No verification receipt or fixture policy is required. Only run trusted configs: requests can change the target.

## Library-only verification

The CLI does not stage, verify, or revise drafts. This workflow is available through the Rust library for policy-gated HTTP and read-only browser suites.

For older HTTP and browser suites, remove `version` from `suite.json` and nested `recipe` objects. For verified suites, the old receipt covers the original manifest bytes. Archive the old suite outside the suite catalog before you stage and verify the updated suite under the same ID.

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

## Describe

Use `describe` without options to print usage. In Pi, use `/matato-testing describe` with the same options. Neither help nor inventory contacts a target, resolves credentials, or replaces a report.

| Command | Output |
| --- | --- |
| `describe --all` | Full descriptions of all saved entries, even those excluded from bulk execution. |
| `describe --id ID` | Full description of one suite or scenario, including ordered step descriptions. |
| `describe --suites` | Named suite IDs from `.matato-testing/suites/` only. |
| `describe --scenarios` or `describe --all --scenarios` | Scenario IDs from both `suites/` and `scenarios/`. |
| `describe --id ID --scenarios` | Scenario IDs in the selected entry. |

ID lists print one ID per line, in catalog ID order and then scenario declaration order. `--id` first matches a catalog directory ID. Otherwise it must match a unique scenario across the catalog. Scenario lists retain duplicate IDs. Without an exact directory match, an ambiguous scenario ID is an error.

## Execute

Bare `execute` prints usage and succeeds without reading suites, starting targets, or writing a report. To run tests, choose either `--id ID` (the same selection as `describe`) or `--all`, not both. In Pi, use `/matato-testing execute` with the same options; replay does not call an agent.

For a prepared Linux DevPod, use [`--local CONTAINER_ID`](devpod.md) instead of `--origin`. This starts the synthetic app and runs direct replay inside the container. `--origin` still uses an already running instance and does not deploy anything.

| Suite | Required options |
| --- | --- |
| [Direct HTTP/WebSocket](http-suites.md) | `--origin <app-origin>`. Optional `--auth-origin <login-origin>` for endpoint login only. |
| Verified HTTP | `--url <base-url>` |
| Verified read-only browser | `--url <origin> --fixture <id>` |
| [Existing browser instance](interactive-browser.md#use-an-existing-instance) | `--id ID --origin <app-origin>`. No fixture policy. |
| [Managed interactive browser](interactive-browser.md#use-a-managed-fixture) | `--fixture <id>` and an operator fixture policy. Explicit suite or scenario selection only. |

```sh
matato-testing execute --id publish-and-poll --origin http://127.0.0.1:18765
matato-testing execute --all --origin https://api.example.test --auth-origin https://login.example.test
matato-testing execute --id health-check --url http://127.0.0.1:18765
```

An origin contains a scheme, host, and optional port, not an API prefix. Put the prefix in request paths. `--origin` does not replace a fixture target or verified binding. Verified suites require intact contents and the exact saved binding, but not the verification policy file or historical report.

`--all` discovers both catalog directories. It excludes interactive browser suites even with an origin, and skips verified suites without their required bindings. If any selected direct HTTP suite lacks an origin, the CLI names an affected suite and stops before starting **any** suite. If no suite is eligible, it reports the exclusion instead. Replay runs one suite at a time in catalog ID order. Scenarios and steps run in declaration order. [`repeat.mode`](http-suites.md#response-templates-and-repetition) controls only requests within one HTTP step.

### Reports

`execute` prints the suite ID, scenario ID, result, and elapsed time to stderr as each scenario finishes. The final summary on stdout shows the scenario table in report order and the first issue, if any. Add `--verbose` to `execute` for the step trace. Each run replaces `.matato-testing/results/latest.json` with a redacted snapshot of its verdict, scenarios, and optional Git provenance. Missing Git metadata does not block execution or change its exit code; unavailable revisions are `null`. A partial run replaces the previous snapshot, too. The snapshot does not contain step traces, screenshots, baselines, or regression history. If saving fails, use the terminal result, not an earlier snapshot. HTTP replay and JSON result saving work on Linux and macOS. Rust library verification still writes a separate Markdown report.

When a browser run saves screenshots, the CLI prints a `Screenshot report` path under `.matato-testing/results/runs/<run-id>/`. Open `report.md` to match each image to its step. The PNG files are in the same folder and sort in capture order (`screenshot-000001.png`, `screenshot-000002.png`, and so on). Each run starts at `000001`. The runner keeps previous folders. Delete them manually when you no longer need them, and keep `.matato-testing/results/` out of Git.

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

Verified browser suites and managed interactive fixtures capture one viewport screenshot after each executed action or assertion, including failed steps when safe. Existing instances require [explicit opt-in](interactive-browser.md#use-an-existing-instance). Capture is limited to declared navigation or URL assertion paths on the bound origin. The runner masks form fields, editable elements, and elements marked `data-sensitive`. Masking does not remove all sensitive content. Use only synthetic data. Skipped steps have no screenshot. Unsafe pages, capture errors, and evidence limits (2 MiB per image, 16 MiB per run) can also prevent capture without changing the test verdict.
