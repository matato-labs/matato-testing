# Draft scenarios with Pi

Install the [CLI](getting-started.md) and Pi. Review the [package](../package.json) and [extension](../extensions/matato-testing.ts) before loading this checkout. From the project that owns the tests, run `pi -e /absolute/path/to/matato-testing`.

## Request an offline plan

```text
/matato-testing plan Check the pilot's declined checkout. Require status 422, verify the cart stays unpaid, and remove only the cart created by this scenario.
```

Give Pi the project path, intended target, initial state, and allowed changes. Ask it to check existing coverage first. The pilot already tests this case. For a new case, expect declarative JSON, an offline review command, and a separate replay command. Planning does not authorize requests, verification, deployment, or replay.

Review the JSON itself. Check paths, login destinations, repeat counts, expected state, and cleanup ownership. Browser descriptions omit inputs and expected values. Do not put credentials in the plan or manifest.

## Separate inspection from execution

For a browser walkthrough, get separate approval for the target, writes, and cleanup. Require network isolation to the approved origins. Otherwise use selectors from source and mark the draft as unverified. A walkthrough does not prove that the runner can replay the suite.

Only request [execution](running-tests.md) after review. Specify one ID and binding unless you intend a bulk run. The agent must not edit operator policy, retry, weaken assertions, or change the app to force a pass. Ask for the terminal verdict, current result path, and any remaining changes. See the [planning and execution rules](../skills/matato-testing/SKILL.md) and [offline map skill](../skills/behavior-map/SKILL.md).
