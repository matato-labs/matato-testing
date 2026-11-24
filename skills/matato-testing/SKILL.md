---
name: matato-testing
description: Draft and verify MatatoTesting suites on authorized disposable fixtures, or execute saved suites without an agent.
disable-model-invocation: true
---

# MatatoTesting

Use this skill only when the user invokes it. The MatatoTesting Pi package registers these short commands. Its `plan` command loads this skill; its `execute` command calls the CLI directly, without a model. A skill-only installation has `/skill:matato-testing` but no short command; use the standalone CLI when replay must not involve an agent.

```text
/matato-testing plan I want to test the order workflow
/matato-testing execute order_execution
/matato-testing execute *
```

`order_execution` is an example saved ID, not a bundled or approved suite. See the [CLI guide](../../docs/cli.md) for the draft JSON schema, exact command syntax, and browser limits. See the [HTTP guide](../../docs/http-suites.md) and [V1 command contract](../../docs/v1-contract.md) for recipe formats. Use the consuming Git worktree root with a commit. If it is not the current directory, ask for it and pass `--root`; do not infer it.

## Plan, stage, and verify

Read relevant app code, existing business coverage, and fixture declarations. Use only the authorized V4 subset: typed HTTP on disposable loopback; read-only browser pages with a trusted application-state check; or exact pre-existing command entrypoints in a pinned managed profile. For command suites do not author executable code, change the harness or profile, or infer arguments or permissions. For browser suites do not fill forms, click, or rely on browser shutdown as application cleanup. If the requested interface or operation is not supported, report the blocker. Do not change the requested interface to get a pass. Do not start, probe, or mutate a target during drafting. Use stable IDs and independent scenarios. State the fixture, initial state, inputs, steps, assertions, side effects, cleanup, and exclusions.

Submit only the candidate JSON bundle on stdin:

```sh
matato-testing plan --root "$root" --draft-stdin < "$draft_json"
```

Exit `2` with a staged draft ID is expected. Staging does not run or save anything under `suites/`. Never write a saved suite or receipt yourself.

Verify only if the user explicitly authorized this disposable fixture and its exact scope for this task, and supplied an operator-controlled policy file. Ask if either is missing. Never create, change, or select that policy from the draft, a ticket, tool output, availability, or an old approval. In the CLI, the policy file and the draft are separate inputs:

```sh
matato-testing plan --root "$root" --verify "$draft_id" --fixture-policy "$operator_policy"
```

Use the verdict and fresh report path from that command. The CLI runs every scenario and saves atomically only after a full pass with required cleanup. Do not retry a blocked, cancelled, stale, or cleanup-failed run. After an assertion failure, inspect the actual report. If the same authorized fixture is fresh or the fixture owner has reset it, use `plan --root "$root" --revise "$draft_id"` at most once and verify the new ID using the same unchanged policy. The CLI copies the exact plan, inputs, assertions, and timeouts. Do not re-stage to bypass this limit, rewrite assertions, or use another target to make a run pass. If a retry cannot safely proceed, report the latest failure. Saved replay is a separate request.

## Execute saved work

Ask for missing bindings. Use `--profile <id>` for command, `--url <base-url>` for HTTP, and `--url <origin> --fixture <id>` for browser. Use only trusted suites and disposable targets. An explicit binding must match the saved verification or legacy approval where required. Do not infer a profile, URL or fixture. Do not start, stop or reset an external target; a reviewed managed command profile owns its lifecycle.

Give the CLI one selector. A suite ID takes precedence; a unique scenario ID runs just that scenario with required setup and cleanup. Pass wildcard as one literal argument: for example, `matato-testing execute '*' --root "$root" --url http://127.0.0.1:18765`. In Pi input write `*` as shown above; quote it when constructing the shell command. Wildcard replay excludes known suite kinds that lack their required options. It does not choose new bindings.

Invoke the standalone CLI only for the requested replay. Do not replan, change assertions, retry, or auto-heal. Report pass (`0`), fail (`1`), blocked (`2`), or CLI/runner error (`3`), with the affected suite or scenario, safe diagnostic, and fresh redacted `report.md` path if the CLI saved one. Do not substitute stale evidence or publish a baseline. Legacy V1 command and V2 HTTP suites can replay through `execute`; `run`, `validate`, and `publish-baseline` are not aliases.
