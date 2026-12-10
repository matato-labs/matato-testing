---
name: behavior-map
description: Generate an offline HTML workflow graph from MatatoTesting suites and their saved execution results.
disable-model-invocation: true
---

# Suite run map

Run `matato-testing report` from the requested project directory. Return the printed path to `.matato-testing/results/run-map.html`. The command does not execute tests, contact services, or require Git or Node.js.

The report reads both suite catalogs and the current `latest.json`, if present. It shows declared steps and recorded verdicts separately. If saving the last run failed, do not claim the saved result describes that run. Generate the report again after a new run to refresh the same HTML file.
