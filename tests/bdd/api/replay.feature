@api
Feature: API response assertions
  Scenario Outline: Check a JSON value, not just the HTTP status
    Given the target returns 200 with JSON
      """
      {"state":"<state>"}
      """
    When I replay GET "/jobs/1" expecting JSON "/state" to equal "done"
    Then the run verdict is <verdict>
    And the target receives GET "/jobs/1"

    Examples:
      | state   | verdict |
      | done    | pass    |
      | pending | fail    |

  Scenario: Identify a status mismatch
    Given the target returns 404 with JSON
      """
      {"error":"not found"}
      """
    When I replay GET "/orders/1" expecting 200
    Then the run verdict is fail
    And the failing step is read
