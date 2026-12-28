@verification @linux
Feature: Browser verification

  @live_browser @browser @linux
  Scenario: Browser staged and saved replay use operator scope and application state evidence
    Given a dedicated loopback endpoint for replay
    When I verify the browser draft under each fixture state and replay its saved suite
    Then the saved replay records screenshots and blocks the unlisted asset
