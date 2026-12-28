@interactive_browser
Feature: Interactive browser manifests

  Scenario: Describes interactive suites without target and rejects unsupported steps
    Given an empty temporary project directory
    Then describes interactive suites without target and rejects unsupported steps

  Scenario: Interactive paths allow one trailing slash only on valid paths
    Given an empty temporary project directory
    Then interactive paths allow one trailing slash only on valid paths

  Scenario: Existing app requires an explicit selection and a runtime origin
    Given an empty temporary project directory
    Then existing app requires an explicit selection and a runtime origin
