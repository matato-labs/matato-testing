@verification @linux
Feature: HTTP scheduling

  Scenario: Parallel HTTP iterations check every response before the next suite
    Given a dedicated loopback endpoint for replay
    When three parallel requests receive one malformed response before another suite
    Then all iterations are reported and only the failing suite skips its next step

  Scenario: Sequential suites and iterations wait for each response
    Given a dedicated loopback endpoint for replay
    When a sequential request waits on a delayed first reply
    Then the second iteration succeeds without overlapping the first

  Scenario Outline: Invalid scenario with <defect> does not send requests
    Given a dedicated loopback endpoint for replay
    When I execute a scenario with <defect>
    Then the CLI rejects the unchanged scenario without sending requests

    Examples:
      | defect           |
      | mismatched-id    |
      | excessive-repeat |

  Scenario: An unmet poll fails at the deadline without running later steps
    Given a dedicated loopback endpoint for replay
    When the polled job remains pending through the deadline
    Then the poll fails and the next request is skipped
