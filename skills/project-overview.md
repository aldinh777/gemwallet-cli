# Project Overview

Use when you need the repo layout, the TUI/Core layer split, or which guide owns an area.
Gem Wallet CLI is an open-source, multi-chain cryptocurrency terminal wallet built with Rust. It uses the Gem Wallet Core libraries for wallet, chain, signing, provider, and backend functionality.

```
gemwallet-cli/
├── tui/       # Ratatui/crossterm terminal wallet application
├── core/      # Shared Rust blockchain engine and backend crates
├── docs/      # Architecture and subsystem contracts
├── skills/    # Repository development guidance
└── justfile   # Root task runner
```

The TUI covers Core-owned product domains such as chains, assets, wallets, transactions, staking, and swaps.

## Layers

| Layer | TUI | Shared |
|-------|-----|--------|
| UI | Ratatui + Crossterm | — |
| State | TUI Rust modules | Core domain services |
| Keystore | Gem keystore crates | Rust `core/` |
| Blockchain | Core providers and signers | Rust `core/` |

Domain decisions live in Core-owned Gemstone services; the TUI adapts their records for terminal UI state. The reference is [docs/ARCHITECTURE.md](../docs/ARCHITECTURE.md); the migration backlog is [docs/TODO.md](../docs/TODO.md).

Read the repo root guide first, then load the relevant guide:

- [`core/AGENTS.md`](../core/AGENTS.md)
