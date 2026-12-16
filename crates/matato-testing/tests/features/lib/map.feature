@map @linux
Feature: Show only screenshots that belong to the recorded step

  Scenario: Two scenarios share the same step name
    Given two scenarios reference a screenshot owned by the second
    When I generate the run map
    Then only the second scenario shows the screenshot, zoom control and timings

  Scenario: A recorded screenshot disappears
    Given two scenarios reference a screenshot owned by the second
    And the screenshot is "missing"
    When I generate the run map
    Then the map reports an unavailable screenshot
    And the map embeds no screenshot

  Scenario Outline: A recorded screenshot changes
    Given two scenarios reference a screenshot owned by the second
    And the screenshot is "<replacement>"
    When I generate the run map
    Then the map embeds no screenshot

    Examples:
      | replacement     |
      | script text     |
      | a different PNG |
      | a symlink       |

  Scenario: Legacy evidence has no step report
    Given a legacy run with a script in its runner error
    When I generate the run map
    Then the map shows no recorded steps and escapes the runner error

  Scenario Outline: Reject mismatched legacy screenshots
    Given a legacy run with a script in its runner error
    And a legacy browser report with "<mismatch>"
    When I generate the run map
    Then the map embeds no screenshot

    Examples:
      | mismatch             |
      | a different run      |
      | a different suite    |
      | a different scenario |
      | a parent link        |

  Scenario: Recover a matching legacy screenshot
    Given a legacy run with a script in its runner error
    And a legacy browser report with "matching identifiers and a local link"
    When I generate the run map
    Then the map recovers the recognized browser step, duration and screenshot
