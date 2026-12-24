# Project Overview

Use when you need the repo layout, the TUI/Core layer split, or which guide owns an area.
Gem Wallet CLI is an open-source, multi-chain cryptocurrency terminal wallet built with Rust. It uses the Gem Wallet Core libraries for wallet, chain, signing, provider, and backend functionality.

```
gemwallet-cli/
├── cli/       # Command line and frontend selection
├── session/   # Shared local wallet runtime
├── web/       # Browser server and interface
├── tui/       # Ratatui/crossterm terminal wallet application
├── core/      # Shared Rust blockchain engine and backend crates
├── docs/      # Architecture and subsystem contracts
├── skills/    # Repository development guidance
└── justfile   # Root task runner
```

The [product guide](../docs/development/README.md) maps the terminal pages. Balance queries can include staking positions. The [capability guide](../docs/development/FEATURES.md) separates CLI actions from optional services.

## Layers

The [launcher](../cli/src/main.rs) selects the terminal or browser. Both use the [wallet session](../session/src/) for workflows, encrypted archive handling and local state. The session uses Gemstone services and other Core crates through [Cargo path dependencies](../session/Cargo.toml). See the [architecture guide](../docs/development/ARCHITECTURE.md) for ownership details.

Read the repo root guide first, then load the relevant guide:

- [`core/AGENTS.md`](../core/AGENTS.md)
