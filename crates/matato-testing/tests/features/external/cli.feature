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
    When the HTTP pilot passes and then fails an assertion
    Then the failed run map records the latest pilot result

  Scenario Outline: Bare <command> prints usage before discovery
    Given an empty temporary project directory
    When the CLI receives "<command>"
    Then usage for <command> is printed and the previous report is unchanged

    Examples:
      | command  |
      | describe |
      | execute  |

  Scenario Outline: Invalid selector in <command> is rejected before discovery
    Given an empty temporary project directory
    When the CLI receives "<command>"
    Then the CLI exits with 3 and leaves the previous report unchanged

    Examples:
      | command                               |
      | execute order-flow                    |
      | execute --all --id health             |
      | execute --id *                        |
      | execute --origin https://example.test |
      | describe --suites --scenarios         |

  Scenario Outline: List saved catalog IDs with <flags>
    Given a saved health scenario and a web suite without bindings
    When I describe the saved catalog with "<flags>"
    Then the CLI lists only "<ids>" in order and leaves the previous report unchanged

    Examples:
      | flags                     | ids                      |
      | --suites                  | web                      |
      | --scenarios               | health web.view web.edit |
      | --all --scenarios         | health web.view web.edit |
      | --id web --scenarios      | web.view web.edit        |
      | --id web.edit --scenarios | web.edit                 |

  Scenario: Describe all saved scenarios without bindings
    Given a saved health scenario and a web suite without bindings
    When I describe the saved catalog with "--all"
    Then both descriptions are visible and the previous report is unchanged

  Scenario: A directory id wins over a matching scenario
    Given an empty temporary project directory
    When the CLI lists a suite sharing its ID with a scenario
    Then only the suite member is listed

  Scenario: Duplicate scenario ids remain visible but cannot select a scenario
    Given an empty temporary project directory
    When the CLI lists and selects a duplicated scenario ID
    Then both copies are listed and selection is rejected without results

  Scenario Outline: Latest snapshot stays inside the project with a linked <target>
    Given an empty temporary project directory
    When the CLI writes through a linked <target>
    Then the external marker is untouched and the snapshot stays local

    Examples:
      | target    |
      | directory |
      | file      |

  Scenario: Execute all blocks a suite whose manifest changes during replay
    Given a dedicated loopback endpoint for replay
    When a later suite changes while execute all runs
    Then the changed suite is blocked before any request

  Scenario: Execute all reports live progress in catalog and declaration order
    Given a dedicated loopback endpoint for replay
    When execute all streams progress for mixed suites
    Then the final report follows catalog order and excludes the browser suite
