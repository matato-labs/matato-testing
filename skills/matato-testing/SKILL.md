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

1. **Get authorization for a walkthrough.** Planning stays offline. Ask the user to authorize a separate Playwright CLI walkthrough on a confirmed disposable instance. Agree on allowed origins, data changes, and cleanup. Do not infer authorization from a URL or a plan request. Before opening the browser, confirm that the walkthrough environment blocks traffic outside the allowed origins, including redirects and requests the app starts. If authorization or network isolation is missing, skip step 2. Use selectors confirmed from source or supplied by the user, and mark the draft as unverified in a browser.
2. **Walk through the UI only within the authorized scope.** Start a fresh Playwright CLI session with `open`. Use `goto` to navigate and `snapshot` to find controls. Try actions such as `fill`, `click`, and `select` with synthetic data. Check the visible result and relevant state after each action. Confirm that controls are actionable, not just present in the DOM. For example, an empty list can be loaded but not visible, and a radio input can be hidden behind its visible label. Follow the agreed cleanup even if a step fails. Remove only test data you created. Discard the instance only if the user authorized that cleanup. Report any remaining changes.
3. **Draft the suite.** Save a declarative [`interactive_browser` suite](../../docs/interactive-browser.md) at `.matato-testing/suites/<suite-id>/suite.json`. Set `origin` to the exact user-provided origin. If the user requests a managed fixture, use its operator-provided `fixture` ID instead, follow its scope, and do not create or edit its policy. Use exact accessible roles and names or test IDs, synthetic values, and one action per step. Assert the visible outcome after each mutation under test. Wait for a meaningful completion state before asserting absence or changing contexts. Use `fresh_context` to check server persistence when browser state could hide a regression. Describe the suite's writes and cleanup. For an existing instance, add UI steps to remove the test data and warn that a failed replay can leave data behind. Do not save raw CLI commands, temporary snapshot references, or test code. If required selectors are unknown or an interaction cannot be expressed in the suite schema, report the gap instead of changing the app or weakening the check.
4. **Hand off replay separately.** A Playwright walkthrough does not verify MatatoTesting replay. The runner restricts browser traffic, including upstream WebSockets. Give `matato-testing execute <id>` for an existing instance or add `--fixture <fixture-id>` for a managed fixture. Refer to the documented browser provision. Replay from clean state only on explicit request. Unattended runs use the saved suite without an agent or a Playwright CLI walkthrough.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector"` from the project directory containing `.matato-testing/` with any [required binding](../../docs/cli.md#execute). Git and commits are not required. Use the literal selector `'*'` for wildcard replay. It excludes interactive browser suites. Select an interactive suite or scenario by ID and run it sequentially. Use `--suite-mode parallel` only when requested and the other suites can run independently. Use trusted suites. Do not replan, edit, or retry.
2. Report the verdict and the `latest.json` path if the CLI saved the current result. Do not use an older snapshot after a save failure.
