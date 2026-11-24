# Build and use the standalone CLI

Use Linux, Git, and an existing Rust toolchain (core support target: 1.89 or newer). Build from the MatatoTesting Git root. The locked dependencies must already be in your trusted Cargo cache.

```sh
cargo build --locked --offline -p matato-testing
```

Use `target/debug/matato-testing` or put its directory on `PATH`. The only public operations are `plan` and `execute`. Legacy V1 command and V2 HTTP **file formats** still replay. The old `run`, `validate`, and `publish-baseline` commands are not aliases. Preflight is part of `execute`. Neither operation uses or replaces historical `latest.json` or baseline files.

```text
matato-testing plan [--root <git-root>] <request...>
matato-testing plan [--root <git-root>] --draft-stdin
matato-testing plan [--root <git-root>] --verify <draft-id> --fixture-policy <file>
matato-testing plan [--root <git-root>] --revise <draft-id>
matato-testing execute <id|'*'> [--root <git-root>] [--profile <id>] [--url <base-url>] [--fixture <id>]
```

`--root` defaults to the current directory only. It must be the consuming Git worktree root and have a commit. Ignore `.matato-testing/drafts/` and `.matato-testing/results/` in that repository.

## Draft and verify

Load this repository as a [local Pi package](https://pi.dev/docs/latest/packages) to discover both the skill and short command. In a Pi environment you control, use `pi -e /absolute/path/to/matato-testing` for one session, or configure that directory under `packages` for persistent discovery. Review and trust the package before loading it. The standalone `matato-testing` binary must be on `PATH` for replay.

In interactive Pi or RPC, use `/matato-testing plan I want to test the widget workflow`. The extension forwards `plan` to `/skill:matato-testing`; the skill stages the proposal. The operator can verify it directly, or can explicitly authorize the skill to use a named operator-controlled fixture policy for this request. In print mode run the standalone CLI or invoke the skill directly. There is no per-suite review command.

CLI-only `plan <request...>` takes a trusted local adapter via `MATATO_PLANNER` (absolute executable path). It joins the request arguments with spaces. The Linux adapter starts at the consuming root with a cleared environment, takes `{"version":1,"request":"…"}` on stdin, and emits the draft JSON on stdout. The CLI does not look for credentials or default planners. A usable adapter only stages the draft. It does not receive an operator policy or have a verification callback. This is not an execution path.

### Draft bundle

Pass a single UTF-8 JSON object (up to 4 MiB). The example proposes a synthetic HTTP health check; change it to match the actual disposable fixture before staging.

```json
{
  "id": "health-check",
  "revision": 1,
  "plan": "On the disposable loopback service, GET /health. Require 200. No setup writes or cleanup. Other endpoints are out of scope.",
  "binding": {"kind":"http","url":"http://127.0.0.1:18765"},
  "files": {
    "suite.json": {
      "content": "{\"version\":4,\"id\":\"health-check\",\"kind\":\"http\",\"recipe\":{\"version\":2,\"id\":\"health-check\",\"scenarios\":[{\"id\":\"health.ok\",\"steps\":[{\"id\":\"health\",\"method\":\"GET\",\"path\":\"/health\",\"status\":200}]}]}}"
    }
  },
  "references": []
}
```

Use a positive `revision` and state the target, fixture and initial state, inputs, steps, assertions, side effects, cleanup and exclusions. `files` maps suite-relative paths to objects with exact UTF-8 `content`. `references` names existing harness inputs by normalized root-relative path. Do not put secrets, executable files, `approval.json`, or `verification.json` in the candidate. Version 4 wraps a V2 HTTP or V1 command recipe with the same suite ID. The browser manifest uses its existing layout with version 4. `--draft-stdin` stages privately under `.matato-testing/drafts/<draft-id>/`, outside `execute` discovery. A valid staged draft, unavailable planner, or blocked verification returns `2`.

### Operator fixture policy

The operator writes this independent JSON file (max 64 KiB) and supplies its path explicitly. Keep it under operator control. It is not part of the draft bundle and must not come from the planner, a prior approval, or a fixture status response.

```json
{"url":"http://127.0.0.1:18765/","get":["/health"],"resources":{"/widgets":"/id"}}
```

```sh
matato-testing plan --verify "$draft_id" --fixture-policy "$operator_policy"
```

Use a dedicated, disposable synthetic fixture on a numeric HTTP loopback origin with an explicit nondefault port. The binding must match the policy. For HTTP, `get` authorizes literal bodyless GET paths that the operator knows are read-only. `resources` authorizes one bodyless POST per scenario to a listed collection, using the specified response JSON Pointer to capture the ID, and one cleanup DELETE of just that captured resource at `<collection>/{capture}`. By listing a collection, the operator confirms that a successful POST creates a new owned resource only, that the pointer returns its ID, and that an observed DELETE `204` removes it and all its effects. Do not grant a collection without that fixture contract. Omit unused maps or lists. The CLI does not follow redirects, use proxies or credentials, start or reset the fixture, or guess a binding. It rejects undeclared paths and methods and unpaired writes. An unknown created ID, missing required cleanup, or failed DELETE cannot pass.

This is a same-user local trust boundary: the CLI constrains a draft to the independent policy; it does not authenticate the operator, sandbox the planner, prove that a loopback process is the intended fixture, or protect against a user intentionally rewriting their own checkout. The operator owns fixture identity, initial state and the declared endpoint semantics. No real target or credentials are in scope.

Verification replays every candidate scenario, reports pass (`0`), assertion failure (`1`), blocked (`2`), or runner/report/publication error (`3`). Exit `0` means the suite was saved without replacing an existing suite. The CLI checks the candidate, covered files and exact policy snapshot before and after replay and rechecks before atomic publication. It creates a fresh report; its selector is `verify.<candidate-digest>.<policy-digest>`. `verification.json` records the revision, covered files, exact binding, policy digest and run ID (`reference`), and hashes these together with the candidate digest. Normal saved replay requires the exact binding and intact contents, not Pi, the policy file, or a historical report. Report and receipt are local evidence, not signatures.

An initial staged lineage is allowed one replay and, only after a reported assertion failure with no cleanup failure, one `plan --revise "$draft_id"` followed by one verification of that new ID. The fixture owner must provide a fresh or reset fixture at the same binding; reuse the exact unchanged policy file. The CLI increments the revision and copies the exact candidate contents, including assertions, inputs, and timing. Never re-stage to bypass the limit or retry a blocked run. A different requested test or revised policy needs a new explicit planning request. `execute` does not revise or retry.

### Browser policy: read-only fixtures

```json
{"url":"http://127.0.0.1:18765/","browser":{"fixture":"widgets","fixture_check_path":"/state","get":["/"]}}
```

Select the exact fixture ID, origin, application-state endpoint, and literal page paths independently of the draft. Only `navigate`, `assert_url`, `assert_visible`, and `assert_text` are supported for V4. The gateway forwards only bodyless GET requests to exact paths named by navigation steps; unlisted traffic blocks. Use self-contained synthetic pages. The operator must know these endpoints are read-only and that the separately named state endpoint reports the actual empty application state. It must return `200` and exactly `{"fixture":"widgets","state":"empty","synthetic":true}`. The runner checks it before replay and again after browser process cleanup; the report shows the two cleanup observations separately. This is not an automatic reset. Flows that mutate the application are unsupported. Use the pinned local browser provision below for both staged and saved replay. The operator trusts the provision files; the suite cannot select them.

### Command policy: existing pinned managed fixture

```text
{
  "profile": "managed",
  "target": "http://127.0.0.1:18765/",
  "files": {
    ".matato-testing/project.json": "<SHA-256 of exact profile file>",
    "fixture/entrypoint": "<SHA-256 of exact trusted executable>",
    "fixture/expected.json": "<SHA-256 of exact trusted helper input>"
  },
  "scenarios": {
    "widget": {"program":"fixture/entrypoint","args":["check"],"cwd":".","timeout_ms":1500}
  }
}
```

Use a pre-existing, operator-trusted managed profile with a start, readiness and stop contract. The target must exactly match the profile and be a numeric HTTP loopback origin with an explicit nondefault port. Pin the exact bytes of `project.json`, all lifecycle and replay entrypoints, and all checkout helper inputs; name helpers in the draft's `references`. The CLI binds declared file bytes and executable bits. Only `plan.md` and `suite.json` can be new. Each scenario invocation must match the operator's entrypoint, arguments, working directory and timeout. The pinned profile fixes lifecycle invocations. Do not use commands that dispatch arbitrary input, depend on unpinned checkout files or unknown host state, or touch real data. Trusted host interpreters and the OS are outside this file receipt. Keep fixture and harness under operator control and do not edit inputs while running.

The runner clears the inherited child environment for every V4 command phase, sets only `MATATO_TARGET` and `MATATO_RUN_ID`, and closes stdin. The harness must own its fixture lifecycle. `stop` must verify that owned state is gone before exiting zero. Its observed exit is the cleanup evidence; process supervision alone is not application cleanup. External profiles are unsupported for V4. These requirements remain in effect for saved V4 execute. Legacy V1 and approved V3 command execution retain their existing environment and format behavior.

## Execute

Use an exact saved suite or scenario ID. IDs are lower-case ASCII letters and digits separated by `.`, `-`, or `_`. A suite ID wins over a scenario ID. Without a matching suite, the scenario ID must be unique across recognized suites; only that scenario and its setup and cleanup run. Unknown or ambiguous IDs return `3`.

| Suite | Required explicit options |
| --- | --- |
| [Command](v1-contract.md) | `--profile <id>` from `project.json` |
| [HTTP](http-suites.md) | `--url <base-url>` including any base path |
| Browser | `--url <origin>` (no path beyond `/`) and `--fixture <id>` |

Verified V4 and approved V3 suites require the exact saved binding (using URL normalization). Single selections reject unused options. In Pi use `/matato-testing execute <suite-or-scenario-id>` or `/matato-testing execute *` with the same binding options as the CLI. The extension passes literal arguments directly to the CLI without calling a model. Wrap a whole value with spaces in single or double quotes, for example `/matato-testing execute order_execution --root "/path with spaces" --profile disposable`. There is no shell expansion, escape processing, or concatenation of quoted and unquoted text. To pass an argument containing both quote types, use the standalone CLI. Pass `*` as one argument; quote it in a shell:

```sh
matato-testing execute order-flow --profile managed
matato-testing execute '*' --url http://127.0.0.1:18765
```

Wildcard snapshots the suite IDs and runs them serially in byte order. It excludes known formats without their required options, but blocks malformed entries and eligible suites with invalid bindings or prerequisites. No eligible suites means blocked. There are no retries, assertion edits or agent calls. Command recipes are trusted code, not sandboxed. Use disposable targets. For a local engineering example, see the [HTTP pilot](../examples/pilot/pilot.md).

### Reports

The CLI prints a safe terminal summary and the fresh `.matato-testing/results/runs/<run-id>/report.md` path if it saved the report. This includes blocked preflight for a valid root and selection attempt. The report records Git provenance before replay and after cleanup when available, suite and scenario outcomes, and bounded, redacted evidence. It does not dump raw credentials, request bodies or command output. Do not substitute an old report on error. Review local evidence before sharing it.

| Exit | Execute outcome |
| --- | --- |
| `0` | All eligible work passed. |
| `1` | An assertion failed. |
| `2` | Blocked by a prerequisite, transport, cancellation, cleanup, or no eligible work. Blocked takes precedence over fail. |
| `3` | Invocation or runner error, including report failure. Not a test verdict. |

## Optional browser adapter

The optional `browser` feature uses `playwright-rs` `=0.21.1`, whose declared Rust minimum is 1.95, distinct from the core 1.89 support target. This is a dependency declaration, not a verified locked build, native provision, or launch. Build only from a trusted pre-provisioned cache with `PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo build --locked --offline -p matato-testing --features browser`.

On Linux, set `MATATO_BROWSER_DRIVER_DIR` to the absolute path of a trusted Playwright 1.65.1 driver bundle with `node`, `package/cli.js`, and `package/package.json`. Set `MATATO_BROWSER_CHROMIUM` to the absolute path of the compatible Chromium executable (adapter expects version `159.0.8154.6`). No default driver, browser cache, download or install is used at replay. Missing or unsupported provision blocks. Native provision is not verified by this guide.

Use a reviewed static fixture at a numeric loopback origin, such as `http://127.0.0.1:18765`. `localhost` and other hostnames are not supported for browser replay. The `kind: "browser"` manifest (`version: 3` for formerly approved suites, `4` for verified read-only suites) specifies `id`, `origin`, `fixture`, `fixture_check_path`, and ordered `scenarios` (`{id, steps}`). The same-origin fixture path must return status 200 and exactly `{"fixture":"<fixture-id>","state":"empty","synthetic":true}` for the actual initial fixture state before each scenario. This read-only GET is not authentication. The fixture owner must reset the app state or discard it; closing a browser context does not clean application data.

In approved V3, each step has `id`, `action`, and optional `timeout_ms` (1–300000, default 5000). Use `navigate` and `assert_url` with `path`; `click` and `assert_visible` with `selector`; `fill` with `selector` and `value`; `assert_text` with `selector` and exact `text`. Selectors use `{test_id}` or `{role, name}` and require one match. The adapter disables JavaScript, service workers and downloads; it limits requests to same-origin main-frame traffic, with bounded GET and form POST, and blocks redirects and popups. It uses a disposable context and keeps Chromium sandbox and TLS checks enabled. It is not a general browser for script-driven sites. Screenshots are bounded and can be omitted when the page is unreviewed or capture is unavailable.
