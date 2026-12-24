# Project Overview

Use for repository layout. See [architecture](../docs/development/ARCHITECTURE.md) for ownership, [product pages](../docs/development/README.md) for terminal workflows and [capabilities](../docs/development/FEATURES.md) for optional services and staking balances.

## Layers

The [launcher](../cli/src/main.rs) selects the terminal or browser. Both use the [wallet session](../session/src/) for workflows, encrypted archive handling and local state. The session uses Gemstone services and other Core crates through [Cargo path dependencies](../session/Cargo.toml).

See [Core](../core/AGENTS.md) for crate-specific guidance.
