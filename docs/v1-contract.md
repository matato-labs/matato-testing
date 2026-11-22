# MatatoTesting V1 contract (MAT-7 / Wave 0)

This contract implements the boundary from [ADR 0001](adrs/0001-agent-planning-and-deterministic-replay.md). The CLI replays approved recipes without Pi or an LLM. Recipes test real application behavior, not unit tests. Each scenario owns its setup, assertions and cleanup, uses supported application interfaces, and must not rely on another scenario or a previous run. Report unavailable fixtures as blocked. Markdown is for review, not execution. There is no step DSL, test adapter or scheduler.

```text
reviewed plan.md + project.json + suite.json
                     |
              read-only preflight
                     |
      prepare -> replay in suite order -> finish
                     |
                  latest.json
                     |
        explicit clean-main publication
                     |
              baseline/main.json
```

## CLI and files

```text
matato-testing validate <root> <suite-id> <profile-id>
matato-testing run <root> <suite-id> <profile-id>
matato-testing publish-baseline <root> <suite-id>
```

`root` is an explicit path (use `.` for the current directory), not an inferred repo. `validate` works without Git and prints `valid: <suite-id> (<profile-id>)` on success. `run` uses the same loader. `run` executes the selected suite and replaces only its latest run report. `publish-baseline` explicitly replaces the selected suite's baseline after rechecking the latest report and checkout.

All input files are UTF-8. JSON objects have the fields shown by the Rust types. Required fields cannot be omitted, and unknown fields, unknown variants and duplicate fields are errors. The integer `version` is required and must be `1` in each project, suite, scenario result and report. IDs match `[a-z0-9]+([.-][a-z0-9]+)*`. Suite IDs are unique by directory, profile IDs by project and scenario IDs by suite. Keep an ID when editing the recipe for the same outcome; do not reuse it for a different outcome.

- `.matato-testing/project.json`: `{version, profiles}`. `profiles` is an array of `{id, runtime}`; the CLI must select one. `runtime` is tagged by `kind`. `managed` requires `target`, `start`, `readiness`, `stop`. `external` requires `target`, `readiness` and forbids `start`/`stop`. `target` is a nonblank, NUL-free string whose meaning belongs to the recipes; the CLI does not infer or contact a target.
- `.matato-testing/suites/<suite-id>/suite.json`: `{version, id, scenarios}`. `id` must match the directory. `scenarios` is a nonempty ordered array of `{id, replay}`.
- `.matato-testing/suites/<suite-id>/plan.md`: one top-level CommonMark heading of the exact form `## Scenario: <id>` at the start of a line for each scenario. Include the initial state, inputs, interface, steps, expected outcome and side effects below it. The loader compares the set of these headings with the suite IDs and rejects duplicates, missing IDs and extra IDs. Prose order is not execution order. Mentions in prose, fenced code, quoted headings and nested headings do not count.
- `.matato-testing/suites/<suite-id>/tests/`: conventional location for app-native recipes; commands may also reference checked-in files elsewhere under the repo root.

A command is `{program, args, cwd, timeout_ms}`. Example:

```json
{"program":".matato-testing/suites/order-flow/tests/replay.sh","args":["order.placed"],"cwd":".","timeout_ms":15000}
```

`program` and `cwd` are normalized paths relative to `root` (not to each other). Use `/` separators, no empty, `.` or `..` component, no backslash, colon or NUL. `cwd` may be `.` for the root. `program` must exist as a regular file with an execute bit on Unix; `cwd` must exist as a directory. Preflight canonicalizes them and the input files and rejects paths that resolve outside the canonical root. The loader validates the whole selected suite and its plan and all project profiles before any config command, Git probe or artifact write. It does not scan unselected suites. `args` is a required array of literal NUL-free strings, possibly empty. `timeout_ms` is an integer from 1 to 300000 inclusive, per command.

Launch the resolved file directly, with the specified args and cwd, no shell interpolation, PATH lookup for `program`, stdin, or command-string splitting. A checked-in executable wrapper can choose its interpreter or call the app's toolchain. Child processes inherit the caller's environment; the CLI sets `MATATO_TARGET` to the selected target and `MATATO_RUN_ID` to an opaque token unique to the run. Suites are **trusted repo code**. These path and timeout checks are not a sandbox, credential filter, or protection against concurrent filesystem mutation. Review recipes and use a disposable test target. Recipes own any network access, state they create and app-side effects.

## Lifecycle and result protocol (Wave 1)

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

### Run report and baseline

`run` atomically replaces `.matato-testing/results/<suite-id>/latest.json` under `root` and emits the same JSON report on stdout after a successful write. The terminal summary and diagnostics go to stderr. Keep results Git-ignored in consuming repos. Result paths are CLI-owned, never configurable. Reject symlinks at artifact directories and file paths; do not write outside the canonical root. Use a temporary file in the destination directory for replacement. Do not run multiple invocations that write to the same checkout concurrently. No history or automatic publication.

The `RunReport` fields are `version`, `suite_id`, `profile_id`, `start_revision`, `end_revision`, `status`, `runtime_error` (optional string), `cleanup`, and `scenarios` (one result for every scenario in suite order). If runtime start/readiness/stop fails, include the diagnostic(s) in `runtime_error`. `cleanup` is `not_required` if no managed start was attempted, `passed` if managed stop succeeded, or `failed` if managed cleanup failed. `failed` requires a nonblank `runtime_error`. The report identifies the revision and supplies a compact verdict and per-scenario details. Use `blocked` if any scenario is blocked or if there is a runtime error; otherwise `fail` if any scenario failed; otherwise `pass`. The CLI returns 0, 1 or 2 to match that aggregate status. Exit 3 is a CLI error (usage, invalid input, missing Git provenance, report I/O failure or refused publication); do not represent it as a test verdict. Help, successful validation and successful publication exit 0. A failed preflight emits no run report and leaves any prior artifacts unchanged.

