# MatatoTesting CLI

New HTTP and WebSocket scenarios use one `suite.json`. The config describes the client steps; an explicit `execute` runs them. Do not generate test code or scripts.

## Set up

1. On Linux, build from the MatatoTesting checkout with Rust 1.89+ and a trusted, prefilled Cargo cache: `cargo build --locked --offline -p matato-testing`.
2. Add the absolute `target/debug/` directory to `PATH`. Run from the project Git worktree root, which must have a commit, or pass `--root "$root"`.
3. To use Pi, trust and load the package with `pi -e /absolute/path/to/matato-testing`. Ignore `.matato-testing/drafts/` and `.matato-testing/results/` in the project.

## Write an HTTP suite

1. Use `/matato-testing plan <request>` in Pi, or write [one HTTP config](http-suites.md) at `.matato-testing/suites/<suite-id>/suite.json`.
2. Run `matato-testing execute <suite-id>` from the project root. No verification receipt or fixture policy is required. Only run trusted configs: requests can change the target.

## Draft and verify

Use this separate V4 workflow if you want policy-gated verification or need the existing read-only browser or pinned command formats:

1. Write one [HTTP](http-suites.md) or [read-only browser](#optional-browser-adapter) `suite.json`. Put it in the [draft bundle](#draft-bundle).
2. Stage with `matato-testing plan --root "$root" --draft-stdin < draft.json`. Exit `2` with a draft ID means staged. Nothing has run or been saved under `suites/`.
3. Use a separate [operator policy](#operator-fixture-policy). Verify with `matato-testing plan --root "$root" --verify "$draft_id" --fixture-policy "$operator_policy"`. Pi may run this only with explicit authorization for this fixture and exact scope, and the supplied policy file.
4. Read the verdict and fresh report. Only a full pass with required cleanup saves the suite. The CLI writes `verification.json`. Saved replay is a separate request.

Do not retry a blocked or cleanup-failed run. After an assertion failure with successful cleanup, the operator may supply a fresh or reset fixture at the same binding and run `matato-testing plan --root "$root" --revise "$draft_id"` once. Verify that new ID with the same unchanged policy. The CLI copies the draft without changing assertions, inputs, or timing. Do not re-stage to bypass the limit.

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

For CLI-only text requests, set `MATATO_PLANNER` to an absolute path to a trusted local adapter and run `matato-testing plan <request...>`. The adapter runs from the project root with a cleared environment. It reads `{"version":1,"request":"…"}` on stdin and writes the draft bundle to stdout. This only stages the draft.

### Operator fixture policy

The operator supplies a separate JSON file (max 64 KiB) for a disposable synthetic fixture at a numeric HTTP loopback origin with an explicit nondefault port. The binding must match. Do not generate, edit, or infer the policy from the draft or a prior approval. The operator owns fixture identity, initial state, and endpoint behavior. This is not a sandbox or authentication.

```json
{"url":"http://127.0.0.1:18765/","get":["/health"],"resources":{"/widgets":"/id"}}
```

- `get` lists literal bodyless GET paths the operator knows are read-only.
- `resources` maps a collection path to the JSON Pointer for its new ID. It authorizes one bodyless POST per scenario and one cleanup DELETE of the same ID at `<collection>/{capture}`. Only list a collection if POST creates a new owned resource and DELETE `204` removes it and its effects. Unknown IDs and incomplete cleanup block publication.
- Omit unused fields. The CLI does not start or reset the fixture or send credentials.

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

Use `--root <git-root>` from another directory. In Pi, use `/matato-testing describe <id>`. The command reads only the saved manifest. It requires no target binding and creates no report. It shows the scenario description and an ordered table of step descriptions. Execution and reports omit these descriptions.

## Execute

Use a saved suite ID or unique scenario ID. A suite ID takes precedence. Verified V4 and approved V3 suites require intact contents and the exact saved binding. Saved replay does not need the policy file or historical report.

| Suite | Required options |
| --- | --- |
| [HTTP](http-suites.md) | V5: uses `base_url` from the config; `--url` overrides it. V2–V4: `--url <base-url>` is required. |
| Browser | `--url <origin> --fixture <id>` |
| [Command](v1-contract.md) | `--profile <id>` |

```sh
matato-testing execute health-check --url http://127.0.0.1:18765
matato-testing execute '*' --url http://127.0.0.1:18765
```

In Pi use `/matato-testing execute <id>` or `/matato-testing execute *` with the same options. Replay does not call an agent, edit assertions, or retry. Quote `'*'` in a shell. Wildcard runs in suite-ID order, includes V5 HTTP suites with configured URLs, and skips legacy suites that lack binding options. Invalid suites or no eligible suites block.

Legacy V1 command, V2 HTTP, and approved V3 suites still replay. `run`, `validate`, and `publish-baseline` are not aliases.

### Reports

The terminal shows a scenario table and the first issue, if any. Add `--verbose` to `execute` for the full step trace. Read the fresh redacted `.matato-testing/results/runs/<run-id>/report.md` for details grouped by scenario and Git provenance. Do not substitute an old report.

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

V4 allows only same-origin bodyless GET on allowed paths. JavaScript, service workers, downloads, redirects, and popups are disabled. Approved V3 can still replay `click` and `fill` and bounded same-origin form POST. Neither format resets app data.
