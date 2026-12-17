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

Individual `gem_*` crates for each blockchain with unified RPC client patterns:

- **Bitcoin family** (`gem_bitcoin` family crate plus `gem_zcash`): Bitcoin, Bitcoin BLAKE2b, Bitcoin Cash, Litecoin, Dogecoin, Dash, Zcash
- **EVM chains** (`gem_evm` family crate plus `gem_optimism`, `gem_mantle`, `gem_bsc`, `everstake`, `gem_monad`, `gem_tempo`): Ethereum, Polygon, Arbitrum, Optimism, Base, Mantle, zkSync, Linea, BSC, Monad, Tempo, and the other chains in `ChainConfig`; see [New Chain Checklist](new-chain-checklist.md) for the crate boundary
- **EVM indexers** (`alchemy`, `ankr`, `blockscout`): address history and token balance providers composed only by `chain_providers`
- **Alternative L1s**: Solana (`gem_solana`), Sui (`gem_sui`), TON (`gem_ton`), Aptos (`gem_aptos`), NEAR (`gem_near`), Stellar (`gem_stellar`), Algorand (`gem_algorand`), Tron (`gem_tron`), XRP (`gem_xrp`), Cardano (`gem_cardano`), Polkadot, Kusama and Bittensor (`gem_polkadot`), Kaspa (`gem_kaspa`), Internet Computer (`gem_icp`), Monero (`gem_monero`), Starknet (`gem_starknet`)
- **Cosmos ecosystem** (`gem_cosmos`): Cosmos Hub, Osmosis, Celestia, Injective, THORChain, Axelar
