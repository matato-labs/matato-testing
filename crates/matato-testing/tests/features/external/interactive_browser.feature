@interactive_browser
Feature: Interactive browser replay

  @live_browser @browser @linux
  Scenario: Replays runtime origin without managing the app
    Given a disposable browser project with a managed fixture
    Then replays runtime origin without managing the app

  @live_browser @browser @linux
  Scenario: Replays CRUD twice with clean ownership
    Given a disposable browser project with a managed fixture
    Then replays CRUD twice with clean ownership

  @live_browser @browser @linux
  Scenario: Distinguishes assertion mismatch from denied write
    Given a disposable browser project with a managed fixture
    Then distinguishes assertion mismatch from denied write

  @live_browser @browser @linux
  Scenario: Replays scoped SPA reads with notifications offline
    Given a disposable browser project with a managed fixture
    Then replays scoped SPA reads with notifications offline

  @live_browser @browser @linux
  Scenario: Value assertions wait for unique input and fail on placeholders
    Given a disposable browser project with a managed fixture
    Then value assertions wait for unique input and fail on placeholders

  @live_browser @browser @linux
  Scenario: Replays exact directory paths through the gateway
    Given a disposable browser project with a managed fixture
    Then replays exact directory paths through the gateway

  @live_browser @browser @linux
  Scenario: Missing fixture page blocks instead of passing url assertion
    Given a disposable browser project with a managed fixture
    Then missing fixture page blocks instead of passing url assertion

  @live_browser @browser @linux
  Scenario: Termination cleans up after an in flight scenario
    Given a disposable browser project with a managed fixture
    Then termination cleans up after an in flight scenario

  @live_browser @browser @linux
  Scenario: Termination during fixture proof overrides the response
    Given a disposable browser project with a managed fixture
    Then termination during fixture proof overrides the response

  @live_browser @browser @linux
  Scenario: Unsafe teardown prevents later scenarios and replay
    Given a disposable browser project with a managed fixture
    Then unsafe teardown prevents later scenarios and replay
