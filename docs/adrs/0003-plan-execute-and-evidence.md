# ADR 0003: Approved planning and agent-free execution

Status: Accepted design for MAT-17. This ADR is the implementation contract, not evidence that the commands, browser support, or pilot are operational.

## Decision and dependencies

Keep ADR 0001's reviewed plans, stable IDs, independent fixtures and owned cleanup. Supersede its publish command and baseline maintenance: do not read, publish, replace, migrate or delete historical baseline artifacts as part of the new product. Keep ADR 0002's native optional Chromium adapter and explicit disposable target. Supersede its public `run`/`validate`, fixed `latest.json`, and no-screenshot POC. Preflight is internal. There are exactly two public operations: `plan` and `execute`. No aliases for `run`, `validate`, or `publish-baseline`. No new DSL, orchestration framework, app lifecycle manager, or parallel execution.

```mermaid
flowchart LR
    CLI[CLI: parse and dispatch] --> P[planning service]
    Pi[Pi: explicit slash invocation] --> P
    Pi --> E[execution service via CLI]
    CLI --> E
    P --> A[planning-agent adapter]
    P --> G[human approval and suite store]
    G --> S[contract: saved formats and loader]
    E --> S
    E --> R[command replay and runtime]
    E --> H[HTTP replay]
    E --> B[optional browser replay]
    E --> W[report and evidence writer]
    R --> V[evidence types and sanitizers]
    H --> V
    B --> V
    W --> V
```

Matato's `src/cli/index.ts`, `src/cli/commands/agent.ts`, `src/agent/index.ts` and `src/storage/agent.ts` separate dispatch, explicit agent construction and persistence. Follow those dependency directions, not Matato's bootstrap, session, or database code. Matis's `matis-rust/src/matis/cli/{commands,mutation_run}.rs` and `services/{factories,repository_workflow}.rs` distinguish command wiring and workflow/service construction. Keep selection and lifecycle in the service here, rather than copying the orchestration in its CLI mutation handler. No adapter calls CLI, planning, or another adapter. Planning and execution do not call each other.

| Existing source | New responsibility |
|---|---|
| `main.rs` | Only parse argv, wire frontends, render service output and assign process exit. Move `run_report` and the orchestration in `execute_suite` to services. |
| `contract/` | Resolve root and saved version, validate IDs and inputs, load typed suite, approval and fixture bindings without side effects. |
| `replay.rs`, `runtime.rs`, `runtime/linux.rs` | Command result and supervision boundary; runtime retains ownership/lease state and cancellation. |
| `http_replay.rs` | Existing HTTP step, assertion, capture and cleanup semantics. No duplicated runner. |
| `report.rs` | Git provenance, terminal formatting and local report persistence. Use `evidence.rs` for shared records, sanitizers and bounded artifact capture. Keep legacy helpers separate if still needed by legacy library code/tests. |
| `baseline.rs` | Legacy only. Outside the plan/execute graph. |

## Planning and approval

```mermaid
flowchart LR
    Request --> Agent[Draft exact revision and candidate files]
    Agent --> Review[Show revision and complete proposed behavior]
    Review -->|human accepts exact revision| Save[Validate and atomically save]
    Review -->|no or changed| Pending[No runnable write]
    Save --> Loader[Later explicit execute reads saved artifact only]
```

`plan [--root <git-root>] <request...>` joins natural-language arguments in order. Pi uses `/matato-testing plan I want to test the order workflow`. `disable-model-invocation: true` stays in the skill. CLI planning uses an explicitly configured local planning adapter; if unavailable, explain the prerequisite, do not discover credentials or fall back to execute. Pi is another frontend to the same draft/approval/save boundary, not a second writer. A planning adapter can draft only. It must not write under `suites/`, issue approvals, or run mutating discovery without separate permission. No automatic first replay.

Internal service shapes below name data and ownership, not new public library APIs or mandatory generic traits. Use concrete modules and existing types. Only the shared evidence seam needs a Rust interface before adapter work.

