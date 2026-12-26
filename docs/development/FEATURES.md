# Core features and providers

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · **Features** · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

Check [import formats](../CHAINS.md#import-formats) and [network eligibility](../CHAINS.md#feature-coverage) before querying providers.

## From the CLI to Core

| Task                         | Terminal behavior                                                                                      | Implementation                                                                                                                                                       |
| ---------------------------- | ------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Create or restore an account | Choose a phrase type, key format or watch-only address. Compare the derived address with the original. | [Wallet service](../../session/src/wallet_service.rs), [derivation](../../core/crates/gem_derivation/src), [key encodings](../../core/crates/signer/src/private_key) |
| Select a network             | Each network has an internal ID. EVM networks also have a numeric chain ID.                            | [Registry](../../core/crates/primitives/src/chain.rs), [configuration](../../core/crates/primitives/src/chain_config.rs)                                             |
| Refresh balances             | Query the configured node and providers for active accounts. Monero scans locally while unlocked.      | [Network adapter](../../session/src/network.rs), [chain providers](../../core/crates/chain_providers/src), [Monero](../../core/crates/gem_monero/src)                |
| Discover tokens              | Open Add Token and press `Ctrl+F` on an eligible network. Results can be partial.                      | [Discovery rules and provider limits](PORTFOLIO.md#networks-and-tokens)                                                                                              |
| Send                         | Review the amount, destination, network and fee before local signing.                                  | [Send and recovery](TRANSACTIONS.md#receive), [signer](../../core/crates/signer/src)                                                                                 |
| Swap                         | Pick assets and receiving wallet, request quotes and review the route.                                 | [Swap form](../../session/src/swap.rs), [review and submission](../../session/src/network/swap.rs), [Core providers](../../core/crates/swapper/src)                  |
| Track payments               | Resume checks for saved pending hashes on the active wallet.                                           | [Transaction recovery](TRANSACTIONS.md#transaction-status-and-recovery), [local state](../../session/src/storage.rs)                                                 |
| Sign messages                | Choose the chain and format in Wallets → Export.                                                       | [Supported formats](../CLI.md#sign-and-verify-messages), [message handler](../../session/src/message.rs)                                                             |

See [Receive execution by network](TRANSACTIONS.md#execution-on-other-networks).

## Prices and history

- [Receive history](TRANSACTIONS.md#transaction-history) separates native and token activity. See [providers](TRANSACTIONS.md#history-providers) and [EVM verification](TRANSACTIONS.md#evm-history).
- [Portfolio](PORTFOLIO.md#prices-and-balances) shows current prices and 24-hour changes. [Statistics](PORTFOLIO.md#cli-statistics) also needs [historical prices](../../session/src/network/history.rs).
- [Display currency](SETTINGS.md#display-currency) affects presentation only.

## Swap providers

Core matches assets and networks, [ranks quotes](../../core/crates/swapper/src/ranking.rs), [handles approvals](../../core/crates/swapper/src/approval) and [checks contracts](../../core/crates/swapper/src/contract_check.rs). The terminal binds sender, amount and destination before review.

[NEAR Intents](../../core/crates/swapper/src/near_intents), [Across](../../core/crates/swapper/src/across), [THORChain](../../core/crates/swapper/src/thorchain), [Chainflip](../../core/crates/swapper/src/chainflip) and [Relay](../../core/crates/swapper/src/relay) have routes that can use another saved receiving wallet. Check [route restrictions and refunds](TRANSACTIONS.md#receiving-wallet). Provider availability depends on the request and live response.

## Core services outside the terminal

| Core service                                                                                                                         | Terminal scope                                                                                                                                                            |
| ------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Staking](../../core/gemstone/src/services/stake/) and [perpetuals](../../core/gemstone/src/services/perpetual/)                     | [Staking balances](PORTFOLIO.md#staking-and-locked-balances) and Hyperliquid spot and Earn balances. No delegation, leverage controls or order entry.                     |
| [Fiat](../../core/gemstone/src/services/fiat/) and [NFTs](../../core/gemstone/src/services/nft/)                                     | [Display currency](SETTINGS.md#display-currency) and contract tokens. No fiat checkout, cash-out or NFT gallery.                                                          |
| [Notifications](../../core/gemstone/src/services/notifications/) and [price alerts](../../core/gemstone/src/services/price_alert/)   | [Local balance notices](../FAQ.md#balance-notices) and manual or scheduled refreshes while the wallet runs.                                                               |
| [WalletConnect](../../core/gemstone/src/services/wallet_connect/) and [merchant payments](INTEGRATIONS.md#walletconnect-pay-in-core) | [Manual message signing](../CLI.md#sign-and-verify-messages) and [payment URI parsing](INTEGRATIONS.md#pasting-a-payment-request). No dapp sessions or merchant checkout. |
| [Rewards](../../core/gemstone/src/services/rewards/) and [support](../../core/gemstone/src/services/support/)                        | No referral program, rewards dashboard or support chat.                                                                                                                   |
| [Name resolution](../../core/crates/name_resolver/README.md)                                                                         | Use a verified network address in the CLI.                                                                                                                                |

Check [network criteria](NETWORKS.md) and the [Core checklist](../../core/skills/new-chain-checklist.md). Verify each CLI action independently.
