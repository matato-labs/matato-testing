# Test the Matato Testing CLI and UI

Use Linux, Node.js 24.15+ (24.x) or 26.x, npm and stable Rust. Run from the repository root.
These tests complement the Rust tests. They build and run the actual debug CLI.
No installed Matato binary, browser, API keys or external services are required.

```sh
npm ci
npm test                        # TypeScript, UI snapshots and Cucumber
npm run test:ui
npm run test:bdd -- --tags @api # or @mcp, @proxy
npm run test:bdd -- --name 'Identify a status mismatch'
```

## UI snapshots

Vitest compares CLI text, Pi notifications and rendered run-map markup, not pixels.
The jsdom tests exercise suite selection and the screenshot viewer. They simulate
native dialog methods. Run IDs, temporary paths and elapsed times are normalized.

After an intentional change, run `npm run test:ui -- -u`. Review the diff in
`tests/ui/__snapshots__` and commit the updated snapshots with the change.
Do not update snapshots to resolve an unexplained failure.

## Add a behavior

Add a scenario to a tagged feature in `tests/bdd/{api,mcp,proxy}` or add a new
`.feature` file with the relevant tag. For example:

```gherkin
@api
Feature: Read an order
  Scenario: Find an existing order
    Given the target returns 200 with JSON
      """
      {"state":"paid"}
      """
    When I replay GET "/orders/1" expecting JSON "/state" to equal "paid"
    Then the run verdict is pass
    And the target receives GET "/orders/1"
```

Each scenario gets a temporary catalog and a loopback server on a random port.
Repeat the response step to queue replies in request order. The JSON check
expects HTTP 200 and compares a string at a JSON Pointer. For other requests,
use `When I replay these HTTP steps` with a JSON array of
[HTTP steps](../skills/matato-testing/references/http-suites.md).
Request assertions inspect the last request. Verdict checks compare both the
process exit code and saved results. A negative case can expect `fail` or `blocked`.

The MCP example checks JSON-RPC initialization over HTTP against a fixture,
not a full MCP server or stdio transport. The proxy example checks that direct
HTTP replay ignores proxy environment variables, not a standalone proxy product.

Reuse `tests/bdd/replay.steps.ts` or add a `*.steps.ts` file under `tests/bdd`.
Cucumber discovers both features and steps through `cucumber.mjs`.
Node runs TypeScript directly. Use erasable syntax and explicit `.ts` imports.
