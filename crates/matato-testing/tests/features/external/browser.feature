@browser_manifest
Feature: Browser manifest validation

  Scenario Outline: Resolve the shop binding for <url> with fixture <fixture>
    Given a shop manifest on the reviewed origin
    When I bind the shop to <url> with fixture <fixture>
    Then the shop binding result is <result>

    Examples:
      | url                       | fixture    | result   |
      | http://127.0.0.1:19435/   | empty-shop | accepted |
      | http://127.0.0.1:19436    | empty-shop | mismatch |
      | https://127.0.0.1:19435   | empty-shop | mismatch |
      | http://127.0.0.1:19435/./ | empty-shop | mismatch |
      | http://@127.0.0.1:19435   | empty-shop | mismatch |
      | http://127.0.0.1:19435/?  | empty-shop | mismatch |
      | http://127.0.0.1:19435    | used-shop  | mismatch |
      | http://127.0.0.1:19435    | absent     | missing  |

  Scenario Outline: Browser manifest rejects <reason>
    Given a shop manifest on the reviewed origin
    When I parse the shop with steps <steps>
    Then the shop manifest is invalid

    Examples:
      | reason               | steps |
      | a network path       | [{"id":"x","action":"navigate","path":"//127.0.0.1:7"}] |
      | a backslash          | [{"id":"x","action":"navigate","path":"/\\\\127.0.0.1:7"}] |
      | zero timeout         | [{"id":"x","action":"navigate","path":"/","timeout_ms":0}] |
      | excessive timeout    | [{"id":"x","action":"navigate","path":"/","timeout_ms":300001}] |
      | an extra field       | [{"id":"x","action":"navigate","path":"/","script":"ignored?"}] |
      | evaluation           | [{"id":"x","action":"evaluate","script":"unsupported"}] |
      | an unsupported click | [{"id":"x","action":"click","selector":{"role":"button","name":"Order"}}] |
      | a mixed selector     | [{"id":"x","action":"assert_visible","selector":{"role":"button","name":"Order","test_id":"x"}}] |
      | duplicate step IDs   | [{"id":"x","action":"assert_url","path":"/"},{"id":"x","action":"assert_url","path":"/"}] |

  @linux @browser
  Scenario: Missing local provision blocks without a fixture probe
    Given a dedicated loopback endpoint for replay
    When I replay the shop without local browser provisioning
    Then the replay is blocked without probing the fixture
