# ADR 0002: Playwright Rust browser replay proof of concept

Status: `playwright-rs` selected for the proof of concept. Implementation and release approval are pending.

[ADR 0003](0003-plan-execute-and-evidence.md) governs the next product phase where it supersedes this historical decision.

## Decision and scope

Use the reviewed `playwright-rs` 0.21.1 release for a shared Chromium executor in MatatoTesting. Keep it opt-in so the HTTP-only CLI does not require the Playwright driver or browser. Start with one approved browser scenario against a disposable Matato Pi instance supplied by URL. Do not change the existing HTTP suite. Do not build, start, or stop the app.

The proposed artifact is a single JSON suite with predefined actions and assertions. The agent uses Playwright CLI to explore the real UI and verify durable locators during planning. Temporary snapshot references and screen coordinates must not appear in the saved suite. Ask for human approval of the exact scenario before authoring it. Obtain permission and use a disposable fixture before carrying out actions that change app state during planning.

## Entry points

```mermaid
flowchart LR
    A[Agent explores with Playwright CLI] --> B[Human reviews exact plan]
    B --> C[Agent saves approved JSON suite]
    D[User runs CLI with suite ID and URL] --> E[Load and validate suite]
    C --> E
```

Keep the `validate` and `run` commands with `--url`. `validate` checks the whole selected suite without launching a browser or contacting the app. `run` selects the executor explicitly from the saved format. Existing HTTP suites and V1 command suites retain their behavior.

## Execution

```mermaid
flowchart LR
    A[Validated browser scenario] --> B[Fresh Chromium context]
    B --> C[Run fixed actions and assertions]
    C --> D[Close context and browser]
```

Start with navigation, click, fill, and visibility or URL assertions. Use role and name, label, or test ID locators. Add operations only if the approved pilot needs them. Do not accept JavaScript evaluation, shell commands, arbitrary launch options, or file operations in the suite. Use local driver stdio; do not expose a browser-control listener. Use bounded timeouts, no automatic retries, and an explicit fixture and cleanup policy. Browser-context cleanup does not remove app data.

## Outputs and proof

```mermaid
flowchart LR
    A[Executor verdict and cleanup] --> B[Existing CLI report writer]
    B --> C[Terminal summary and latest.json]
```

Use the existing `pass`, `fail`, and `blocked` results. An assertion mismatch fails; missing browser or fixture prerequisites and cleanup errors block. Report the failing step and preserve earlier assertion diagnostics if cleanup also fails. The pilot should show a passing replay and an assertion failure without an agent, screenshots, or per-suite scripts. Check that neither outcome stops the target app.

## Likely file changes

```text
crates/matato-testing/
├── Cargo.toml                  MODIFIED: optional Playwright dependency
├── src/main.rs                 MODIFIED: route browser suites to the executor
├── src/contract/browser.rs     ADDED: typed steps and preflight checks
├── src/browser_replay.rs       ADDED: shared executor and browser cleanup
└── tests/                      MODIFIED: CLI replay coverage
skills/matato-testing/SKILL.md   MODIFIED: browser planning and authoring
```

## Limits

This choice is for a proof of concept, not production approval. Use a disposable test app with no real credentials or user browser profile. Provision Chromium and the Playwright driver before running the CLI. Browser support adds a packaged Node-based driver and browser dependencies even though suites contain no Node code. Keep the existing HTTP-only build independent of those downloads. The security review identified driver and browser integrity, sandboxing, and egress as release concerns. The POC does not establish production isolation or security guarantees.
