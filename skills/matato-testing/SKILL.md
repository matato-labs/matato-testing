---
name: matato-testing
description: Draft a MatatoTesting suite as JSON or replay a saved suite on explicit request.
disable-model-invocation: true
---

# MatatoTesting

## Plan

1. Confirm the project directory and explicit target. Git and commits are not required. Ask for missing inputs and read the relevant app code. Do not contact or change the target.
2. Cover the main success path. Then add focused edge cases based on the app’s rules and likely bugs. Consider boundary values, invalid input, rejected actions, and duplicate requests when they matter. Give each case its own scenario ID and initial state. Check the visible result and relevant state changes, including what must stay unchanged after a rejection. Skip cases already covered and explain important gaps.
3. For HTTP or WebSocket, write one [`suite.json`](../../docs/http-suites.md) per scenario under `.matato-testing/scenarios/<scenario-id>/`. Use the same ID for the directory, suite, and single scenario. Describe what the scenario proves and why each step exists. Define the expected HTTP status and check the response body where it matters. Use `expect_body` with typed placeholders for dynamic values such as timestamps. Use `repeat` with an explicit count and mode when the request calls for repeated HTTP calls.
4. For browser suites, follow [Browser testing](#browser-testing).
5. Give the user `matato-testing describe <id>` to review the suite and the command to run it. Report blockers. Do not run or verify the suite during planning.

### Browser testing

1. **Try the flow before saving it, when authorized.** Planning stays offline. Ask the user to authorize a separate Playwright CLI walkthrough on a confirmed disposable instance and agree on which data it may change. Do not infer authorization from a URL or a plan request. If no walkthrough is authorized, use selectors confirmed from source or supplied by the user, and mark the draft as unverified in a browser.
2. **Walk through the UI.** In a fresh Playwright CLI session, use `goto` to navigate and `snapshot` to find controls. Try actions such as `fill`, `click`, and `select` with synthetic data. Check the visible result and relevant state after each action. Confirm that controls are actionable, not just present in the DOM. For example, an empty list can be loaded but not visible, and a radio input can be hidden behind its visible label. Remove only the test data you created, or discard the disposable instance, even if a step fails. Report any remaining changes.
3. **Translate the working flow.** Save a declarative [`interactive_browser` suite](../../docs/interactive-browser.md) at `.matato-testing/suites/<suite-id>/suite.json`. Set `origin` to the exact user-provided origin. If the user requests a managed fixture, use its operator-provided `fixture` ID instead, follow its scope, and do not create or edit its policy. Use exact accessible roles and names or test IDs, synthetic values, and one action per step. Wait for a meaningful completion state before asserting absence or changing contexts. Use `fresh_context` to check server persistence when browser state could hide a regression. Explain writes and cleanup. Do not save raw CLI commands, temporary snapshot references, or test code. If a working interaction cannot be expressed in the suite schema, report the gap instead of changing the app or weakening the check.
4. **Hand off replay separately.** A Playwright walkthrough does not verify MatatoTesting replay. The runner restricts browser traffic, including upstream WebSockets. Give `matato-testing execute <id>` for an existing instance or add `--fixture <fixture-id>` for a managed fixture. Refer to the documented browser provision. Replay from clean state only on explicit request. Unattended runs use the saved suite without an agent or a Playwright CLI walkthrough.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector"` from the project directory containing `.matato-testing/` with any [required binding](../../docs/cli.md#execute). Git and commits are not required. Use the literal selector `'*'` for wildcard replay. It excludes interactive browser suites. Select an interactive suite or scenario by ID and run it sequentially. Use `--suite-mode parallel` only when requested and the other suites can run independently. Use trusted suites. Do not replan, edit, or retry.
2. Report the verdict and the `latest.json` path if the CLI saved the current result. Do not use an older snapshot after a save failure.
