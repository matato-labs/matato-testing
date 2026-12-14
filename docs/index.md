# Matato Testing documentation

Matato Testing replays JSON scenarios against HTTP APIs, WebSocket services, and browser apps without an agent at run time.

## Choose a task

- [Install the CLI and run the checkout example](getting-started.md).
- [Write an HTTP check, capture values, or test a WebSocket event](api-scenarios.md).
- [Test a browser workflow on an existing app or managed fixture](browser-replay.md).
- [Draft scenarios with Pi and review them offline](agent-planning.md).
- [Select a target, run checks, and save evidence in CI](running-tests.md).
- [Diagnose failures and blocked runs](troubleshooting.md).
- [Build the runner, test changes, and trace design decisions](development.md).

## Key terms

A **catalog** contains the entries under `.matato-testing/suites/` and `.matato-testing/scenarios/` in the current project. A **suite** declares one or more scenarios in `suite.json`. A **scenario** checks one behavior through ordered steps. A **capture** names a response value for later steps in the same scenario.

An **origin** is the scheme, host, and optional port of a running app. A **fixture** supplies controlled test state. A **binding** identifies the target a run must use. A **verdict** records whether a check passed, failed, or could not complete.

Use the [CLI reference](../skills/matato-testing/references/cli.md) for exact options. The [example run map](examples/behavior-map/order-flow.html) shows an offline report; open the file locally to view it.