```text
planning::draft(root, request, planner) -> Result<Draft, PlanError>
planning::save_approved(root, draft, human_approval) -> Result<SavedSuite, PlanError>
execution::execute(request: ExecuteRequest) -> Result<ExecutionSummary, CliError>
contract::discover(root) -> Result<Vec<SuiteId>, CliError>
contract::load(root, suite_id, explicit_bindings) -> Result<ResolvedSuite, Blocker>
adapter::run(typed_suite, resolved_binding, run_id, &mut Evidence) -> SuiteOutcome
```

`Draft` owns an immutable candidate bundle: suite ID, positive revision, exact displayed plan bytes, and exact runnable candidate bytes (including any new recipes). Review states target, fixture requirements, initial state, inputs, steps, assertions, side effects, cleanup, and exclusions. Show existing command recipes and runtime profile references, not just a narrative that could cover different code. Compute a SHA-256 revision digest over the suite ID, revision, plan, and path-sorted candidate files, using length-prefixed fields and root-relative normalized paths. Exclude the approval sidecar itself. Show revision and digest at review. Human approval binds both plus a nonsecret source/message or interactive confirmation reference. The frontend obtains consent directly from the human, outside planner output; a CLI flag/value supplied by the planner is not consent. A noninteractive request without an actual human approval event leaves a pending draft, never a runnable suite. Prior approvals, tickets and a planner's claim of approval do not qualify. A change requires a new review.

Before publishing locally, recheck the exact bytes and referenced existing harness inputs against the approved digest. Validate the candidate and persist the exact plan, revision, digest, covered file list and approval reference in a version-1 `approval.json` sidecar in the suite. Keep all new runnable files within the new suite directory; referenced files outside it must already exist and remain unchanged. Stage privately outside the discovery tree; publish a new suite directory atomically without overwriting an existing suite. No in-place suite revisions in this slice. Do not log private approval content. Execute checks the sidecar when present; a mismatch or unsupported sidecar blocks. Approval is local review provenance, not authentication or protection against a user tampering with a trusted checkout. Legacy compatibility is not a new authoring path.

## Resolution and replay

`execute <id|'*'> [--root <git-root>] [--profile <id>] [--url <base-url>] [--fixture <id>]`. Root defaults only to the current directory and must itself be a Git worktree root with HEAD; do not walk upward or infer an application. Pi forwards `*` as one literal argument (`/matato-testing execute *`); quote it in shell commands: `matato-testing execute '*' --url http://127.0.0.1:18765`. Reject multiple positional selectors, partial globs, and extra arguments. A shell expansion that produces exactly one valid ID is indistinguishable from explicit selection; the shell caller must quote it. IDs allow ASCII lower-case letters and digits separated by `.`, `-`, or `_`; reject path syntax. An exact suite ID wins. Otherwise resolve a unique scenario ID among valid saved suites, or return exit 3 for unknown/ambiguous selection. No fuzzy lookup.

Discover immediate valid-ID, real directories with `suite.json`; ignore other entries, drafts, reports, and symlinks. Snapshot and byte-sort IDs once; execute sequentially in that order. Preserve saved scenario and step order. An exact selected directory with an unsafe/malformed manifest blocks; a discovered malformed or unsupported manifest also gets a blocked row, not a silent skip. For wildcard only, exclude known formats for which no matching binding was supplied, with a readable reason. A known matching format with an unknown profile, mismatched fixture, invalid resolved binding, or unavailable prerequisite blocks. No eligible suites is blocked, not a vacuous pass. On cancellation, stop scheduling work, show remaining selected work as not run, and finish owned cleanup. No retries, healing, assertion edits, agent calls, or publication.

| Saved format | Required explicit binding and compatibility |
|---|---|
| Command `version: 1` | `--profile` selects the existing `project.json` profile, target and commands; `plan.md` and recipe result version 1 stay unchanged. Profiles and trusted recipes own fixture state. No automatic profile choice; command environment is not a sandbox. |
| HTTP `version: 2` | `--url` supplies the absolute base URL, including any base path. Retain existing wire shape and optional inline approval, unauthenticated client, TLS verification, no redirects/proxy, and read-only setup checks plus scenario-local captures. No profile or sidecar is required to replay saved HTTP v2. |
| Browser `version: 3`, `kind: "browser"` | `--url` supplies the exact origin (scheme/host/port, no path beyond `/`); `--fixture` must match the manifest fixture ID, and the origin must equal the manifest's reviewed origin. No fallback to browser cache/profile configuration for target selection. Approval sidecar required. |

