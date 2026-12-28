@cli @unix
Feature: Command selection and saved suites

  Scenario Outline: Preserve replay results with <state> Git state and HTTP <status>
    Given a saved health check with <state> Git state
    When the health endpoint returns <status>
    Then the CLI exits with <exit> and records the available revisions

    Examples:
      | state      | status | exit |
      | plain      | 200    | 0    |
      | unborn     | 200    | 0    |
      | nested     | 200    | 0    |
      | missing    | 200    | 0    |
      | broken     | 200    | 0    |
      | plain      | 500    | 1    |
      | committed  | 200    | 0    |
      | disappears | 200    | 0    |
      | disappears | 500    | 1    |

  Scenario: CLI replays the HTTP pilot and cleans up after an assertion failure
    Given an empty temporary project directory
    Then CLI replays the HTTP pilot and cleans up after an assertion failure

  Scenario: Bare commands and invalid selectors leave the previous report untouched
    Given an empty temporary project directory
    Then bare commands and invalid selectors leave the previous report untouched

  Scenario: Inventory lists saved scenarios and only named suites without bindings
    Given an empty temporary project directory
    Then inventory lists saved scenarios and only named suites without bindings

  Scenario: A directory id wins over a matching scenario
    Given an empty temporary project directory
    Then a directory id wins over a matching scenario

  Scenario: Duplicate scenario ids remain visible but cannot select a scenario
    Given an empty temporary project directory
    Then duplicate scenario ids remain visible but cannot select a scenario

  Scenario: Latest snapshot keeps writes inside the project
    Given an empty temporary project directory
    Then latest snapshot keeps writes inside the project

  Scenario: Execute all blocks a suite whose manifest changes during replay
    Given a dedicated loopback endpoint for replay
    Then execute all blocks a suite whose manifest changes during replay

  Scenario: Execute all reports live progress in catalog and declaration order
    Given a dedicated loopback endpoint for replay
    Then execute all reports live progress in catalog and declaration order
