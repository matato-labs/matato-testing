@adapter_evidence @linux
Feature: HTTP replay evidence

  Scenario: Direct HTTP library replays the selected bearer scenario with a JSON capture
    Given a bearer endpoint with a captured checkout identifier
    When I replay only the purchase on the base path and then the origin
    Then only the origin passes the purchase and cleanup

  Scenario Outline: Reject invalid <issue> even on an unselected scenario
    Given a dedicated loopback endpoint for replay
    When I replay the purchase with invalid <issue> on an unselected scenario
    Then the invalid checkout manifest prevents replay

    Examples:
      | issue  |
      | status |
      | login  |

  Scenario: HTTP missing created id blocks cleanup without guessing a target
    Given a creation response missing its identifier
    When I replay the unaddressable cart
    Then HTTP missing created id blocks cleanup without guessing a target

  Scenario: HTTP preserves the assertion when cleanup fails and does not run siblings
    Given an endpoint failing both assertion and cleanup
    When I replay only the rejected checkout
    Then HTTP preserves the assertion when cleanup fails and does not run siblings
