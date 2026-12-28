@verification @linux
Feature: Draft verification and publication

  Scenario: Publishes exact full pass and replays without policy
    Given a dedicated loopback endpoint for replay
    Then publishes exact full pass and replays without policy

  Scenario: Versioned and untyped manifests do not reach replay or stage
    Given a dedicated loopback endpoint for replay
    Then versioned and untyped manifests do not reach replay or stage

  Scenario: Blocks out of scope or unowned writes before any fixture io
    Given a dedicated loopback endpoint for replay
    Then blocks out of scope or unowned writes before any fixture io

  Scenario: Failed assertion keeps feedback and allows only one bounded revision
    Given a dedicated loopback endpoint for replay
    Then failed assertion keeps feedback and allows only one bounded revision

  Scenario: Failed cleanup keeps diagnostics and never publishes
    Given a dedicated loopback endpoint for replay
    Then failed cleanup keeps diagnostics and never publishes

  Scenario: Stale references and candidate mutation cannot publish
    Given a dedicated loopback endpoint for replay
    Then stale references and candidate mutation cannot publish

  Scenario: Replaced policy during replay is stale even with identical bytes
    Given a dedicated loopback endpoint for replay
    Then replaced policy during replay is stale even with identical bytes
