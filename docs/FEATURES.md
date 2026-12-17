# Core Features and Providers

[CLI guide](CLI.md) · [Network directory](CHAINS.md) · [Product guide](PRODUCT.md) · [Architecture](ARCHITECTURE.md)

For a specific network, start with [address types and import formats](CHAINS.md#import-formats). The [feature table](CHAINS.md#feature-coverage) lists token types, eligibility for staking balance queries and swaps, and message formats. These checks determine what the CLI can offer before a provider responds.

## From the CLI to Core

| Task                         | Terminal behavior                                                                                      | Implementation                                                                                                                                            |
| ---------------------------- | ------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Create or restore an account | Choose a phrase type, key format or watch-only address. Compare the derived address with the original. | [Wallet service](../tui/src/wallet_service.rs), [derivation](../core/crates/gem_derivation/src/), [key encodings](../core/crates/signer/src/private_key/) |
| Select a network             | Each network has an internal ID. EVM networks also have a numeric chain ID.                            | [Registry](../core/crates/primitives/src/chain.rs), [configuration](../core/crates/primitives/src/chain_config.rs)                                        |
| Refresh balances             | Query the configured node and providers for active accounts. Monero scans locally while unlocked.      | [Network adapter](../tui/src/network.rs), [chain providers](../core/crates/chain_providers/src/), [Monero](../core/crates/gem_monero/src/)                |
| Discover tokens              | Open Add Token and press `Ctrl+F` on an eligible network. Results can be partial.                      | [Discovery rules and provider limits](product/assets.md#networks-and-tokens)                                                                              |
| Send                         | Review the amount, destination, network and fee before local signing.                                  | [Send and recovery](product/transfer.md), [signer](../core/crates/signer/src/)                                                                            |
| Swap                         | Pick assets and receiving wallet, request quotes and review the route.                                 | [Terminal form](../tui/src/swap.rs), [review and submission](../tui/src/network/swap.rs), [Core providers](../core/crates/swapper/src/)                   |
| Track payments               | Resume checks for saved pending hashes on the active wallet.                                           | [Transaction recovery](product/transactions.md), [local state](../tui/src/storage.rs)                                                                     |
| Sign messages                | Choose the chain and format in Wallets → Export.                                                       | [Supported formats](CLI.md#sign-and-verify-messages), [message handler](../tui/src/message.rs)                                                            |

## Prices and history

- [Portfolio](product/assets.md#prices-and-balances) uses current market prices and a 24-hour change. Gem API supplies prices, with DefiLlama as a fallback for missing token quotes.
- [Statistics](product/wallet.md#cli-statistics) uses [historical market data](../tui/src/network/history.rs) from DefiLlama, Hyperliquid spot candles and XBT Live. Missing history can leave the change unavailable even when the current price is known.
- [Display currency](product/settings.md#display-currency) uses USD prices for crypto units and Frankfurter reference rates for EUR, IDR and JPY. Display precision does not change the amount signed.

## Swap providers

Core selects providers by asset pair and network. [Quote ranking](../core/crates/swapper/src/ranking.rs), [approval handling](../core/crates/swapper/src/approval/) and [contract checks](../core/crates/swapper/src/contract_check.rs) belong to Core. The terminal binds the quote to the chosen sender, amount and destination before review.

[NEAR Intents](../core/crates/swapper/src/near_intents/), [Across](../core/crates/swapper/src/across/), [THORChain](../core/crates/swapper/src/thorchain/), [Chainflip](../core/crates/swapper/src/chainflip/) and [Relay](../core/crates/swapper/src/relay/) have routes that can use another saved receiving wallet. Check [route restrictions and refunds](product/swap.md#receiving-wallet). Provider availability depends on the request and live response.

## Core services outside the terminal

The repository includes Rust libraries that other clients can use. The following pages explain the closest CLI feature and link to the relevant library.

| Area                                                                                         | Scope in this checkout                                                                |
| -------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- |
| [Staking](product/stake.md) and [perpetuals](product/perpetuals.md)                          | Balance reporting, without delegation or leveraged trading controls                   |
| [Fiat](product/fiat_connect.md) and [NFTs](product/nft.md)                                   | Currency conversion and token balances, without a checkout or NFT gallery             |
| [Notifications](product/in_app_notifications.md) and [price alerts](product/price_alerts.md) | Local balance notices and refreshes, without [device subscriptions](DEVICE.md)        |
| [WalletConnect](product/wallet_connector.md) and [merchant payments](WALLETCONNECT_PAY.md)   | Manual message signing and [payment URI parsing](DEEPLINKS.md), without dapp sessions |
| [Rewards](product/rewards.md) and [support](product/support.md)                              | No referral program or support chat                                                   |
| [Name resolution](../core/crates/name_resolver/README.md)                                    | Core provider list. Use a verified network address in the CLI.                        |

For a new integration, check the [network criteria](BLOCKCHAIN_REQUIREMENTS.md) and [Core checklist](../core/skills/new-chain-checklist.md). Verify each terminal action independently of the underlying provider’s advertised capabilities.
