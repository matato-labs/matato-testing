@browser_manifest
Feature: Browser manifest validation

  Scenario: Browser manifest matches only the reviewed origin and fixture
    Given a shop manifest on the reviewed origin
    Then browser manifest matches only the reviewed origin and fixture

  Scenario: Browser manifest rejects untyped or ambiguous steps
    Given a shop manifest on the reviewed origin
    Then browser manifest rejects untyped or ambiguous steps

  @linux @browser
  Scenario: Missing local provision blocks without a fixture probe
    Given a dedicated loopback endpoint for replay
    Then missing local provision blocks without a fixture probe
