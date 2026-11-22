---
name: matato-testing
description: Plan real application scenarios for human approval, turn approved plans into executable Rust recipes, or replay a saved MatatoTesting suite by ID. Use for repeatable business checks against an explicit test fixture.
---

# MatatoTesting

Use Pi for planning and authoring only. The standalone CLI replays checked-in recipes without Pi or an LLM. Follow the [V1 contract](../../docs/v1-contract.md) for files and results and the [CLI guide](../../docs/cli.md) for offline builds and replay. The integrated CLI implements replay; Wave 0 limitations in the contract describe the earlier preflight-only version.

## Replay a saved suite

If the user asks to run a saved suite, select it by suite ID. Use the explicit consuming Git root and configured profile ID. Ask for a missing selection; do not infer a target. Run `matato-testing run <root> <suite-id> <profile-id>` and report the result. Do not replan, regenerate tests, or invoke Pi in replay. Use only trusted recipes on a disposable test target.

## Propose a plan and stop for approval

Read the affected application code, runtime profiles, fixture setup, and existing business coverage before choosing scenarios. Test a distinct outcome at a public interface, not a private function. If the user specifies an interface, use it. Otherwise choose one interface per scenario; do not duplicate scenarios across HTTP, browser, CLI, or messaging unless the user asks. For the HTTP pilot, read `../../examples/pilot/src/{http,runtime,scenario}.rs` and the plans and manifests in `../../examples/pilot/.matato-testing/suites/`. The engineering pilot checks accepted checkout and payment decline, not repeat approval on the same cart. Its results are not evidence of human approval.

Propose a stable suite ID and scenario IDs. For each scenario state the interface and profile, initial state, inputs, steps, expected responses and relevant stored state, side effects, and cleanup. Name important excluded branches and explain why they are out of scope or already covered. Each scenario must start independently. Reuse a real fixture or set up state through supported app interfaces; if neither can provide it, report `blocked` and identify what is missing. Do not substitute a fake success.

Ask a human to approve that exact plan revision and stop before writing any runnable suite. Do not infer approval from a ticket, request to implement, coordinator handoff, prior run, or approval of another plan. Keep the approval source and message reference and the exact approved plan revision and IDs. If there is no approval, or the plan changes, return the exact pending plan and wait for explicit approval.

## Save and run the approved suite

1. In the consuming repo, save the approved text as `.matato-testing/suites/<suite-id>/plan.md`, with one top-level `## Scenario: <id>` heading per scenario. Record the approval reference and revision with the plan, without copying private message content. Add `suite.json` with the same suite and scenario IDs and a replay command per scenario. Keep these files and the Rust recipe source together in Git; the executable entry point can reuse a checked-in wrapper. Link the command and result to the same scenario ID. Keep an ID for the same outcome and never repurpose it. Use the existing runtime profile and app-native helpers where they fit; do not add a step language or a runtime dependency on this skill.
2. Implement the approved steps and assertions using the real app interface and the configured `MATATO_TARGET`. Use `MATATO_RUN_ID` for run-owned resources where needed. Verify the agreed outcome and state independently of production logic. Attempt cleanup of known owned state even after an assertion fails. Report missing fixtures, transport errors, and cleanup errors as `blocked` with a reason; preserve any earlier assertion mismatch in diagnostics. Do not retry or auto-heal a scenario. Do not relax, skip, or silently change assertions to make a run pass; get approval for a changed plan before changing its assertions.
3. Reserve stdout for one V1 JSON result with `version`, `scenario_id`, and `status`; send logs to stderr. Return exit `0` for `pass`, `1` for `fail`, or `2` for `blocked`. Include a nonblank `detail` for blockers and the failing step, expected, and actual values for assertion failures when available. An expected business rejection passes only when the approved response and state checks hold.
4. Build the Rust recipe offline from trusted cached dependencies and validate with `matato-testing validate <root> <suite-id> <profile-id>`. Invoke `matato-testing run <root> <suite-id> <profile-id>` and report the first outcome, not only a later run. Give the command, suite and profile IDs, tested revision, verdict and exit code, and relevant scenario, step, expected versus actual, blocker, or cleanup details. Exit `3` is a CLI error, not a scenario verdict; do not report an old `latest.json` as a fresh result. Keep run reports out of Git. Do not publish a baseline as part of replay.

For the reviewed pilot, retain the checked-in approval, plan, manifest, and recipe linkage. Replay that saved suite by ID in an environment without Pi and report the evidence separately from engineering coverage. Without human approval, do not create the reviewed pilot or claim this acceptance check has passed.
