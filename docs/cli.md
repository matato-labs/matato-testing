# Build and use the standalone CLI

Use Linux, Git, and an existing Rust toolchain (core support target: 1.89 or newer). Build from the MatatoTesting Git root. The locked dependencies must already be in your trusted Cargo cache.

```sh
cargo build --locked --offline -p matato-testing
```

Use `target/debug/matato-testing` or put its directory on `PATH`. The only public operations are `plan` and `execute`. Legacy V1 command and V2 HTTP **file formats** still replay. The old `run`, `validate`, and `publish-baseline` commands are not aliases. Preflight is part of `execute`. Neither operation uses or replaces historical `latest.json` or baseline files.

```text
matato-testing plan [--root <git-root>] <request...>
matato-testing plan [--root <git-root>] --draft-stdin
matato-testing plan [--root <git-root>] --review <draft-id>
matato-testing execute <id|'*'> [--root <git-root>] [--profile <id>] [--url <base-url>] [--fixture <id>]
```

`--root` defaults to the current directory only. It must be the consuming Git worktree root and have a commit. Ignore `.matato-testing/drafts/` and `.matato-testing/results/` in that repository.

## Draft and review

Load this repository as a [local Pi package](https://pi.dev/docs/latest/packages) to discover both the skill and short command. In a Pi environment you control, use `pi -e /absolute/path/to/matato-testing` for one session, or configure that directory under `packages` for persistent discovery. Review and trust the package before loading it. The standalone `matato-testing` binary must be on `PATH` for replay.

In interactive Pi or RPC, use `/matato-testing plan I want to test the order workflow`. The extension forwards `plan` to `/skill:matato-testing`; it does not stage, approve, or run a suite itself. In print mode run the standalone CLI or invoke the skill directly. Pi drafts only. It sends the bundle to `plan --draft-stdin`, reports the pending draft ID, and gives the human a `plan --review <draft-id>` command. The human runs review in their own foreground Linux terminal. Do not run it from Pi or pipe approval into it. Chat confirmation, a ticket or a prior review does not count.

CLI-only `plan <request...>` takes a trusted local adapter via `MATATO_PLANNER` (absolute executable path). It joins the request arguments with spaces. The Linux adapter starts at the consuming root with a cleared environment, takes `{"version":1,"request":"…"}` on stdin, and emits the draft JSON on stdout. The CLI does not look for credentials or default planners. A usable adapter stages the draft, then the CLI offers review if it has a foreground controlling terminal. This is not an execution path.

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
      "content": "{\"version\":3,\"id\":\"health-check\",\"kind\":\"http\",\"recipe\":{\"version\":2,\"id\":\"health-check\",\"scenarios\":[{\"id\":\"health.ok\",\"steps\":[{\"id\":\"health\",\"method\":\"GET\",\"path\":\"/health\",\"status\":200}]}]}}"
    }
  },
  "references": []
}
```

Use a positive `revision` and a plan that states the exact target, fixture, initial state, inputs, steps, assertions, side effects, cleanup, and exclusions. `files` maps suite-relative paths to objects with exact string `content` and optional `executable` (default `false`). `references` is an optional list of normalized root-relative paths to existing harness files outside the new suite. List extra executable inputs the harness depends on. Do not include secrets or `approval.json`. The CLI collects the format's required inputs too, including the command profile and declared command entry points. Command binding is `{"kind":"command","profile":"managed"}`; browser binding is `{"kind":"browser","url":"http://127.0.0.1:18765","fixture":"shop"}`. New command and HTTP manifests use `version: 3`, `id`, `kind`, and a matching inner `recipe` object (V1 or V2). Browser uses a V3 browser manifest directly.

`--draft-stdin` only stages privately under `.matato-testing/drafts/<draft-id>/`. It never saves a runnable suite. Review displays the exact plan, binding, covered files, revision, and digest. To accept, type the displayed revision and digest in the controlling terminal after display. The CLI checks the covered material again, writes `approval.json` with version 1, and saves the new suite without overwriting an existing one. A binding or content change requires new review. Plan exit `0` means saved; `2` means pending, declined, or planner unavailable; `3` means invocation or planning error. Nothing runs after staging or approval. Request execution separately.

## Execute

Use an exact saved suite or scenario ID. IDs are lower-case ASCII letters and digits separated by `.`, `-`, or `_`. A suite ID wins over a scenario ID. Without a matching suite, the scenario ID must be unique across recognized suites; only that scenario and its setup and cleanup run. Unknown or ambiguous IDs return `3`.

| Suite | Required explicit options |
| --- | --- |
| [Command](v1-contract.md) | `--profile <id>` from `project.json` |
| [HTTP](http-suites.md) | `--url <base-url>` including any base path |
| Browser | `--url <origin>` (no path beyond `/`) and `--fixture <id>` |

Approved suites require the exact saved binding (using URL normalization). Single selections reject unused options. In Pi use `/matato-testing execute <suite-or-scenario-id>` or `/matato-testing execute *` with the same binding options as the CLI. The extension passes literal arguments directly to the CLI without calling a model. Wrap a whole value with spaces in single or double quotes, for example `/matato-testing execute order_execution --root "/path with spaces" --profile disposable`. There is no shell expansion, escape processing, or concatenation of quoted and unquoted text. To pass an argument containing both quote types, use the standalone CLI. Pass `*` as one argument; quote it in a shell:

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

Use a reviewed static fixture at a numeric loopback origin, such as `http://127.0.0.1:18765`. `localhost` and other hostnames are not supported for browser replay. The `version: 3`, `kind: "browser"` manifest specifies `id`, `origin`, `fixture`, `fixture_check_path`, and ordered `scenarios` (`{id, steps}`). The same-origin fixture path must return status 200 and exactly `{"fixture":"<fixture-id>","state":"empty","synthetic":true}` for the actual initial fixture state before each scenario. This read-only GET is not authentication. The fixture owner must reset the app state or discard it; closing a browser context does not clean application data.

Each step has `id`, `action`, and optional `timeout_ms` (1–300000, default 5000). Use `navigate` and `assert_url` with `path`; `click` and `assert_visible` with `selector`; `fill` with `selector` and `value`; `assert_text` with `selector` and exact `text`. Selectors use `{test_id}` or `{role, name}` and require one match. The adapter disables JavaScript, service workers and downloads; it limits requests to same-origin main-frame traffic, with bounded GET and form POST, and blocks redirects and popups. It uses a disposable context and keeps Chromium sandbox and TLS checks enabled. It is not a general browser for script-driven sites. Screenshots are bounded and can be omitted when the page is unreviewed or capture is unavailable.
