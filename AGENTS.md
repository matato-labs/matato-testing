# Testing

Use cucumber-rs for all behavior, including failure paths, concurrency and CLI contracts. Add a scenario under `crates/matato-testing/tests/features/lib/` for private logic or `features/external/` for public APIs and CLI replay. Register private steps through the library harness and integration steps through `tests/bdd.rs`. Put isolated fixtures in the scenario World, exercise the behavior with When and check observable results with Then. Use Scenario Outlines for repeated inputs.

Run from the repository root after `cargo fetch --locked`.

```sh
cargo test --workspace --locked --offline
cargo test --workspace --no-default-features --locked --offline
cargo test --locked --offline --test bdd -- --tags @cli
```

Tag platform-specific examples with `@linux`, `@unix` or `@browser` as appropriate. For provisioned browser scenarios follow the README. Run `MATATO_TEST_LIVE=devpod cargo test --locked --offline --test bdd -- --tags @live_devpod` only with a dedicated running DevPod selected by `MATATO_TEST_CONTAINER_ID`.

Only comparisons against reviewed, checked-in snapshot files may use a standalone snapshot harness. There is currently no separate snapshot target. To add one, declare it in Cargo.toml, run it with `cargo test --locked --test snapshots`, and review the full baseline diff. Generated reports and screenshots are replay evidence. Verify their behavior in Cucumber using synthetic fixtures.
