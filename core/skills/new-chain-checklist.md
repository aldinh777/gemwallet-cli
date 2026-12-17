# New Chain Checklist

How to add a chain to Core without spreading it through shared code. A chain owns its behavior behind one boundary, even when it reuses a family's plumbing. This file covers adding a chain in Core; removing or disabling one follows [Release Process](../../skills/release-process.md) § Removing or Disabling Support.

## Boundary Rule

- Chain-specific behavior lives in `crates/gem_<chain>`: provider overrides, signing, fee logic, RPC mapping fixups, testkit mocks, testdata fixtures. `gem_tempo` is the reference for an EVM-family chain that diverges, `gem_zcash` for a Bitcoin-family one.
- Family crates (`gem_evm`, `gem_bitcoin`, `gem_cosmos`) stay chain-agnostic. When a new chain needs a family building block, export it as `pub` and compose it in the chain crate. Never add a `match chain` arm for the new chain inside the family crate.
- A family member keeps the family `ChainType`. Do not add a `ChainType` per chain; see [Architecture Decisions](../../docs/development/ARCHITECTURE.md#chain-families-remain-families). Family-wide behavior follows from `ChainType`; per-chain divergence belongs in `ChainConfig` or the chain crate.
- Dispatch happens once, at the factories: `chain_providers::build_provider` (`crates/chain_providers/src/lib.rs`), `gemstone::gateway::chain_factory`, and `gemstone::signer::chain`. Inside the `ChainType::Ethereum` arm the provider diverges through `TempoProvider::new_or_else(client, fallback)` and per-`EVMChain` staking or gas clients; the signer diverges through `Chain::Tempo => TempoSigner`. Everything downstream is virtual through `ChainTraits` and `ChainSigner`.
- EVM seams to implement instead of forking `gem_evm`: `EvmFeeCalculator` and `EvmStakingClient` (`gem_evm/src/rpc/chain_provider.rs`) injected via `EthereumProvider::new_rpc_only_with_provider`.
- A chain whose transaction envelope differs implements `ChainSigner` itself and signs every path it supports in its own format, composing the `gem_evm` encoders. Overriding one path and inheriting the rest leaves the inherited paths on the family format, which drops fields such as a chosen fee token.
- A family member does not inherit every behavior. For a nonstandard EVM-like chain, inspect the transaction envelope and type, chain ID, fee asset and units, nonce, gas estimation, simulation, token semantics, status mapping, swap parsing, signing, and TUI integration explicitly before declaring support.
- Compare `Chain::<Chain>` directly only where behavior is truly per-chain (a swap provider's gas limit for one deployment), never as a substitute for a missing `ChainType` or `ChainConfig` field.

## Steps

1. **Primitives**: add the `Chain` variant, the `ChainConfig` entry in `crates/primitives/src/chain_config.rs` (`chain_type`, `evm`/`stake` blocks, capability flags), default nodes in `node_config.rs`, explorer module, and asset constants. `is_swap_supported`, `is_nft_supported`, and similar flags are the only source of chain capabilities for downstream consumers.
2. **Crate**: create `crates/gem_<chain>` (picked up by the `crates/gem_*` workspace glob) with the family feature layout, mirroring `gem_tempo`: `rpc`, `signer`, `chain_integration_tests`, `default = []`, and the crate listed under its own `[dev-dependencies]` with `rpc` and `signer` so its tests compile the gated modules, next to `gem_reqwest` for the live clients. Put mocks and `TEST_` constants in `testkit.rs`.
3. **Wiring**: extend the provider and signer factory arms above.
4. **Equality gates**: every `chain_type() == ChainType::Ethereum` (or family) gate now includes the chain. Audit each one it newly satisfies, especially swap provider capability checks and asset lists, and confirm they still exclude it where the provider has no deployment.
5. **TUI**: verify the chain through its existing family routing and capability checks.
6. **Docs** Update the [network directory](../../docs/CHAINS.md) for account formats and eligibility. Update [provider coverage](../../docs/development/FEATURES.md) when the CLI gains a capability.
7. **External services** Check the actual provider and explorer endpoints used by the CLI. Report unverified services separately. Check Dynode configuration if the integration uses the proxy.

## Verification

- `just test gem_<chain>` and `cargo clippy -p gem_<chain> --all-features --all-targets -- -D warnings`; the crate's gated modules do not compile under default features.
- Live read paths (balances, fee rates, transaction load) as `chain_integration_tests` against mainnet with a funded `TEST_` address from the crate's testkit; signing as byte-exact vectors in unit tests.
- Run `just check` from the repository root and confirm the chain appears with the capabilities `ChainConfig` declares.
