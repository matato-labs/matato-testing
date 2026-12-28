@devpod @linux
Feature: Local replay

  Scenario: Local replay refuses unsafe or incomplete inspection before reserving
    Given an empty temporary project directory
    Then local replay refuses unsafe or incomplete inspection before reserving

  Scenario: Interrupted local run imports the committed report and stops the guest
    Given an empty temporary project directory
    Then interrupted local run imports the committed report and stops the guest

  @live_devpod
  Scenario: Local replay imports the selected containers verdict and screenshots
    Given an empty temporary project directory
    Then local replay imports the selected containers verdict and screenshots
