@archive @linux
Feature: Transfer only selected project files and private run evidence

  Scenario: A CRLF manifest selects ./app but not host notes
    Given a project with a deployment script, a suite and one requested binary
    When I package the project
    Then only the deployment script, suite and binary are packaged privately

  Scenario Outline: Reject unsafe upload inputs
    Given a project with a deployment script, a suite and one requested binary
    And the upload includes "<input>"
    When I package the project
    Then packaging fails

    Examples:
      | input                   |
      | a private suite file    |
      | .matato-testing/results |
      | linked/local.sh         |
      | ../app                  |
      | .                       |
      | a linked manifest       |

  Scenario: Recover a blocked run from the guest
    Given an empty evidence catalog
    When I import a blocked verdict with a runner error, report and screenshot
    Then the runner returns code 3 and stores the original files privately

  Scenario Outline: Reject the entire conflicting run
    Given a previous run and latest verdict
    When I import a new run with "<entry>"
    Then the import fails
    And no entry escapes and the previous evidence is unchanged

    Examples:
      | entry                   |
      | a parent path           |
      | a linked screenshot     |
      | a screenshot over 2 MiB |
      | a duplicate report      |
      | an existing report      |

  Scenario: Reject an oversized bundle before publication
    Given an empty evidence catalog
    When I import evidence with "a bundle over 24 MiB"
    Then the import fails
    And no latest verdict is published

  Scenario: Discard staged files after a verdict fails validation
    Given an empty evidence catalog
    When I import evidence with "an invalid verdict"
    Then the import fails
    And no latest verdict is published
    And the results directory is empty

  Scenario: Never follow a results directory link
    Given an empty evidence catalog
    When I import evidence with "a linked results directory"
    Then the import fails
    And the linked directory stays empty
