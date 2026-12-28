@adapter_evidence @linux
Feature: HTTP replay evidence

  Scenario: Direct HTTP library replays the selected bearer scenario with a JSON capture
    Given a bearer endpoint with a captured checkout identifier
    Then direct HTTP library replays the selected bearer scenario with a JSON capture

  Scenario: HTTP missing created id blocks cleanup without guessing a target
    Given a creation response missing its identifier
    Then HTTP missing created id blocks cleanup without guessing a target

  Scenario: HTTP preserves the assertion when cleanup fails and does not run siblings
    Given an endpoint failing both assertion and cleanup
    Then HTTP preserves the assertion when cleanup fails and does not run siblings
