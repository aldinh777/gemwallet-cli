# Development Commands

All commands use the `just` task runner. Run from `core/` unless specified. From the repository root use `just core <recipe>` for Core commands. The [root recipes](../../skills/development-commands.md) build and test the terminal by default.

## Build

```sh
just build                      # Build the workspace
just clean                      # Clean workspace build artifacts
```

First-time machine setup, including the optional mbx build cache, is in [Setup](setup.md).

## Test

```sh
just test                       # Run workspace unit tests
just test <CRATE>               # Run unit tests for a specific crate
just test <CRATE> <FILTER>      # Run matching unit tests in one crate
just test "" <FILTER>           # Run matching workspace unit tests
just build-integration-tests   # Compile library and binary tests with integration features
just test-ci                    # CI: run workspace unit tests from the build-integration-tests build
just test-integration           # Run integration tests only
cargo test --test integration_test --package <CRATE> --features <FEATURE>  # Manual integration test
just fuzz [SECONDS]             # Fuzz every target in fuzz/ in parallel (default 600s); crash inputs land in fuzz/artifacts/<target>/
```

`just test <CRATE>` includes `--lib` and requires a library target. For a binary-only package, use `cargo test --locked -p <CRATE> --bins`.

Cargo accepts one positional test-name filter per run, e.g. `just test gemstone services::assets`. Check selected counts. Crate runs skip `integration_tests`. Workspace runs unify features. Rerun closing checks individually after lock contention or unclear parallel results.

CI uses `just build-integration-tests` to compile library and binary tests with chain and swapper features, then `just test-ci` to reuse that build and skip `integration_tests` by name. `just test-integration` runs the live suites serially. Swap integration tests belong in `swapper`.

## Code Quality

```sh
just format                     # Format all code
just lint                       # Run clippy with warnings as errors and the extra lints in `clippy_lints`
just fix                        # Auto-fix clippy issues
just unused                     # Check unused dependencies with Cargo
```

Before committing or pushing Core changes, run `just lint`, the same command as Core CI. It enables `redundant_clone`, `implicit_clone` and `redundant_closure_for_method_calls` in addition to treating warnings as errors, and runs clippy a second time in release, where testkits do not exist, so production code that calls a mock fails. Per-crate clippy checks provide focused feature coverage and do not replace this closing check.

Many chain crates have empty default features. For example, `gem_bitcoin` gates signing behind `signer` and `gem_keystore` gates migration behind `v3`. Enable required workspace features through a self-dependency under `[dev-dependencies]`, e.g. `gem_bitcoin = { path = ".", features = ["rpc", "signer"] }`. Crate tests then cover gated modules without integration features. Library-only clippy skips dev-dependencies. Select the changed path explicitly, e.g. `cargo clippy -p gem_bitcoin --features signer --all-targets -- -D warnings`.

Keep reqwest transports (`ReqwestClient`, `ReqwestGrpcTransport`, `NativeProvider`) in `gem_reqwest` for TUI, tools and tests. Normal reqwest dependencies in `gem_client`, `gem_jsonrpc`, chain crates or `swapper` force TLS builds across the app path. CI enables even optional integration dependencies. Chain crates and `swapper` use `gem_reqwest` under `[dev-dependencies]` and construct live clients under `#[cfg(test)]`.

## Dependency Hygiene

With Rust 1.100 or newer, `just unused` checks all workspace targets and features using Cargo's built-in unused-dependency warnings. Before removing a reported dependency, check target-specific uses, feature activation, and procedural macros. Cargo does not check unused dev-dependencies; use `cargo machete` as a supplementary audit when needed.

The Core Cargo configuration sets a seven-day minimum publish age for registry dependency resolution. Existing locked versions remain usable, so use `--locked` for verification. This cooldown does not apply to `cargo install` or registry entries without publication timestamps. For an intentionally reviewed urgent update, override only that command with `CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow cargo update -p <crate> --precise <version>`.

## Cargo.lock Conflicts

Resolve `Cargo.lock` merge or rebase conflicts by taking the union of the two committed versions, never by letting Cargo regenerate the file: a fresh resolve moves unrelated crates to whatever the local registry cache offers, and that can differ from crates.io and break CI. Validate the result with `cargo metadata --offline --locked`, and run the follow-up checks with `--locked` so Cargo cannot rewrite the lock silently.
