# Project Structure

Core is the Rust workspace consumed by the terminal wallet.

| Area                                                         | Path                                                                                                           |
| ------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------- |
| Wire and domain models                                       | [primitives](../crates/primitives)                                                                             |
| Wallet services, request orchestration, and signing dispatch | [gemstone](../gemstone)                                                                                        |
| Chain APIs, signing, and transaction models                  | `crates/gem_*`                                                                                                 |
| Wallet encryption and key derivation                         | [gem_keystore](../crates/gem_keystore), [gem_derivation](../crates/gem_derivation)                             |
| RPC clients and transport                                    | [gem_client](../crates/gem_client), [gem_jsonrpc](../crates/gem_jsonrpc), [gem_reqwest](../crates/gem_reqwest) |
| Swap and payment protocols                                   | [swapper](../crates/swapper), [payment](../crates/payment)                                                     |
| Network availability and gas benchmarks                      | [nodecheck](../bin/nodecheck), [gas-bench](../bin/gas-bench)                                                   |

## Blockchain Support

See [the network directory](../../docs/CHAINS.md) for CLI identifiers, formats and supported actions.

Use [family crate boundaries](new-chain-checklist.md) for Bitcoin, Cosmos and EVM. Most independent networks use `gem_<chain>`. Exceptions include `gem_icp` for Internet Computer and `gem_polkadot` for Polkadot, Kusama and Bittensor.

**EVM indexers** (`alchemy`, `ankr`, `blockscout`): address history and token balance providers composed only by `chain_providers`
