# Core features and providers

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · **Features** · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

For a specific network, start with [address types and import formats](../CHAINS.md#import-formats). The [feature table](../CHAINS.md#feature-coverage) lists token types, eligibility for staking balance queries and swaps, and message formats. These checks determine what the CLI can offer before a provider responds.

<details>
<summary>On this page</summary>

- [From the CLI to Core](#from-the-cli-to-core)
- [Prices and history](#prices-and-history)
- [Swap providers](#swap-providers)
- [Core services outside the terminal](#core-services-outside-the-terminal)

</details>

## From the CLI to Core

| Task | Terminal behavior | Implementation |
| --- | --- | --- |
| Create or restore an account | Choose a phrase type, key format or watch-only address. Compare the derived address with the original. | [Wallet service](../../session/src/wallet_service.rs), [derivation](../../core/crates/gem_derivation/src), [key encodings](../../core/crates/signer/src/private_key) |
| Select a network | Each network has an internal ID. EVM networks also have a numeric chain ID. | [Registry](../../core/crates/primitives/src/chain.rs), [configuration](../../core/crates/primitives/src/chain_config.rs) |
| Refresh balances | Query the configured node and providers for active accounts. Monero scans locally while unlocked. | [Network adapter](../../session/src/network.rs), [chain providers](../../core/crates/chain_providers/src), [Monero](../../core/crates/gem_monero/src) |
| Discover tokens | Open Add Token and press `Ctrl+F` on an eligible network. Results can be partial. | [Discovery rules and provider limits](PORTFOLIO.md#networks-and-tokens) |
| Send | Review the amount, destination, network and fee before local signing. | [Send and recovery](TRANSACTIONS.md#receive), [signer](../../core/crates/signer/src) |
| Swap | Pick assets and receiving wallet, request quotes and review the route. | [Swap form](../../session/src/swap.rs), [review and submission](../../session/src/network/swap.rs), [Core providers](../../core/crates/swapper/src) |
| Track payments | Resume checks for saved pending hashes on the active wallet. | [Transaction recovery](TRANSACTIONS.md#transaction-status-and-recovery), [local state](../../session/src/storage.rs) |
| Sign messages | Choose the chain and format in Wallets → Export. | [Supported formats](../CLI.md#sign-and-verify-messages), [message handler](../../session/src/message.rs) |

Receive offers [network-specific execution](TRANSACTIONS.md#execution-on-other-networks) through Core transaction providers and signers. See [feature coverage](../CHAINS.md#feature-coverage) for the networks and supported operations.

## Prices and history

- Arbitrum, Base, Monad, Optimism, Polygon and Robinhood use the selected RPC for native transaction history. Arbitrum defaults to BlastAPI for historical state.
- BSC uses BlastAPI’s public RPC by default to verify historical transactions found through Binplorer.
- [Transaction history](TRANSACTIONS.md#receive) on Receive separates native coins and individual tokens. It includes HyperCore trades and transfers and manual HyperEVM fetches through HypurrScan.

- [Portfolio](PORTFOLIO.md#prices-and-balances) uses current market prices and a 24-hour change. The CLI uses Gem API, CoinGecko and XBT Live for native prices, with DefiLlama as a fallback for supported tokens.
- [Statistics](PORTFOLIO.md#cli-statistics) uses [historical market data](../../session/src/network/history.rs) from DefiLlama, Hyperliquid spot candles and XBT Live. Missing history can leave the change unavailable even when the current price is known.
- [Display currency](SETTINGS.md#display-currency) uses USD prices for crypto units and Frankfurter reference rates for EUR, IDR and JPY. Display precision does not change the amount signed.

## Swap providers

Core selects providers by asset pair and network. [Quote ranking](../../core/crates/swapper/src/ranking.rs), [approval handling](../../core/crates/swapper/src/approval) and [contract checks](../../core/crates/swapper/src/contract_check.rs) belong to Core. The terminal binds the quote to the chosen sender, amount and destination before review.

[NEAR Intents](../../core/crates/swapper/src/near_intents), [Across](../../core/crates/swapper/src/across), [THORChain](../../core/crates/swapper/src/thorchain), [Chainflip](../../core/crates/swapper/src/chainflip) and [Relay](../../core/crates/swapper/src/relay) have routes that can use another saved receiving wallet. Check [route restrictions and refunds](TRANSACTIONS.md#receiving-wallet). Provider availability depends on the request and live response.

## Core services outside the terminal

| Core service | Terminal scope |
| --- | --- |
| [Staking](../../core/gemstone/src/services/stake/) and [perpetuals](../../core/gemstone/src/services/perpetual/) | [Staking balances](PORTFOLIO.md#staking-and-locked-balances) and Hyperliquid spot and Earn balances. No delegation, leverage controls or order entry. |
| [Fiat](../../core/gemstone/src/services/fiat/) and [NFTs](../../core/gemstone/src/services/nft/) | [Display currency](SETTINGS.md#display-currency) and contract tokens. No fiat checkout, cash-out or NFT gallery. |
| [Notifications](../../core/gemstone/src/services/notifications/) and [price alerts](../../core/gemstone/src/services/price_alert/) | [Local balance notices](../FAQ.md#balance-notices) and manual or scheduled refreshes while the wallet runs. |
| [WalletConnect](../../core/gemstone/src/services/wallet_connect/) and [merchant payments](INTEGRATIONS.md#walletconnect-pay-in-core) | [Manual message signing](../CLI.md#sign-and-verify-messages) and [payment URI parsing](INTEGRATIONS.md#pasting-a-payment-request). No dapp sessions or merchant checkout. |
| [Rewards](../../core/gemstone/src/services/rewards/) and [support](../../core/gemstone/src/services/support/) | No referral program, rewards dashboard or support chat. |
| [Name resolution](../../core/crates/name_resolver/README.md) | Use a verified network address in the CLI. |

For new integrations, check the [network criteria](NETWORKS.md) and [Core checklist](../../core/skills/new-chain-checklist.md). Verify each terminal action independently of the underlying provider’s advertised capabilities.

[Back to top](#core-features-and-providers)
