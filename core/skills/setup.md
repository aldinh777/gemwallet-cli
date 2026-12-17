# Setup

Install the workspace Rust toolchain with `just install-rust` from `core/` or `just install` from the repository root.

## Build Cache

Local builds can optionally use [mbx](https://mr-boxington.jdx.dev/installation) through its Cargo shim. Compiled artifacts are shared across checkouts, while mbx manages per-workspace target directories and automatically prunes build storage. CI continues to use sccache.

```sh
cargo +stable install mbx --locked
mbx setup
mbx doctor
mbx stats
```

After setup, open a new shell and verify that `command -v cargo` resolves to the mbx shim before the rustup Cargo executable. Check the shell used by the agent as well as the terminal: zsh, bash, and fish can have different startup configuration. Codex and Claude should keep using plain Cargo commands through that shim; `mbx check` is an explicit alternative when shell activation is unavailable.

- Remove stale local kache or sccache `build.rustc-wrapper` settings and `RUSTC_WRAPPER` overrides when migrating to mbx. Preserve CI's explicit sccache configuration.
- A worktree's `target` symlink into the mbx cache is expected. The link can remain after mbx prunes its destination; do not replace it with a shared manually configured `CARGO_TARGET_DIR`.
- Inspect configuration with `mbx settings ls` and storage with `mbx stats`. Set a combined budget with `mbx settings set gc.max_total_size 40GiB`; inspect proposed cleanup with `mbx gc --dry-run` before requesting manual collection.
- After upgrading Cargo, verify a cold build, a warm build, and cache reuse in a second checkout. Build scripts and tooling must consume Cargo's reported output paths rather than assume the layout of intermediate artifacts.

The local/CI split is documented in [Architecture](../../docs/development/ARCHITECTURE.md#rust-build-cache).
