@verification @linux
Feature: WebSocket replay

  Scenario: A single config subscribes publishes and consumes the matching WebSocket event
    Given a dedicated loopback endpoint for replay
    When I describe the event scenario before replay
    Then the description is ordered and sanitized without replay or results
    When I replay the same event scenario on two origins and generate reports
    Then both runs consume the matching event and redact sensitive evidence

  Scenario: WebSocket wait fails at the deadline and drops the connection
    Given a dedicated loopback endpoint for replay
    When the peer sends only an unrelated event before the deadline
    Then the socket is dropped and replay skips the next request
