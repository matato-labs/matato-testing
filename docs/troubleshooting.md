# Troubleshoot a replay

Keep the terminal output and exit code. Check the [run options](running-tests.md) and inspect the manifest offline before changing anything. Do not repeat a write to diagnose a failure.

## No tests ran

Bare `execute` displays usage. Run `matato-testing describe --scenarios` from the project directory. If a scenario is missing, check both catalog paths and confirm the manifest ID matches its directory. If several suites use one scenario ID, review the named suite before selecting it. Selecting the suite can run more than one scenario.

For a bulk exclusion, check whether the suite needs an explicit ID or verified binding. A direct HTTP origin must not include an API prefix. For the pilot, if port 18765 is busy, start `cargo run --locked --manifest-path examples/pilot/Cargo.toml -- 18766` from the repository root. Use the printed port in `--origin`. Never test an unknown listener.

## An assertion failed (1)

Find the first mismatch in the summary. Compare the expected status and body with the app contract. For the pilot, check whether the process started with `PILOT_ASSERTION_FAILURE=1`. For events, check subscription order and the captured ID. For `expect_body`, check extra keys and array order. Do not widen a check to hide a mismatch.

## Replay was blocked (2)

Check setup, preconditions, and cleanup before blaming the app. A failed bearer login can block the suite before the first step. Check that the selected environment variable exists without printing its value. Confirm the login origin and token pointer. Tokens do not refresh on `401`.

For browser setup, check the [pinned tools](browser-replay.md). On Linux, `unshare --user --map-current-user --net true` should exit successfully for interactive replay. If denied, use a compatible worker. Do not disable the browser sandbox.

After unsafe teardown, stop. Ask the operator to verify that the fixture and browser are gone. Do not remove a `.interactive-active` marker or switch policies to bypass it. If a DevPod run lost ownership or cleanup failed, recreate the dedicated container before reuse.

## The runner reported an error (3) or evidence looks old

Check command syntax, deployment or import errors, and access to the results directory. Exit `3` gives no test verdict. An old `latest.json` can survive a failed save. Do not publish it as the new result. Run `matato-testing report` to refresh the map only from available data.

Missing screenshots do not prove a step failed. Check `--no-screenshots`, skipped steps, safe capture paths, and the 2 MiB per-image and 16 MiB per-run limits. See the [report reference](../skills/matato-testing/references/cli.md#reports).
