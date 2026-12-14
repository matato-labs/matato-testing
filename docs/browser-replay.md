# Test a browser workflow

Use Linux, the default build, `/usr/bin/unshare`, and a worker that permits unprivileged user and network namespaces for interactive replay. Set `MATATO_BROWSER_DRIVER_DIR` to the absolute directory containing `node`, `package/cli.js` and `package/package.json` for Playwright 1.65.1. Set `MATATO_BROWSER_CHROMIUM` to the absolute Chromium 159.0.8154.6 executable path. The CLI installs neither. Check [browser requirements](../skills/matato-testing/references/cli.md#browser-adapter) and the [CI provision](../.github/workflows/ci.yml) for the revision you run.

## Use an existing instance

Save the [bot-settings example](../skills/matato-testing/references/interactive-browser.md#use-an-existing-instance) at `.matato-testing/suites/bot-settings/suite.json`. It requires a disposable app with an `/agents` page and a heading named `Bot settings`. The checkout pilot does not serve this page. Omit `fixture` and supply the app origin at replay:

```sh
matato-testing describe --id bot-settings
matato-testing execute --id bot-settings --origin http://127.0.0.1:18765 --no-screenshots
```

Expect the heading assertion to pass. Use HTTPS for remote apps. The runner does not reset this target. Include UI cleanup for writes and check for leftover data if replay stops early.

Start each scenario with `navigate`. Select a unique test ID or exact role and accessible name. After a write, assert a visible completion state before checking absence. Use `fresh_context` to test persistence without browser storage. Use `reload` to keep that storage. See the [action table](../skills/matato-testing/references/interactive-browser.md#steps-for-both-targets).

Interactive replay does not support cookies, login, redirects, or live upstream WebSockets. Use [direct WebSocket steps](api-scenarios.md) for event tests.

## Use a managed fixture

Save the [CRUD suite](../crates/matato-testing/tests/fixtures/browser/crud.json) as `.matato-testing/suites/widgets/suite.json`. The suite ID is `widgets`. The command below selects its `widget-crud` scenario. The operator supplies a separate [fixture policy](../skills/matato-testing/references/interactive-browser.md#operator-fixture-policy) with trusted lifecycle commands and allowed paths. Set `MATATO_INTERACTIVE_FIXTURE_POLICY` to its absolute path. Match the manifest's `fixture` to the operator's ID.

```sh
matato-testing execute --id widget-crud --fixture widget-fixture --verbose
```

Do not supply an origin. The policy selects the app. Each scenario gets a separate fixture. The app must report empty synthetic state and check `X-Matato-Run-Id` before serving browser requests. Stop after unsafe cleanup. Never bypass an active marker or expand a policy to make a test pass.

A verified read-only `browser` suite is different. It disables JavaScript and requires the saved origin and fixture. See [library verification](../README.md#library-verification).
