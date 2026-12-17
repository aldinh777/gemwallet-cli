# Gem Wallet Core

This is the modified Rust workspace used by [Gem Wallet CLI](../README.md). See [fork attribution](../docs/FORK.md) and [security notes](../SECURITY.md).

## Layout

- [`crates/`](crates/): shared models, blockchain implementations, signing, swaps, storage, and provider integrations
- [`gemstone/`](gemstone/): shared blockchain library consumed by the TUI and available for other Rust integrations
- [`apps/dynode/`](apps/dynode/): blockchain RPC and provider proxy
- [`bin/`](bin/): command-line tools

See the [Core features and providers guide](../docs/development/FEATURES.md) for supported capabilities.

## Development

Run the following commands from `core/`. First-time prerequisites and build cache configuration are in [Setup](skills/setup.md).

```sh
just build
just test
just test primitives
just format
just lint
just audit
```

`just test <CRATE>` runs a specific crate's unit tests. `just audit` checks dependencies for known vulnerabilities and installs `cargo-audit` if needed. See [Development Commands](skills/development-commands.md) for integration tests and other recipes.

See the [Dynode guide](../docs/development/DYNODE.md) for running the RPC proxy.

## TUI Integration

The TUI consumes Core crates directly and uses Gemstone for shared Rust functionality. Follow the [root README](../README.md) to build and run the terminal application.

## License

Gem Wallet Core is licensed under the [MIT License](LICENSE).
