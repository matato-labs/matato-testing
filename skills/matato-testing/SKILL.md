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
4. For an existing browser instance, save its exact user-provided origin in a [`interactive_browser` suite](../../docs/interactive-browser.md#use-an-existing-instance) under `.matato-testing/suites/<suite-id>/suite.json`. Explain which actions change data and what cleanup the suite declares. Do not contact the instance during planning. For a managed fixture explicitly requested by the user, set `fixture` to the operator-provided fixture ID instead of setting `origin`, and follow the operator-provided scope. Do not create or edit the operator policy. Use exact accessible roles and names or test IDs confirmed from source or supplied by the user. Use synthetic values and one action per step. Wait for a visible result after a mutation. Use `fresh_context` before the persistence check when client state could hide a regression. If a target, selector, or fixture requirement is unknown, report the gap. Do not write test code or change interfaces to work around missing capability.
5. Give the user `matato-testing describe <id>` to review the suite and the command to run it. For an existing instance, give `matato-testing execute <id>` with no binding options. For a managed fixture, include `--fixture <fixture-id>`. Refer to the documented browser provision if needed. Stop. Report any blocker. Do not run or verify the suite during planning.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector"` from the project directory containing `.matato-testing/` with any [required binding](../../docs/cli.md#execute). Git and commits are not required. Use the literal selector `'*'` for wildcard replay. It excludes interactive browser suites. Select an interactive suite or scenario by ID and run it sequentially. Use `--suite-mode parallel` only when requested and the other suites can run independently. Use trusted suites. Do not replan, edit, or retry.
2. Report the verdict and the `latest.json` path if the CLI saved the current result. Do not use an older snapshot after a save failure.
