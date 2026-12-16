@browser @linux
Feature: Manage browser fixture ownership and teardown

  Background:
    Given a managed browser fixture

  Scenario: Clean up only the current run
    Given another run owns an unrelated fixture
    When I prepare and finish the fixture with "start", "ready" and "stop"
    Then setup acquires the explicit target
    And teardown succeeds
    And stop runs once and removes the owned fixture
    And the unrelated fixture stays unchanged

  Scenario: Readiness times out
    When I prepare and finish the fixture with "start", "hang" and "stop"
    Then setup fails
    And setup returns within three seconds
    And teardown succeeds
    And stop runs once and removes the owned fixture

  Scenario: Start fails after taking ownership
    When I prepare and finish the fixture with "partial-start", "hang" and "stop"
    Then setup fails
    And startup leaves ownership but skips readiness
    And teardown succeeds
    And stop runs once and removes the owned fixture

  Scenario: The start program cannot spawn
    When I prepare and finish the fixture with "invalid-executable", "ready" and "stop"
    Then setup fails
    And teardown succeeds
    And stop runs once and removes the owned fixture

  Scenario: A stop timeout is not retried
    When I prepare and finish the fixture with "start", "ready" and "slow-stop"
    Then teardown fails within three seconds
    And stop runs once and removes the owned fixture

  Scenario: A descendant holds stdout open
    When I prepare and finish the fixture with "start", "hold-stdout" and "stop"
    Then setup fails
    And teardown succeeds
    And stop runs once and removes the owned fixture
    And the lifecycle returns within three seconds and the descendant stops

  Scenario: SIGINT cancels readiness while the current run owns the lease
    When a competitor requests the lease and I interrupt readiness
    Then the competitor fails setup without stopping the fixture
    And the worker observes cancellation, finishes and reaps the command
    And stop runs once and removes the owned fixture
    And the next run can acquire and release the lease
