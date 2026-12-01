# ADR 0004: Git-tracked suite baselines and local regression status

Status: Accepted

## Decision

Track one active baseline per suite in Git. Keep the latest results and open regressions in one Git-ignored file per worktree: `.matato-testing/results/status.json`. Normal `execute` runs update this file instead of saving per-run Markdown reports. They never create or replace a baseline. Git keeps the previous plans and baselines; the tool keeps no run history.

## Entry points: approve the plan before replay

```mermaid
flowchart TD
    A["1. Agent stages a new or revised suite outside saved-suite discovery"] --> B["2. User reviews and approves the exact plan and target"]
    B --> C["3. Agent runs the approved full suite once"]
    C -->|Full pass and required cleanup succeeds| D["4. Publish the exact suite and its baseline"]
    C -->|Fail, blocked, or incomplete| E["4. Report the candidate result; leave the active suite and baseline unchanged"]
```

Use `execute <suite-id> --approve-baseline <sha256>` for this handoff. The staging path is `.matato-testing/results/candidates/<suite-id>.json`. Normal `execute`, including scenario and wildcard selection, cannot use this mode implicitly. The agent must get approval for the exact candidate and normalized target before invoking it. Bind the run to the reviewed candidate bytes and binding, check them before replay, and reject stale inputs before publication. Run the entire suite, once, without retry. A failed first run does not establish a baseline. A failed replan does not retire the previous plan or baseline.

Start with direct HTTP and WebSocket suites, which the current Pi skill can author. Existing suites still run without a baseline. Do not change the separate Rust policy-gated publication workflow in this change.

## Domain: decide what counts as a regression

```mermaid
flowchart TD
    A["1. Run the saved suite or selected scenario"] --> B{"2. Baseline matches the suite revision and target?"}
    B -->|No| C["3. Record latest result without a regression judgment"]
    B -->|Yes| D{"3. What did the scenario observe?"}
    D -->|Assertion failed| E["4. Open or update the regression"]
    D -->|Pass| F["4. Clear the regression"]
    D -->|Blocked or not run| G["4. Keep any open regression"]
```

A baseline records the suite ID, a digest of the exact approved manifest, the normalized target binding, and the IDs of all passing scenarios. It also records the tested Git commit and whether the worktree was dirty. The commit provides provenance; it is not part of the comparison key. Otherwise a code change could never be compared to the baseline.

Use the effective target after applying a URL override. A missing baseline, changed suite, or different target can still produce pass, fail, or blocked status, but cannot open or clear a regression for the active baseline. Use a binding fingerprint in persisted output rather than storing the raw URL. A blocked or not-run scenario does not prove a regression or recovery. If cleanup leaves the result blocked, preserve the diagnostic without treating it as a conclusive assertion failure. Partial runs update only selected scenarios and do not clear sibling results.

## Outputs: one baseline per suite and one local status file

```mermaid
flowchart TD
    A["1. Collect typed outcomes and safe diagnostics"] --> B["2. Merge only the affected suite or scenario entries"]
    B --> C["3. Replace status.json atomically"]
    C --> D["4. Show verdict, regression flags, and status path in the terminal"]
```

Save `baseline.json` next to `suite.json` for Git to track. On successful replan, publish the reviewed suite and its baseline as a pair for the user to commit together. Validate the digest on read so a partial write or manual edit cannot produce a false comparison. Once the new pair is active, old local regression flags no longer apply to it. Do not create Git commits automatically.

Store the latest result, baseline match, tested commit, and safe failing-step diagnostic for each affected scenario. Keep any open regression separate from the latest result so a blocked run can show both. Keep candidate failures separate from active-suite results. Use the existing redaction rules. Serialize overlapping status updates and use an atomic file replacement so partial runs do not lose unrelated entries. A write failure reports a runner error without hiding the observed verdict. Keep terminal summaries and `--verbose` traces; do not generate a Markdown run directory for normal `execute`. Leave existing reports untouched.

## Implementation map

```text
crates/matato-testing/
  src/cli_args.rs and main.rs         MODIFIED  Parse and route the explicit candidate run
  src/execution.rs                   MODIFIED  Share replay and observation with library verification
  src/execution/current.rs           ADDED     Route CLI outcomes to local status and approved publication
  src/baseline.rs                    ADDED     Load active baselines and publish approved candidates
  src/status.rs                      ADDED     Compare, merge, and persist current results
  src/local_files.rs                 ADDED     Share safe filesystem primitives
  src/report.rs and evidence.rs      MODIFIED  Keep terminal rendering and safe evidence independent of run files
  tests/cli.rs and verification.rs   MODIFIED  Cover regression tracking and replan
skills/matato-testing/SKILL.md        MODIFIED  Request approval and run the exact candidate once
docs/cli.md                          MODIFIED  Document baseline and status behavior
```

Test that an unbaselined failure does not flag a regression; a comparable failure after baseline creation does; a subsequent blocked run leaves it open; and a comparable pass clears it. Also test that a partial run preserves siblings, a different target cannot clear a regression, and a failed replan leaves the original plan and baseline active. A successful replan replaces the baseline, and its old flags no longer apply.
