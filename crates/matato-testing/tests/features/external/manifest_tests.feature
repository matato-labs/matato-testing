@interactive_browser @cli
Feature: Interactive browser manifests

  Scenario Outline: Describe the <kind> widget suite without a target
    Given the <kind> widget suite
    When I run the widget CLI with describe --id widget-crud
    Then the widget description includes "<text>" without running the suite

    Examples:
      | kind     | text                       |
      | managed  | Create, update, and delete |
      | existing | fresh_context              |

  Scenario Outline: Validate <kind> widget bindings for <args>
    Given the <kind> widget suite
    When I run the widget CLI with <args>
    Then the widget CLI exits with <code> and reports "<message>"

    Examples:
      | kind         | args                                                                                       | code | message                               |
      | managed      | execute --id widget-crud                                                                   | 2    | required binding missing              |
      | managed      | execute --id widget-crud --origin http://localhost:8000                                    | 3    | binding is invalid or does not match  |
      | managed      | execute --id widget-crud --fixture widget-fixture --origin http://localhost:8000           | 3    | binding is invalid or does not match  |
      | scripted     | describe --id widget-crud                                                                  | 3    | invalid interactive browser manifest  |
      | scripted     | execute --id widget-crud --fixture widget-fixture                                          | 2    | invalid or unsupported suite manifest |
      | existing     | execute --verbose --all --origin http://localhost:8000                                     | 2    | requires explicit selection           |
      | existing     | execute --verbose --id widget-crud                                                         | 2    | requires --origin                     |
      | existing     | execute --verbose --id widget-crud --fixture widget-fixture --origin http://localhost:8000 | 3    | binding is invalid or does not match  |
      | existing     | execute --verbose --id widget-crud --origin http://localhost:8000                          | 2    | platform unavailable                  |
      | saved-origin | describe --id widget-crud                                                                  | 3    | invalid interactive browser manifest  |
      | saved-origin | execute --verbose --id widget-crud --origin http://localhost:8000                          | 2    | invalid or unsupported suite manifest |

  Scenario Outline: Conceal rejected existing app origin <origin>
    Given the existing widget suite
    When I run the widget CLI with execute --verbose --id widget-crud --origin <origin>
    Then the widget CLI exits with 2 and reports "binding is invalid or does not match"
    And the widget CLI conceals <origin>

    Examples:
      | origin                                   |
      | https://user:pass@matato.example.invalid |
      | https://matato.example.invalid/settings  |
      | http://matato.example.invalid            |

  Scenario: Bulk selection excludes an existing app with a saved origin
    Given the saved-origin widget suite
    When I run the widget CLI with execute --verbose --all --origin http://localhost:8000
    Then the widget CLI exits with 2 and reports "no eligible suites"
    And the widget suite is excluded from bulk execution

  Scenario Outline: Validate directory path <path>
    Given a widget directory suite navigating to <path>
    When I run the widget CLI with describe --id widget-crud
    Then the widget CLI exits with <code> and reports "<message>"

    Examples:
      | path         | code | message                              |
      | /matato/     | 0    | fresh_context                        |
      | //           | 3    | invalid interactive browser manifest |
      | //host/      | 3    | invalid interactive browser manifest |
      | /a//         | 3    | invalid interactive browser manifest |
      | /a//b/       | 3    | invalid interactive browser manifest |
      | /./          | 3    | invalid interactive browser manifest |
      | /a/../       | 3    | invalid interactive browser manifest |
      | /%2e%2e/     | 3    | invalid interactive browser manifest |
      | relative/    | 3    | invalid interactive browser manifest |
      | /a\\b/       | 3    | invalid interactive browser manifest |
      | /a/#fragment | 3    | invalid interactive browser manifest |
      | /a/?x=1&x=2  | 3    | invalid interactive browser manifest |
