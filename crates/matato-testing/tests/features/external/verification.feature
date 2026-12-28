@verification @linux
Feature: Draft verification and publication

  Scenario: Publishes exact full pass and replays without policy
    Given a dedicated loopback endpoint for replay
    When I stage and verify the widget suite
    Then the exact manifest is published with the verification receipt
    When I verify a competing draft and replay all suites without bindings
    Then the receipt is unchanged and the HTTP suite is excluded
    When I add a direct suite without supplying its origin
    Then replay stops before running either suite
    When I replay the widget suite with valid, altered and missing receipts
    Then the published suite passes and rejects tampered or missing verification evidence

  Scenario Outline: Reject a <kind> manifest
    Given a dedicated loopback endpoint for replay
    When I replay a <kind> manifest and inspect versioned drafts
    Then the <kind> manifest is rejected before fixture IO

    Examples:
      | kind           |
      | versioned      |
      | nested-version |
      | untyped        |
      | legacy-browser |

  Scenario Outline: Block <defect> before fixture IO
    Given a dedicated loopback endpoint for replay
    When I submit a draft with <defect>
    Then <phase> rejects the draft without publication or fixture IO

    Examples:
      | defect          | phase        |
      | policy-mismatch | verification |
      | missing-cleanup | verification |
      | outside-path    | verification |
      | query           | staging      |
      | auth-config     | staging      |
      | auth-step       | staging      |
      | socket          | staging      |
      | executable      | verification |

  Scenario: Failed assertion keeps feedback and allows only one bounded revision
    Given a dedicated loopback endpoint for replay
    When I verify a draft against a failing health check
    Then the report preserves feedback without publication
    When I retry the candidate and verify a revision
    Then the retry is refused and the revision preserves the manifest
    Then the revised run has a distinct report and only one revision is allowed

  Scenario: Failed cleanup keeps diagnostics and never publishes
    Given a dedicated loopback endpoint for replay
    When the fixture fails to delete the widget during verification
    Then cleanup diagnostics remain and publication and revision are blocked

  Scenario: Stale references and candidate mutation cannot publish
    Given a dedicated loopback endpoint for replay
    When a reference changes before verification and a restaged manifest changes during replay
    Then both stale inputs have separate reports and the passing replay stays unpublished

  Scenario: Replaced policy during replay is stale even with identical bytes
    Given a dedicated loopback endpoint for replay
    When an identical copy replaces the policy during verification
    Then the passing widget replay reports a stale policy and stays unpublished
