---
name: matato-testing
description: Plan real application scenarios for human approval, save approved HTTP scenarios as one JSON suite, or replay a saved MatatoTesting suite by ID.
disable-model-invocation: true
---

# MatatoTesting

Use Pi for planning and authoring only. The standalone CLI replays checked-in suites without Pi or an LLM. Use the [HTTP suite format](../../docs/http-suites.md) for URL-based tests and the [V1 contract](../../docs/v1-contract.md) for command-based suites. See the [CLI guide](../../docs/cli.md) for offline builds.

## Replay a saved suite

Select the explicit consuming Git root and suite ID. For a version 2 HTTP suite, ask for the running test instance's URL, including its port if needed. Run `matato-testing run <root> <suite-id> --url <url>`. Do not start, build, or stop the app. For a version 1 suite, run `matato-testing run <root> <suite-id> <profile-id>` with the requested configured profile. Ask for missing inputs; do not infer a target. Do not replan, regenerate tests, or invoke Pi in replay. Use only trusted suites and disposable targets.

## Propose a plan and stop for approval

Read the affected application code, runtime profiles, fixture setup, and existing business coverage before choosing scenarios. Test a distinct outcome at a public interface, not a private function. If the user specifies an interface, use it. Otherwise prefer HTTP when it can verify the intended outcome. Use a browser only for behavior that requires a browser. Do not duplicate a scenario across interfaces unless the user asks. For the HTTP pilot, read `../../examples/pilot/src/{http,runtime,scenario}.rs` and the plans and manifests in `../../examples/pilot/.matato-testing/suites/`. The engineering pilot checks accepted checkout and payment decline, not repeat approval on the same cart. Its results are not evidence of human approval.

Propose a stable suite ID and scenario IDs. For each scenario state the interface, required target and initial state, inputs, steps, expected responses and relevant stored state, side effects, and cleanup. Name important excluded branches and explain why they are out of scope or already covered. Each scenario must start independently. Reuse a real fixture or set up state through supported app interfaces; if neither can provide it, report `blocked` and identify what is missing. Do not substitute a fake success.

Ask a human to approve that exact plan revision and stop before writing any runnable suite. Do not infer approval from a ticket, request to implement, coordinator handoff, prior run, or approval of another plan. Keep the approval source and message reference and the exact approved plan revision and IDs. If there is no approval, or the plan changes, return the exact pending plan and wait for explicit approval.

## Save and run the approved suite

For HTTP scenarios that fit the built-in format, save only `.matato-testing/suites/<suite-id>/suite.json` with `version: 2`. Keep the exact approved plan, revision, and message reference in `approval`; do not copy private message content. Put fixture checks in read-only preconditions and cleanup only the resource created by the scenario. Do not generate wrappers, browser files, or a project runtime profile. Validate with `matato-testing validate <root> <suite-id> --url <url>` before replay.

For command-based scenarios, save `plan.md` and `suite.json` under the suite directory and keep the executable recipe in Git. Record the exact approved plan, revision, and message reference in the plan. Use the app's language and existing helpers; do not add a Rust wrapper just to emit the V1 result. Use the existing runtime profile and follow the V1 result and exit-code contract. Validate with `matato-testing validate <root> <suite-id> <profile-id>`.

Keep an ID for the same outcome; never repurpose it. Verify the outcome and state through the approved interface. Report missing prerequisites, transport errors, or cleanup errors as `blocked`, and preserve earlier assertion diagnostics. Do not retry, auto-heal, or change the approved assertions.

Replay and report the first outcome. Give the command, suite ID, URL or profile, tested revision, verdict, exit code, and relevant scenario details. Exit `3` is a CLI error; do not report an old `latest.json` as a fresh result. Keep reports out of Git. Do not publish a baseline as part of replay.

For the reviewed pilot, retain the checked-in approval, plan, manifest, and recipe linkage. Replay that saved suite by ID in an environment without Pi and report the evidence separately from engineering coverage. Without human approval, do not create the reviewed pilot or claim this acceptance check has passed.
