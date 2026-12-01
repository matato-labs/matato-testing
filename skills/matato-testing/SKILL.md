---
name: matato-testing
description: Draft a MatatoTesting suite as JSON or replay a saved suite on explicit request.
disable-model-invocation: true
---

# MatatoTesting

## Plan

1. Confirm the current checkout's Git root and explicit target. Ask for missing inputs and read the relevant app code. Do not contact or change the target.
2. Cover the main success path. Then add focused edge cases based on the app’s rules and likely bugs. Consider boundary values, invalid input, rejected actions, and duplicate requests when they matter. Give each case its own scenario ID and initial state. Check the visible result and relevant state changes, including what must stay unchanged after a rejection. Skip cases already covered and explain important gaps.
3. For HTTP or WebSocket, stage one [suite manifest](../../docs/http-suites.md) at `.matato-testing/results/candidates/<suite-id>.json`. Make sure results are Git-ignored. Use a new ID for a new suite or the same ID for an explicit replan. Do not edit the saved suite or its baseline. Describe what each scenario proves and why each step exists. For other suite types, report that this workflow cannot author them. Do not write test code or change interfaces to work around a missing capability.
4. Show the exact candidate (path and SHA-256), target(s), checks, side effects, and cleanup. Stop and ask the user to approve that exact plan and target for one full replay. Approval of an earlier candidate or target does not apply.
5. After explicit approval, run `matato-testing execute <suite-id> --approve-baseline <sha256>` once. Do not override the target, edit the candidate, or retry. Report the result and status path. On a full pass with successful required cleanup, point out `suite.json` and `baseline.json` to commit together. On failure or block, report the issue and leave the saved suite and baseline unchanged.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector"` from the current checkout's Git root with any [required binding](../../docs/cli.md#execute). Use a trusted suite. Do not replan, edit, or retry.
2. Report the verdict, any open regressions, and the current status path if the CLI saved it.
