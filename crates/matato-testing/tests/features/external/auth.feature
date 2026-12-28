@verification @linux
Feature: HTTP credentials

  Scenario: A single HTTP config publishes JSON and polls for the job result
    Given a nonblocking loopback endpoint for authenticated replay
    When I describe and execute the authenticated publish and poll job
    Then the job passes without persisting or displaying credentials

  Scenario Outline: Only identities needed by <selector> are loaded
    Given a nonblocking loopback endpoint for authenticated replay
    When I execute <selector> with only its required credentials
    Then one login serves <count> selected scenarios and cleanup succeeds

    Examples:
      | selector     | count |
      | widget-check | 2     |
      | first        | 1     |

  Scenario: Bad suite setup skips steps and cleanup while other suites run
    Given a nonblocking loopback endpoint for authenticated replay
    When I replay two suites with a missing credential in the first
    Then the first suite skips replay and cleanup while the second passes

  Scenario: Cancelling an inflight login reports cancellation without replay
    Given a nonblocking loopback endpoint for authenticated replay
    When I interrupt the CLI during login
    Then the report records cancellation and no replay requests follow

  Scenario Outline: Login with HTTP <code> blocks bearer traffic
    Given a nonblocking loopback endpoint for authenticated replay
    When login returns HTTP <code> with an invalid token and a redirect location
    Then the <failure> diagnostic excludes the token and no bearer request follows

    Examples:
      | code | failure |
      | 307  | status  |
      | 201  | status  |
      | 401  | status  |
      | 200  | token   |

  Scenario Outline: Bearer preflight checks the <origin> origin
    Given a nonblocking loopback endpoint for authenticated replay
    When I use localhost for the <origin> origin
    Then preflight rejects the destination before login or replay

    Examples:
      | origin |
      | app    |
      | login  |

  Scenario: An authority in a request path blocks before login or replay
    Given a nonblocking loopback endpoint for authenticated replay
    When I execute an authenticated request with an authority in its path
    Then manifest validation prevents both login and replay