A `Revision` is `{commit, branch, clean}`: full Git `HEAD` object ID, local branch name (`null` for detached HEAD), and whether the worktree/index has no tracked changes or nonignored untracked files and the selected suite's declared harness inputs match the committed files. Relevant ignored files in the suite directory and ignored command entry points do not qualify. `run` requires `root` to be the Git worktree root with a commit. Git probes must not honor environment overrides that redirect the repo, worktree or index. Capture revision before any recipe and again after cleanup, before writing the run report. Dirty or detached checkouts can run but cannot qualify unless both recorded revisions and the current checkout meet the publication rule below.

`publish-baseline` accepts only the suite's fixed `latest.json` under the supplied root; no arbitrary report path, claimed commit or branch override. Require a structurally valid V1 report with matching suite ID, valid IDs, unique and nonempty scenario results, valid V1 envelopes and consistent aggregate status. Require matching scenario IDs and order, a cleanup outcome consistent with the selected profile, and `start_revision == end_revision == current revision`: a clean checkout on local `main` at the recorded commit. The command does not fetch or change branches. It atomically replaces `.matato-testing/results/<suite-id>/baseline/main.json` with that report, including per-scenario statuses. Publication checks provenance, not whether all assertions passed; artifacts are trusted local output, not signed attestations. A fully consistent forged local report may pass. Snapshots cannot detect changes reverted between probes, and recipes may use inputs outside the declared harness. Refusal leaves the baseline unchanged. `run` never writes the baseline. An absent scenario or stale baseline is not proof of a regression.

## Rust interfaces and ownership

One workspace member, `crates/matato-testing/`, builds the `matato-testing` binary and `matato_testing` library. No dependency on the planning skill. `src/lib.rs`, `src/main.rs`, workspace manifests/lock and shared contract changes belong to the sole integrator when adding Wave 1 wiring. The CLI composes the modules below.

| Owner | Files (relative to `crates/matato-testing/`) | Interface and responsibility |
| --- | --- | --- |
| MAT-7 / integrator | `src/contract/{mod,load,result}.rs`, `tests/contract.rs`, `tests/fixtures/contract/` | `contract::load(root: &Path, suite_id: &str, profile_id: &str) -> Result<LoadedSuite, String>`; `validate_id(id: &str) -> Result<(), String>`; `ScenarioResult::validate_for(&self, scenario_id: &str) -> Result<(), String>`; `Status::exit_code(self) -> u8`. Public types: `LoadedSuite`, `Project`, `NamedProfile`, `RuntimeProfile`, `Suite`, `Scenario`, `CommandSpec`, `ScenarioResult`, `Status`, `Revision`, `RunReport`. Public constants: `VERSION: u32`, `MAX_TIMEOUT_MS: u64`. `load` returns resolved command paths; directly deserialized specs are not preflighted. |
| MAT-8 | `src/runtime.rs` (or `src/runtime/`), `tests/runtime.rs`, `tests/fixtures/runtime/` | `Runtime<'a>::new(profile: &'a RuntimeProfile, run_id: &'a str) -> Runtime<'a>` (no side effects); `prepare(&mut self) -> Result<(), String>`; `finish(self) -> Result<(), String>`. Own process supervision and lifecycle state. Shared process entry: `runtime::execute(command: &CommandSpec, target: &str, run_id: &str) -> Result<CommandOutput, String>`, where `CommandOutput { pub exit_code: Option<i32>, pub stdout: Vec<u8> }` (`None` means signal/no code). Capture at most 65537 stdout bytes and drain the rest to let replay detect overflow without unbounded memory; lifecycle ignores this buffer. The integrator calls `finish` after every `prepare` attempt. |
| MAT-5 | `src/replay.rs`, `tests/replay.rs`, `tests/fixtures/replay/` | `replay::run(scenario: &Scenario, target: &str, run_id: &str) -> ScenarioResult`. Consume MAT-8's process interface. Own the stdout envelope and exit-code agreement for a single scenario. No Git, reporting, lifecycle changes or plan parsing. |
| MAT-6 | `src/report.rs`, `tests/report.rs`, `tests/fixtures/report/` | `report::revision(root: &Path) -> Result<Revision, String>`; `write_latest(root: &Path, report: &RunReport) -> Result<(), String>`. Own report validation, artifact paths, persistence and Git provenance. |
| MAT-11 | `src/baseline.rs`, `tests/baseline.rs` | `baseline::publish_baseline(root: &Path, suite_id: &str) -> Result<(), String>`. Reuse report helpers. Own publication eligibility and comparison policy. |
| MAT-12 | `examples/pilot/` | Own the loopback app, disposable fixture state and app-native recipes. Depend on the CLI contract, not private Rust APIs. |
| MAT-10 | CLI composition and integration tests | Connect the modules and prove the HTTP pilot through the CLI, including failure and cleanup. |

Each workstream adds only its files; the integrator registers modules and connects `load → revision → prepare → replay → finish → revision → write_latest`. The integration layer also assembles blocked results when preparation fails. Use one run token across the sequence. Coordinate any new dependency or shared interface change through the integrator. The Wave 0 valid fixture covers both profile kinds and two reviewed outcomes; its sentinel executable is **not** a replay pilot. Invalid overlays replace `project.json`, `suite.json`, or `plan.md` in disposable copies. Downstream fixtures must not modify these files or use live app data.
