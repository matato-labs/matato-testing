---
name: matato-testing
description: Draft a MatatoTesting suite as JSON or replay a saved suite on explicit request.
disable-model-invocation: true
---

# MatatoTesting

## Plan

1. Confirm the current checkout's Git root and explicit target. Ask for missing inputs and read the relevant app code. Do not contact or change the target.
2. Cover the main success path. Then add focused edge cases based on the app’s rules and likely bugs. Consider boundary values, invalid input, rejected actions, and duplicate requests when they matter. Give each case its own scenario ID and initial state. Check the visible result and relevant state changes, including what must stay unchanged after a rejection. Skip cases already covered and explain important gaps.
3. For HTTP or WebSocket, write one [`suite.json`](../../docs/http-suites.md) under `.matato-testing/suites/<suite-id>/`. Use a new ID for a new suite. Describe what each scenario proves and why each step exists. For other suite types, report that new suite authoring is not available in this workflow. Do not write test code or change interfaces to work around a missing capability.
4. Give the user `matato-testing describe <id>` to review the suite and the command to run it. Stop. Report any blocker. Do not run or verify the suite during planning.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector"` from the current checkout's Git root with any [required binding](../../docs/cli.md#execute). Use a trusted suite. Do not replan, edit, or retry.
2. Report the verdict and the `latest.json` path if the CLI saved the current result. Do not use an older snapshot after a save failure.
