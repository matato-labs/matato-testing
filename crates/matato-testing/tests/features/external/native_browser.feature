@verification @linux
Feature: Browser verification

  @live_browser @browser @linux
  Scenario: Browser staged and saved replay use operator scope and application state evidence
    Given a dedicated loopback endpoint for replay
    Then browser staged and saved replay use operator scope and application state evidence
