@verification @linux
Feature: WebSocket replay

  Scenario: A single config subscribes publishes and consumes the matching WebSocket event
    Given a dedicated loopback endpoint for replay
    Then a single config subscribes publishes and consumes the matching WebSocket event

  Scenario: WebSocket wait fails at the deadline and drops the connection
    Given a dedicated loopback endpoint for replay
    Then WebSocket wait fails at the deadline and drops the connection
