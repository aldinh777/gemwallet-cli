# Gem Wallet TUI

Gem Wallet TUI is an open-source, self-custodial, multi-chain cryptocurrency wallet terminal interface built in pure Rust on top of Gem Wallet's shared [core/](core) engine.

## Features

- Self-custodial multi-chain wallet powered by `gem_keystore`, `gem_derivation`, `signer`, and `gemstone`
- Passphrase-encrypted local v4 keystore (`argon2id` + `aes-256-gcm`) with `zeroize` memory hygiene
- Interactive terminal UI built with `ratatui` + `crossterm`
- Multi-chain portfolio balances, receive addresses, and terminal QR codes
- Full send flow: recipient validation, fee estimation, confirmation review, signing, and broadcast
- Transaction history with block explorer URLs and configurable per-chain RPC nodes

## Repository

- `core/apps/tui/`: Pure Rust interactive TUI wallet application (`gemwallet-tui`)
- `core/gemstone/` and `core/crates/`: Shared Rust blockchain engine, keystore, derivation, signers, RPC providers, and explorers

## Getting Started

Build and run the TUI wallet:

```bash
just build
just run
```

Or directly with Cargo from `core/`:

```bash
cd core
cargo run -p gemwallet-tui
```

## Developer Shortcuts

```bash
just build
just run
just test
just test-core
just lint
just format
```

## License

Gem Wallet is open-sourced software licensed under the [GPL-3.0](LICENSE).
