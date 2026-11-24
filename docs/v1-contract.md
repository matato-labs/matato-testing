# MatatoTesting V1 command recipe contract

[ADR 0003](adrs/0003-plan-execute-and-evidence.md) defines the current CLI. `execute` replays trusted recipes without Pi or an LLM. Each scenario tests application behavior through supported interfaces and owns its setup, assertions and cleanup. Do not rely on another scenario or a previous run. Markdown is for review, not execution.

```text
saved suite + plan.md + explicitly selected project profile
                         |
            execute: preflight and approval check
                         |
               prepare -> replay -> finish
                         |
                   fresh report.md
```

## CLI and files

```text
matato-testing execute <suite-or-scenario-id> --root <git-root> --profile <id>
```

`--root` defaults to the current directory, which must be the consuming Git worktree root with a commit. Always select a profile explicitly. Old `validate`, `run`, and `publish-baseline` commands are not aliases. Historical reports and baselines are not used or replaced. See the [CLI guide](cli.md#execute) for wildcard replay and outcomes.

All input files are UTF-8. The project object, command recipe object and scenario result have integer `version: 1`. IDs match `[a-z0-9]+([._-][a-z0-9]+)*`. Suite IDs are unique by directory, profile IDs by project and scenario IDs by suite. Keep an ID for the same outcome; do not reuse it for a different outcome.

- `.matato-testing/project.json`: `{version, profiles}`. `profiles` is an array of `{id, runtime}`; the CLI must select one. `runtime` is tagged by `kind`. `managed` requires `target`, `start`, `readiness`, `stop`. `external` requires `target`, `readiness` and forbids `start`/`stop`. `target` is a nonblank, NUL-free string whose meaning belongs to the recipes; the CLI does not infer or contact a target.
- `.matato-testing/suites/<suite-id>/suite.json`: the V1 recipe object is `{version, id, scenarios}`. `id` must match the directory. `scenarios` is a nonempty ordered array of `{id, replay}`. An existing top-level V1 manifest still replays without a sidecar, but if a sidecar exists it must validate. Formerly approved `version: 3` command suites still replay. Their envelope has a matching `id`, `kind: "command"`, and `recipe`. Their mandatory `approval.json` binds the exact profile and covered files, including `project.json` and declared executable inputs. New V4 command suites wrap this same recipe but require [a pinned operator-managed fixture](cli.md#command-policy-existing-pinned-managed-fixture) and a verification receipt. Both staged and saved V4 execution clear the child environment before setting the two runner variables.
- `.matato-testing/suites/<suite-id>/plan.md`: one top-level CommonMark heading of the exact form `## Scenario: <id>` at the start of a line for each scenario. Include the initial state, inputs, interface, steps, expected outcome and side effects below it. The loader compares the set of these headings with the suite IDs and rejects duplicates, missing IDs and extra IDs. Prose order is not execution order. Mentions in prose, fenced code, quoted headings and nested headings do not count. For a new command draft, this file's exact bytes must match the bundle's `plan` string.
- `.matato-testing/suites/<suite-id>/tests/`: conventional location for app-native recipes; commands may also reference checked-in files elsewhere under the repo root.

A command is `{program, args, cwd, timeout_ms}`. Example:

```json
{"program":".matato-testing/suites/order-flow/tests/replay.sh","args":["order.placed"],"cwd":".","timeout_ms":15000}
```

`program` and `cwd` are normalized paths relative to `root` (not to each other). Use `/` separators, no empty, `.` or `..` component, no backslash, colon or NUL. `cwd` may be `.` for the root. `program` must exist as a regular file with an execute bit on Unix; `cwd` must exist as a directory. Preflight canonicalizes them and the input files and rejects paths that resolve outside the canonical root. Preflight validates the selected suite, its plan, and project profiles before any recipe or lifecycle command starts. Scenario selection can inspect other suite manifests to match an ID; it does not run those suites. `args` is a required array of literal NUL-free strings, possibly empty. `timeout_ms` is an integer from 1 to 300000 inclusive, per command.

Launch the resolved file directly, with the specified args and cwd, no shell interpolation, PATH lookup for `program`, stdin, or command-string splitting. A checked-in executable wrapper can choose its interpreter or call the app's toolchain. Legacy V1 and formerly approved V3 child processes inherit the caller's environment. The CLI sets `MATATO_TARGET` to the selected target and `MATATO_RUN_ID` to an opaque token unique to the run. Suites are **trusted repo code**. These path and timeout checks are not a sandbox, credential filter, or protection against concurrent filesystem mutation. Review recipes and use a disposable test target. Recipes own any network access, state they create and app-side effects.

## Lifecycle and result protocol

Use one explicit runtime profile for the run. Managed `start` makes resources for this run available and returns; `readiness` performs any bounded retries within its one invocation. Zero means success for lifecycle commands; nonzero, spawn failure or timeout means blocked. Ignore lifecycle stdout. Always attempt managed `stop` once if start was attempted, even if start partly failed, readiness failed, or replay failed. `stop` must be safe after partial start and affect only resources for that run token. External profiles only check readiness and never stop the target. Unavailable runtime blocks each unrun scenario with a reason. After successful readiness, run every scenario in suite order, including those after a failure or blocker. No automatic retry. Finish cleanup before finalizing the report.

Bound each child wait and its output collection by `timeout_ms`. Terminate a timed-out command and reap its supervised processes; recipes must not detach untracked children. Resources intentionally launched by managed `start` must be tracked by the profile and removed by `stop`. Reserve scenario stdout for exactly one UTF-8 JSON result (surrounding whitespace is allowed, max 65536 bytes including whitespace); put diagnostic logs on stderr. Example:

```json
{"version":1,"scenario_id":"order.payment-declined","status":"fail","failing_step":"verify-rejection","expected":"declined","actual":"confirmed"}
```

| Status | Recipe exit | Meaning |
| --- | --- | --- |
| `pass` | 0 | The approved behavior was observed, including an expected business rejection when applicable. |
| `fail` | 1 | An assertion about app behavior did not hold. |
| `blocked` | 2 | No assertion verdict was possible (for example, a prerequisite or fixture was unavailable). |

`detail`, `failing_step`, `expected`, and `actual` are optional strings (missing or `null` means absent). `blocked` requires a nonblank `detail`. The JSON must match the selected scenario ID and exit code. Missing or invalid output, mismatched verdict, excess stdout, signal, timeout or spawn failure produces a runner-generated blocked result with a reason, never a pass or failed assertion. Do not include secrets in output.

### Evidence

The CLI reports process observations and verified envelope outcomes, not the internals of the recipe. It omits or summarizes raw arguments, stdout, stderr, and unknown assertion values. Read the fresh local Markdown report under `.matato-testing/results/runs/<run-id>/report.md`. A cleanup error blocks the run without erasing earlier assertion evidence. See the [CLI guide](cli.md#reports) for exit codes and report handling.
