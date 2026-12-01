# Verified command suites

The Pi skill does not generate command recipes. Run only trusted repo code on a disposable target; the CLI does not sandbox it.

```text
matato-testing execute <id> --root <git-root> --profile <id>
```

## Files

| Path under `.matato-testing/` | Contract |
| --- | --- |
| `project.json` | V1 `{version, profiles}`. Select a profile explicitly. Each `runtime` has a `kind` and nonblank `target`. |
| `suites/<id>/suite.json` | `{version: 4, id, kind: "command", recipe}`. Set `recipe` to `{version: 1, id, scenarios}`. Both IDs match the directory. Each scenario has `id` and `replay`. |
| `suites/<id>/plan.md` | One top-level `## Scenario: <id>` heading per manifest scenario. Markdown order does not set replay order. In the draft, its text must match the bundle's `plan`. |
| `suites/<id>/verification.json` | The CLI writes this receipt after verification passes. It is required for replay. |

Files are UTF-8. IDs match `[a-z0-9]+([._-][a-z0-9]+)*`. Verification requires an [operator-pinned managed fixture](cli.md#command-policy-existing-pinned-managed-fixture), not new test code.

## Run order

1. Preflight the files and selected profile. The managed profile has `start`, `readiness`, and `stop`. These commands exit `0` on success.
2. After readiness, run the selected scenarios in manifest order. Each recipe owns its setup, assertions, and cleanup. Do not rely on state from another scenario.
3. Attempt managed `stop` once if the CLI attempted `start`, even after failure. Stop only resources the run owns. Read the [fresh report](cli.md#reports).

A command is `{program, args, cwd, timeout_ms}`. Use normalized paths under the Git root, an executable `program`, literal arguments, and a timeout of 1–300000 ms. Use `cwd: "."` for the root. The CLI launches without a shell, PATH lookup, or stdin. It sets `MATATO_TARGET` and `MATATO_RUN_ID`. The CLI clears the inherited environment before setting those variables. Do not detach untracked children.

## Recipe result

Write exactly one V1 JSON result to stdout (at most 65536 bytes). Put diagnostics on stderr. Do not emit secrets.

```json
{"version":1,"scenario_id":"order.payment-declined","status":"fail","failing_step":"verify-rejection","expected":"declined","actual":"confirmed"}
```

Match the scenario ID and exit code: `pass` = 0, `fail` = 1, `blocked` = 2. Optional strings: `detail`, `failing_step`, `expected`, and `actual`. A blocked result requires a nonblank `detail`. Invalid output, excess stdout, timeout, signal, or spawn failure blocks the run.