Bindings are format-scoped for wildcard; for explicit selection reject unused binding options. Missing inputs block without probing any target. A browser manifest uses ordered scenarios `{id, steps}` and steps `{id, action, timeout_ms?, ...}`: `navigate` with an origin-relative `path`; `fill` with `selector` and `value`; `click` and `assert_visible` with `selector`; `assert_text` with `selector` and exact `text`; `assert_url` with an origin-relative `path`. Selector is `{test_id}` or `{role, name}` with exact name. One match is required; do not choose the first of multiple matches. Fixed typed actions only; no scripts, coordinates, arbitrary launch flags or file access. Apply the 1–300000 ms bound, default 5000. Restrict navigation, redirects, popups and subresources to the exact allowed origin; block unsupported channels rather than widening access. Use a disposable context and fresh synthetic fixture per scenario. Closing the context is not app-data cleanup: the external fixture owner supplies and discards/reset state, or block if isolation cannot be established. Do not start or stop the external target.

## Outcomes, evidence and reliability

`SuiteOutcome` owns ordered `ScenarioResult`s, `Cleanup` and a safe lifecycle diagnostic (reuse the result types, without changing the V1 wire envelope). Execution owns aggregation, elapsed time and Git start/end snapshots. Report pass (0) only when all selected work passes; fail (1) on a valid assertion mismatch; blocked (2) on unavailable fixture/platform, authored precondition failure, bad manifest/envelope, transport/supervision error, cancellation or cleanup failure. Continue to other independent scenarios/suites after fail or blocked unless cancelled. Aggregate blocked over fail over pass; retain the original assertion diagnostic if cleanup blocks. Exit 3 is invocation or runner/report failure (e.g. invalid selector syntax/root, inability to commit the report), not a verdict. Report that error explicitly; never display an old path or discard a known verdict in memory. Plan success means saved; pending/declined/missing planner is 2, invalid invocation or save error is 3.

`ExecuteRequest` owns root, parsed selector and explicit bindings (optional profile, URL and fixture). `RunSummary` owns run ID, requested selector, overall verdict, elapsed time, Git snapshots when available, and ordered suite rows (suite ID, binding label, optional verdict for excluded entries, duration, lifecycle diagnostic, cleanup and scenario results). `ExecutionSummary` returns that summary and the fresh report path. Missing end provenance is a runner error; preserve the observed outcome and attempt to write a report labelled with the error. Use safe labels, not raw input.

Evidence seam (owned records, synchronous, no service callbacks):

```text
Evidence::open(root: &Path, run_id: &str) -> Result<Evidence, ReportError>
Evidence::record(&mut self, step: StepEvidence)
Evidence::screenshot(&mut self, key: &StepKey, sanitized_png: &[u8]) -> Artifact
report::finish(evidence: Evidence, run: &RunSummary) -> Result<PathBuf, ReportError>
```

`StepKey` = suite ID, scenario ID, step ID; `StepEvidence` = key, phase (`setup`, `replay`, `cleanup`), optional elapsed time, status (`pass`, `fail`, `blocked`, `not_run`), safe detail/expected/actual, and typed payload (`HTTP`, `command`, `browser`, or none with reason). `Artifact` is a report-relative link or `Missing(reason)`. Use records in observed execution order; give later skipped manifest steps `not_run` without fake timing or captures. An attempted action may fail before it sends/launches; never present intended I/O as observed. Browser captures after each executed action/assertion, including failure when possible, before context close. Capture only a bounded viewport of explicitly synthetic content; mask sensitive content or omit the screenshot if this cannot be guaranteed. An unattempted screenshot, failed capture, or exhausted budget gets an explicit missing reason. Capture failure is not an assertion failure or a change to a known verdict.

Capture at the existing adapters. HTTP: method and sanitized path (mask dynamic segments by default), allowlisted safe headers, request/response body summaries, observed status and safe expected vs actual. CLI: observed spawn, sanitized argument summaries, stdin mode (`closed` for V1), stdout/stderr summaries, exit code/signal when known, and verified envelope assertions. Do not inherit unsanitized stderr. Never expose Authorization, cookies, tokens, env, full unrestricted args, body or raw result envelopes. Default to omission or structural summaries for unknown values; allow only known-safe synthetic values. Sanitize diagnostics and assertion values too. Record `redacted`, `truncated`, and `unavailable` distinctly; parse/assert from the original bounded adapter data, independently of evidence. For V1 report one observed process step and any recipe-reported failing step as such; do not invent interpreter steps or instrument internals. Preserve the original stdout envelope size and exit agreement.

