@devpod @linux
Feature: Local replay

  Scenario Outline: Local replay rejects a container with <issue>
    Given an empty temporary project directory
    When local replay inspects a container with <issue>
    Then reservation is refused with "<reason>"

    Examples:
      | issue         | reason                     |
      | short-id      | matching full container ID |
      | wrong-id      | matching full container ID |
      | stopped       | running                    |
      | network       | --network=none             |
      | privileges    | privileged                 |
      | bind          | bind mounts                |
      | unknown-mount | Type                       |

  Scenario Outline: Interrupted local run with a <report> report and guest exit <exit>
    Given an empty temporary project directory
    When the host is interrupted after a <report> report and the guest exits with <exit>
    Then the host exits with <expected> and imports the report before releasing the guest

    Examples:
      | report  | exit | expected |
      | blocked | 143  | 2        |
      | error   | 143  | 3        |
      | blocked | 3    | 3        |

  @live_devpod
  Scenario Outline: Local replay imports the selected container verdict with screenshots <mode>
    Given an empty temporary project directory
    When the selected container renders <heading> with screenshots <mode>
    Then local replay exits with <code> and imports <verdict> with the selected evidence

    Examples:
      | heading    | mode     | code | verdict |
      | Synthetic  | enabled  | 0    | pass    |
      | Unexpected | disabled | 1    | fail    |
