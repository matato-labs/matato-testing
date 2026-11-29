---
name: matato-testing
description: Draft a MatatoTesting suite as JSON or replay a saved suite on explicit request.
disable-model-invocation: true
---

# MatatoTesting

## Plan

1. Confirm the project Git root and the explicit disposable fixture. Ask for missing inputs and read relevant app code. Do not start, probe, or change the fixture.
2. Draft one V4 `suite.json` for HTTP or read-only browser. Use stable scenario IDs and explicit assertions. Do not write test code, scripts, or fixtures. If the requested interface does not fit, report the blocker and stop.
3. Stage the [draft bundle](../../docs/cli.md#draft-bundle): `matato-testing plan --root "$root" --draft-stdin < "$draft_json"`. Exit `2` with a draft ID means staged.
4. Give the operator the draft ID and the [verify command](../../docs/cli.md#draft-and-verify). Run it only if they explicitly authorize this fixture and exact scope for this request and supply their policy file. Never create or change the policy. Report the verdict and fresh report path. Do not write under `suites/` or replay the suite yourself.

## Execute

1. Only on explicit request, run `matato-testing execute "$selector" --root "$root"` with the [required binding](../../docs/cli.md#execute). Ask for missing inputs. Use a trusted suite and disposable target. Do not replan, edit, or retry.
2. Report the verdict and fresh report path, if the CLI saved a report.
