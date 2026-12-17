# Quality Checks

Confirm the checkout and command directory before running checks. Use a test filter that selects the changed path and verify the selected test count.

## Closing Matrix

| Change | Checks |
|---|---|
| TUI Rust | `just format`, `just test`, `just lint` |
| Core Rust | `just core format`, `just core test <CRATE>`, `cargo clippy --manifest-path core/Cargo.toml -p <CRATE> --all-features -- -D warnings`, `just lint-core` |
| Core API used by TUI | Core checks and `just check` |
| Dependency or source boundaries | `python3 scripts/check-boundaries.py` |
| Documentation | Run `just sync-docs` after changing [shared navigation](../docs/_nav.md), then `just check-docs` and `git diff --check`. Verify links in any modified nested Core or hidden guides separately. |

Core feature flags and integration test commands are documented in [Core Development Commands](../core/skills/development-commands.md). Run live tests only for changes that need provider or chain validation. Report compilation, deterministic tests, and live results separately.

## Proof of Done

Exercise the changed path through its normal entry point. For a visible TUI change, use a terminal capture with test data. For a logic change, run the tests that pin its behavior. Keep secrets out of captures and fixtures.
