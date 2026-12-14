# Select tests and keep the results

Run from the directory containing `.matato-testing/`. Review trusted suites offline before giving them a disposable target. Add `.matato-testing/results/` to the project's ignore rules.

```sh
matato-testing describe --suites
matato-testing describe --scenarios
matato-testing describe --all
```

The first command lists named suites only. The second includes scenarios from both catalogs. The third shows details, even for entries that bulk replay excludes. An exact catalog directory ID wins over a scenario ID. Otherwise the scenario ID must be unique.

## Choose a binding

| Target | Options after `matato-testing execute` |
| --- | --- |
| Running [pilot](getting-started.md), one scenario | `--id order.accepted --origin http://127.0.0.1:18765` |
| Existing interactive app | `--id bot-settings --origin http://127.0.0.1:18765` |
| Managed interactive fixture | `--id widget-crud --fixture widget-fixture` |
| Verified HTTP | `--id health-check --url http://127.0.0.1:18765` |
| Verified read-only browser | `--id ID --url ORIGIN --fixture FIXTURE` |
| Prepared local DevPod | `--id ID --local CONTAINER_ID` |

Use the actual IDs and approved target for your suite. Verified suites require the original binding and intact receipt. See the [selection rules](../skills/matato-testing/references/cli.md#execute).

Use `--all` instead of `--id ID` only after reviewing the whole catalog. Suites run sequentially in catalog ID order. Scenarios run in declaration order. Bulk replay excludes interactive suites and skips verified suites without required bindings. In normal host replay, a missing origin for direct HTTP stops the run before any suite starts.

For `--local`, follow the [DevPod setup](../skills/matato-testing/references/devpod.md). Use a dedicated trusted Linux container. Review `.matato-testing/local.sh` and any `local.files`. Stage only needed inputs. The script starts the app on loopback port 18765 and must stop its own processes even after partial startup. The container persists. Do not combine `--local` with other bindings or forward credentials.

## Preserve a CI verdict

With the pilot running, run this shell step from `examples/pilot`. It preserves a nonzero test exit code even if map generation fails. If the tests pass but the report fails, the step exits `3`.

```sh
status=0
matato-testing execute --id order-flow --origin http://127.0.0.1:18765 --verbose || status=$?
matato-testing report || { [ "$status" -ne 0 ] || exit 3; }
exit "$status"
```

Keep stdout for the summary and stderr for scenario progress. Exit `0` means pass for an actual run, `1` assertion failure, `2` blocked, and `3` invocation or runner error. Bare `execute` prints usage and succeeds without running tests.

Archive the current `.matato-testing/results/latest.json` and `run-map.html` before another run. Use a fresh project workspace per CI job. Even a partial run replaces the snapshot. If saving fails, rely on the terminal, not an earlier file. The map can show declarations without verdicts. It does not execute tests.

For browser runs, inspect the printed `runs/<run-id>/report.md` under the results directory. It links numbered PNGs. Masking is incomplete. Restrict artifact access, remove old folders when no longer needed, and use `--no-screenshots` to prevent capture. See [evidence limits](../skills/matato-testing/references/cli.md#browser-adapter).
