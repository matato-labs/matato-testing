@report
Feature: Report storage and provenance

  Scenario: Provenance distinguishes clean dirty and detached checkouts
    Given an empty temporary project directory
    Then provenance distinguishes clean dirty and detached checkouts

  @linux
  Scenario: Fresh human reports keep verdicts and safe diagnostics
    Given an empty temporary project directory
    Then fresh human reports keep verdicts and safe diagnostics

  @linux
  Scenario: Attachments are local completed run and step evidence only
    Given an empty temporary project directory
    Then attachments are local completed run and step evidence only

  @linux
  Scenario: Screenshot storage stops before the first omitted step
    Given an empty temporary project directory
    Then screenshot storage stops before the first omitted step

  @linux
  Scenario: Capture budget preserves verdict and first failure
    Given an empty temporary project directory
    Then capture budget preserves verdict and first failure

  @linux
  Scenario: Refuses redirected or reused run storage without claiming a fresh path
    Given an empty temporary project directory
    Then refuses redirected or reused run storage without claiming a fresh path
