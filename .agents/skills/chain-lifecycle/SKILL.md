---
name: chain-lifecycle
description: Efficient workflow for adding, updating RPC nodes or pricing, and removing blockchain networks across Core and TUI in gemwallet-cli. Use when onboarding EVM, Cosmos, UTXO, or new ChainType networks, replacing failing default RPC endpoints, or deprecating chains.
---

# Chain Lifecycle

Use when adding a network, changing default RPC nodes or price feeds, or removing chain support in this Core + TUI repository. Follow the Core boundary rules in [New Chain Checklist](../../../core/skills/new-chain-checklist.md) and deprecation rules in [Release Process](../../../skills/release-process.md#removing-or-disabling-support).

## Preflight (Do Before Editing)

1. **Disambiguate variants first.** When a chain has multiple address/key formats or execution environments (e.g., EVM vs Cosmos, Argent vs Braavos, Rosetta vs direct canister call), resolve derivation path (`m/44'/...`), address format, signing scheme, and token support in one question before writing code.
2. **Verify endpoints and market IDs live.** Probe candidate RPC/REST nodes (`chain_id`, status, balance, history query params, broadcast payload, fee rates) and market price APIs (`coingecko`, or alternative exchanges when unlisted) before hardcoding defaults in Core or YAML.
3. **Isolate custom `ChainType` work.** Batch only uniform family additions (standard EVM or Cosmos chains). Implement and test novel architectures (`ChainType` with custom crypto, ABI, or wire protocols) one network at a time to keep build/test iterations small.

## Fast-Path File Map

Skip repository-wide `rg` sweeps by updating these exact layers in dependency order:

### 1. Family Chains (Existing `ChainType`: EVM, Cosmos, Bitcoin-like)

- **Primitives**: `core/crates/primitives/src/` (`chain.rs`, `chain_evm.rs` or `chain_cosmos.rs`, `asset.rs`, `chain_config.rs`, `node_config.rs`)
- **Family helpers**: `core/crates/gem_evm/src/` (`multicall3.rs`, `rpc/indexer/mod.rs`)
- **Derivation & tokens**: `core/crates/gem_derivation/src/` (`mnemonic/scheme.rs`, `private_key/path.rs`, `private_key/address.rs`), `core/crates/chain_primitives/src/token_id.rs`
- **Explorers & pricing**: `core/crates/block_explorers/src/lib.rs`, `core/crates/coingecko/src/mapper.rs`, `core/crates/dexscreener/src/mapper.rs`, `core/crates/prices/src/providers/pyth/mapper.rs`
- **Settings & factories**: `core/crates/settings/src/lib.rs`, `core/Settings.yaml`, `core/apps/dynode/chains.yml`, `core/crates/chain_providers/src/lib.rs`, `core/crates/node_probes/src/lib.rs`, `core/gemstone/src/gateway/chain_factory.rs`

### 2. Custom Architectures (New `ChainType` + `gem_<chain>`)

Create `core/crates/gem_<chain>/` (`default = []`, `rpc`, `signer`, plus both under `[dev-dependencies]`), apply Section 1 above, and update these exhaustive `ChainType` dispatch points:

- **Feature hygiene**: Keep crates required by `address.rs` non-optional (`gem_derivation` pulls `gem_<chain>` with `default-features = false`). Place constants/models shared by `signer` and `rpc` under `#[cfg(any(feature = "rpc", feature = "signer"))]`.
- **Primitives**: `chain_type.rs`, `chain_transaction_timeout.rs`, `asset_id.rs`, `address_formatter.rs`, `wallet_connect_namespace.rs`, `testkit/chain_type_mock.rs` (must return `Some(token_id)` whenever `default_asset_type` is `Some(_)`, or `gemstone` factory tests fail). Extend `transaction_load_metadata.rs` or `gem_client` `ContentType` if signing requires non-JSON bodies or custom metadata.
- **Routing & apps**: `chain_providers/src/broadcast_providers.rs`, `gem_wallet_connect/src/session/mod.rs`, `swapper/src/{fees/referral.rs,fees/reserve.rs,mayan/provider.rs}`, `gemstone/src/{address.rs,signer/chain.rs,config/chain.rs,services/confirm/rules.rs}`, `core/apps/dynode/src/metrics/traffic.rs`.

### 3. TUI (`tui/`)

`Chain::all()` populates UI lists dynamically through `gemstone`, `chain_providers`, `coingecko`, and `gem_derivation`. Still inspect:

- `tui/src/ui.rs`: Confirm panel widths (such as `render_nodes`) fit long `"Network Name (chain_id)"` labels cleanly in `TestBackend`.
- `session/src/wallet_service.rs` & `session/src/network.rs`: Add derivation, address validation, default node, explorer, and CoinGecko ID assertions.

## Updating Default RPC Nodes or Price Feeds

1. Update `core/crates/primitives/src/node_config.rs`, `core/Settings.yaml`, and `core/apps/dynode/chains.yml` together.
2. Update `session/src/network.rs` (`seed_default_public_nodes`) with the retired URL so existing user stores migrate off broken/rate-limited defaults while preserving custom endpoints.

## Removing or Disabling Support

Follow [Release Process](../../../skills/release-process.md#removing-or-disabling-support) for persistence migrations, and clean up `derivation_expectations.json`, `node_probes`, `Settings.yaml`, `dynode`, and `session/src/network.rs` node migrations so no stale probe or URL remains.

## Documentation

Check [network IDs, formats and defaults](../../../docs/CHAINS.md) against the actual setup form, derivation and signer code. Update [CLI provider coverage](../../../docs/development/FEATURES.md) and the [fork comparison](../../../docs/FORK.md) when applicable. Verify terminal actions separately from Core service support.

## Closing Verification Order

Update `core/crates/gem_derivation/testdata/derivation_expectations.json` before running tests (one entry per `Chain::all()`). Then run in order to avoid redundant rebuilds:

1. Targeted unit & derivation checks (`gem_<chain> --all-features`, `primitives`, `gem_derivation`, `node_probes`, `block_explorers`, `coingecko`, `gemstone`).
2. `cargo check --manifest-path core/Cargo.toml --workspace` (catches `dynode` and remaining binary/app match arms).
3. `cargo test --manifest-path tui/Cargo.toml`, plus `cargo fmt --check` and `cargo clippy --no-deps -- -D warnings` on touched crates (see [Quality Checks](../../../skills/quality-checks.md)).
