@verification @linux
Feature: HTTP scheduling

  Scenario: Parallel HTTP iterations check every response before the next suite
    Given a dedicated loopback endpoint for replay
    Then parallel HTTP iterations check every response before the next suite

  Scenario: Sequential suites and iterations wait for each response
    Given a dedicated loopback endpoint for replay
    Then sequential suites and iterations wait for each response

  Scenario: Invalid scenario layout or repeat does not send requests
    Given a dedicated loopback endpoint for replay
    Then invalid scenario layout or repeat does not send requests

  Scenario: An unmet poll fails at the deadline without running later steps
    Given a dedicated loopback endpoint for replay
    Then an unmet poll fails at the deadline without running later steps
