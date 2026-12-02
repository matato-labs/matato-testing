---
name: matato-testing
description: Draft a MatatoTesting suite as JSON or replay a saved suite on explicit request.
disable-model-invocation: true
---

# MatatoTesting

## Plan

1. Confirm the project directory and explicit target. Git and commits are not required. Ask for missing inputs and read the relevant app code. Do not contact or change the target.
2. Cover the main success path. Then add focused edge cases based on the app’s rules and likely bugs. Consider boundary values, invalid input, rejected actions, and duplicate requests when they matter. Give each case its own scenario ID and initial state. Check the visible result and relevant state changes, including what must stay unchanged after a rejection. Skip cases already covered and explain important gaps.
3. For HTTP or WebSocket, write one [`suite.json`](../../docs/http-suites.md) per scenario under `.matato-testing/scenarios/<scenario-id>/`. Use the same ID for the directory, suite, and single scenario. Describe what the scenario proves and why each step exists. Define the expected HTTP status and check the response body where it matters. Use `expect_body` with typed placeholders for dynamic values such as timestamps. Use `repeat` with an explicit count and mode when the request calls for repeated HTTP calls. For other suite types, report that new suite authoring is not available in this workflow. Do not write test code or change interfaces to work around a missing capability.
4. Give the user `matato-testing describe <id>` to review the suite and the command to run it. Stop. Report any blocker. Do not run or verify the suite during planning.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector"` from the project directory containing `.matato-testing/` with any [required binding](../../docs/cli.md#execute). Git and commits are not required. Use the literal selector `'*'` for all suites. Use `--suite-mode parallel` only when requested and the suites can run independently. Use trusted suites. Do not replan, edit, or retry.
2. Report the verdict and the `latest.json` path if the CLI saved the current result. Do not use an older snapshot after a save failure.
