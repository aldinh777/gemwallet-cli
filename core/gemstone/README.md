# Gemstone

[Gem Wallet CLI](../../README.md) uses this Rust library alongside individual Core crates. See [Cargo dependencies](../../session/Cargo.toml) and the [ownership map](../../docs/development/ARCHITECTURE.md).

The CLI creates a swap service in the [network adapter](../../session/src/network.rs) and uses Gemstone’s keystore and signing APIs in its [wallet service](../../session/src/wallet_service.rs). Other [services](src/services/) are available to library consumers. Check [feature coverage](../../docs/development/FEATURES.md) before describing one as a terminal action.

## Build

From the repository root, run `just core test gemstone` for library tests or `just check` to check the terminal consumer.
