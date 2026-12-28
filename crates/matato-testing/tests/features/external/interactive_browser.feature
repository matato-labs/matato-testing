@interactive_browser @live_browser @browser @linux
Feature: Interactive browser replay

  Scenario: Replays runtime origin without managing the app
    Given a disposable browser project with a managed fixture
    When I replay saved, mismatched and cross-origin steps against an existing app
    Then the runner preserves the app and refuses cross-origin traffic

  Scenario: Replays CRUD twice with clean ownership
    Given a disposable browser project with a managed fixture
    When I replay widget CRUD twice
    Then each run owns its screenshots and cleans up its data

  Scenario: Distinguishes assertion mismatch from denied write
    Given a disposable browser project with a managed fixture
    When I replay a mismatched creation assertion
    Then the assertion fails with a screenshot and the fixture stops
    When I retry with a forbidden write
    Then the policy blocks the write and releases the fixture

  Scenario: Replays scoped SPA reads with notifications offline
    Given a disposable browser project with a managed fixture
    When I replay SPA reads with online, offline, out-of-scope and rate-limited requests
    Then only the scoped offline replay passes and the audit records allowed reads

  Scenario: Value assertions wait for unique input
    Given a disposable browser project with a managed fixture
    When I assert the pending value after loading it
    Then the pending value eventually matches without writes

  Scenario Outline: Reject a value assertion on <test_id>
    Given a disposable browser project with a managed fixture
    When I check the placeholder <test_id> for "<value>"
    Then the placeholder fails the value assertion without writes

    Examples:
      | test_id         | value          |
      | status          |                |
      | duplicate-value | Synthetic Beta |

  Scenario: Replays exact directory paths through the gateway
    Given a disposable browser project with a managed fixture
    When I replay directory paths through the gateway
    Then the directory replay passes without writes

  Scenario: Missing fixture page blocks instead of passing url assertion
    Given a disposable browser project with a managed fixture
    When I navigate to a missing fixture page
    Then navigation blocks before the URL assertion

  Scenario: Termination cleans up after an in flight scenario
    Given a disposable browser project with a managed fixture
    When I terminate the replay after creation
    Then the cancelled run stops the fixture and releases ownership

  Scenario: Termination during fixture proof overrides the response
    Given a disposable browser project with a managed fixture
    When I terminate the replay during fixture proof
    Then cancellation blocks proof before browser setup

  Scenario: Unsafe teardown prevents later scenarios and replay
    Given a disposable browser project with a managed fixture
    When I replay a suite with unsafe teardown
    Then cleanup failure leaves ownership active and skips the next scenario
    When I retry the unsafe fixture
    Then the unavailable fixture prevents another run
