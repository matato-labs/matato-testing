# ADR 0001: Agent planning and deterministic replay

Status: Accepted for the first version. Implementation has not started.

[ADR 0003](0003-plan-execute-and-evidence.md) governs the next product phase where it supersedes this historical decision.

## Context

An agent should turn a request such as “test the order flow” into a repeatable suite. The suite tests the real app through HTTP, an event or message interface, a CLI, or a browser. It does not run unit tests. The tool must work across projects and ecosystems. Pi is the first planning interface, not a runtime dependency.

## Entry points

```mermaid
flowchart LR
    P[Pi planning skill] --> R[Review scenarios once]
    R --> S[Save plan and executable tests]
    S --> C[Standalone CLI runs saved suite]
    U[User or another agent] --> C
    M[Explicit publish on main] --> B[Replace main baseline]
```

1. The Pi skill reads relevant code and existing coverage. It proposes meaningful outcomes and explains important branches it did not include. If the user names an interface, use it. Otherwise, choose one per scenario. Do not duplicate a scenario across interfaces by default.
2. The review shows the initial state, inputs, key steps, expected outcomes, interface, and side effects. After one approval, the agent writes the runnable tests, invokes the CLI, and reports the first result.
3. Later runs select the checked-in suite by ID. They do not ask the agent to reinterpret the plan, regenerate code, or change assertions.

## Execution

```mermaid
flowchart LR
    C[Read project runtime and suite config] --> E[Start or connect to configured target]
    E --> H[Check readiness]
    H --> F[Set up known scenario state]
    F --> T[Execute saved test and assertions]
    T --> X[Clean up and stop owned resources]
```

A suite represents a flow. A scenario represents an independently runnable outcome. A step is an action or observation inside a scenario. For example, `order-flow` can contain `order.placed`, `order.payment-declined`, and `order.cancelled`. A single scenario can span several screens or HTTP calls. It gets one verdict, with the failing step when available.

The reviewed plan is the human-readable contract. Executable code is the replay recipe. Link both by stable scenario ID. Use the app's ecosystem to write tests rather than inventing a shared step language. The CLI needs a command and a result for each scenario, not knowledge of how to click, send a message, or assert a response.

The project supplies an explicit runtime profile: start, readiness, and stop commands for a tool-managed target; or a target and readiness check for an already-running environment. Start and stop can call Docker Compose, DevPod, or a local script. If there is no separate sandbox, use the project's explicit local test profile. Do not guess a target. Stop only resources the run owns.

Reuse existing fixtures first. Otherwise, write repeatable setup through supported app interfaces. If neither can produce the required state, report the scenario as blocked and describe the missing fixture. Do not depend on state from an earlier run, or on another scenario running first. Deterministic replay means repeating the approved procedure, not guaranteeing that the app will return the same result.

## Outputs

```mermaid
flowchart LR
    E[Scenario execution] --> V[Pass, fail, or blocked]
    V --> R[Current run report]
    V -->|Explicit publish of verified main run| M[Latest main baseline]
```

Track the reviewed plans and runnable tests in the target app's Git repo. Keep results separate. The current run report identifies the suite and revision, gives a short summary, and shows failures or blockers with the affected scenario, step, and expected versus actual behavior when available. A setup or readiness failure is not a failed assertion. A failing or blocked suite returns a nonzero exit status.

Keep only the latest published baseline for `main`. Publishing is explicit and checks that the run tested a clean checkout of `main` at the recorded commit. A normal run never replaces it. The baseline records the tested revision and per-scenario status; an absent scenario or stale revision is not proof of a regression. No historical database or automatic CI publication in the first version.

## Proposed layout

The file and command names below are provisional. Only this ADR exists now.

```text
matato-testing/                       # Standalone tool repo
├── docs/adrs/0001-agent-planning-and-deterministic-replay.md
├── skills/matato-testing/SKILL.md     # Proposed Pi planning workflow
└── src/                              # Proposed CLI and runtime orchestration

app-under-test/                       # Any consuming repo
└── .matato-testing/
    ├── project.json                  # Runtime profiles
    └── suites/order-flow/
        ├── plan.md                   # Reviewed scenarios and outcomes
        ├── suite.json                # Scenario IDs and replay commands
        └── tests/                    # Runnable tests, linked by scenario ID
```

## First implementation slice

Prove the CLI with a small HTTP app and two scenarios: one success and one business rejection. Verify that replay uses checked-in commands, cleanup runs after a test fails, an unreachable app reports blocked, and ordinary runs do not replace the main baseline. Then add the Pi skill and replay a suite it creates after review. Keep browser, CLI, and async support ecosystem-native; add adapter code only if a real pilot requires it. Defer auto-heal, hosted execution, and parallel scheduling.
