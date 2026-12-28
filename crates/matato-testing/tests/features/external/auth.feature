@verification @linux
Feature: HTTP credentials

  Scenario: A single HTTP config publishes JSON and polls for the job result
    Given a nonblocking loopback endpoint for authenticated replay
    Then a single HTTP config publishes JSON and polls for the job result

  Scenario: Endpoint token is shared across scenarios but selection only loads its identities
    Given a nonblocking loopback endpoint for authenticated replay
    Then endpoint token is shared across scenarios but selection only loads its identities

  Scenario: Bad suite setup skips steps and cleanup while other suites run
    Given a nonblocking loopback endpoint for authenticated replay
    Then bad suite setup skips steps and cleanup while other suites run

  Scenario: Cancelling an inflight login reports cancellation without replay
    Given a nonblocking loopback endpoint for authenticated replay
    Then cancelling an inflight login reports cancellation without replay

  Scenario: Login redirects and invalid tokens block without bearer traffic
    Given a nonblocking loopback endpoint for authenticated replay
    Then login redirects and invalid tokens block without bearer traffic

  Scenario: Bearer preflight checks both origins before sending login credentials
    Given a nonblocking loopback endpoint for authenticated replay
    Then bearer preflight checks both origins before sending login credentials

  Scenario: An authority in a request path blocks before login or replay
    Given a nonblocking loopback endpoint for authenticated replay
    Then an authority in a request path blocks before login or replay
