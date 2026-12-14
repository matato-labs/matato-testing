@proxy
Feature: Direct HTTP replay
  Scenario: Send the request to the bound origin despite proxy variables
    Given an HTTP proxy is configured
    And the target returns 200 with JSON
      """
      {"ready":true}
      """
    When I replay GET "/health" expecting 200
    Then the run verdict is pass
    And the target receives GET "/health"
    And the proxy receives no requests
