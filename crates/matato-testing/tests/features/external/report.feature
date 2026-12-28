@report
Feature: Report storage and provenance

  Scenario: Provenance distinguishes clean dirty and detached checkouts
    Given an empty temporary project directory
    When Git provenance is read across checkout changes
    Then the final revision reflects the working tree

  @linux
  Scenario: Fresh human reports keep verdicts and safe diagnostics
    Given an empty temporary project directory
    When pass fail and blocked runs are rendered
    Then each report preserves its verdict and masks sensitive diagnostics

  @linux
  Scenario: Attachments are local completed run and step evidence only
    Given an empty temporary project directory
    When a second run finishes without matching screenshot evidence
    Then the second report links no screenshots

  @linux
  Scenario: Screenshot storage stops before the first omitted step
    Given an empty temporary project directory
    When screenshots reach the step capture limit
    Then only the retained step has a stored screenshot

  @linux
  Scenario: Capture budget preserves verdict and first failure
    Given an empty temporary project directory
    When a failure is rendered after exhausting the capture budget
    Then the bounded report retains the verdict and first failure

  @linux
  Scenario: Refuses redirected or reused run storage without claiming a fresh path
    Given an empty temporary project directory
    When report storage is redirected or reused
    Then the fallback claims no fresh path and historical evidence is intact