Write one local UTF-8 `report.md` per invocation with a valid root and selection attempt, including blocked preflight, under `.matato-testing/results/runs/<random-128-bit-hex>/`. Ignore results in Git. Use collision-safe exclusive creation, real contained parents (reject symlinks), a private run directory and files (`0700`/`0600` on Linux), generated numbered attachment names and relative links. No external links, source paths from adapter data, raw HTML or executable evidence. Escape untrusted display text and terminal control characters. Limit display fields to 4 KiB each, screenshots to 2 MiB each, aggregate screenshot bytes to 16 MiB, and total text evidence/report to 1 MiB. When full, stop retaining detail and reserve room for truncation counts, verdict, and first safe error. Bounds never alter the assertions. Use a same-directory temporary file and atomic rename for the final report; link only completed attachments. No crash/power-loss durability claim. Leave historical reports alone and never use stale evidence. Terminal shows status, suite/scenario/step summaries, duration, first useful safe error and the fresh report path; no default JSON output. Report layout version 1 is independent of suite, approval, and recipe result versions.

Execution must attempt cleanup after failed preparation, assertion, cancellation or evidence errors once it owns resources. Runtime holds its managed lease through bounded stop; external profiles do readiness only. HTTP deletes only a known captured resource; an unavailable ID after a possible write needs a safe cleanup diagnostic, never guessed deletion. Browser adapter closes its own context/browser/driver on every path. A cleanup error blocks but must not erase earlier step evidence. Hard termination can leave resources; no promise that closing a browser or stopping a process rolls back app data.

## Browser dependency gate

Registry and upstream metadata inspected for `playwright-rs` `=0.21.1`: tag object `3187c784bd0c0068add1e78f66d2b7ebd8e754fb` peels to `c12a1c9dec30486f4f32bd070ead3d8de059dc9b`, matching the downloaded `.crate` VCS metadata (`crates/playwright`). The archive SHA-256 matches the crates.io index: `e687b2d5cd541675ef07fb9bf19a1e018b14b5658be874742073079c73a077cd`. Packaged `build.rs` selects Playwright driver `1.65.1`. The npm `playwright-core` `1.65.1` archive matches registry SHA-512 and its `browsers.json` maps Chromium and headless shell to revision `1255`, Chromium `159.0.8154.6`. Metadata/integrity checks do not verify driver binaries, feature builds or browser launch.

Core retains the documented Rust 1.89+ support target (not measured here). Optional `browser` requires at least Rust 1.95 upstream; check the actual locked transitive MSRV before claiming support. Use local driver stdio and an explicitly provisioned compatible driver and Chromium; set `PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1` for feature builds. Disable fallback to arbitrary drivers/profiles, keep Chromium sandbox and TLS checks enabled, and block missing or unsupported provision. No implicit installs, downloads or host changes on any replay. Feature build, launch, sandbox, and pass/fail/blocked fixture checks are MAT-16 obligations, not concluded by this ADR.

## Workstream boundaries

Integrate only from the reviewed contract commit. The integrator owns `main.rs`, `lib.rs`, manifests/lockfile and cross-adapter CLI integration tests. MAT-15 owns `planning.rs`, `execution.rs`, and common loader/selection (`contract/load.rs`, ID policy in `contract/mod.rs`); MAT-14 owns `report.rs`, `evidence.rs`, and their tests. MAT-15 may draft control flow in parallel but must integrate only against the landed evidence seam. MAT-16 then owns `contract/browser.rs`, `browser_replay.rs` and browser tests/fixture; MAT-18 owns `http_replay.rs`, `replay.rs`, runtime capture and their focused tests. Neither edits the other's adapter files. MAT-19 starts after command/adapter integration and owns skill, guides and final acceptance. The current guides show the pinned release behavior until implementation lands. This ADR does not approve a real pilot or any external target.
