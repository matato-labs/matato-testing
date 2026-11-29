---
name: matato-testing
description: Draft a MatatoTesting suite as JSON or replay a saved suite on explicit request.
disable-model-invocation: true
---

# MatatoTesting

## Plan

1. Confirm the project Git root and explicit target. Ask for missing inputs and read the relevant app code. Do not contact or change the target.
2. For HTTP or WebSocket, write one [V5 `suite.json`](../../docs/http-suites.md) under `.matato-testing/suites/<suite-id>/`. Use a new ID for a new suite. Describe what each scenario proves and why each step exists. For read-only browser, follow the [V4 draft workflow](../../docs/cli.md#draft-and-verify). Do not write test code or change interfaces to work around a missing capability.
3. Give the user `matato-testing describe <id>` to review the suite and the command to run it. Stop. Report any blocker. Do not run or verify the suite during planning.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector" --root "$root"` with any [required binding](../../docs/cli.md#execute). Use a trusted suite. Do not replan, edit, or retry.
2. Report the verdict and fresh report path, if the CLI saved a report.
