# Development

<!-- nav:start -->

[Home](../../README.md) · **Development** · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

The [CLI workspace](../../tui/Cargo.toml) includes the [launcher](../../cli/src/main.rs), [session](../../session/src/), [terminal](../../tui/src/) and [browser](../../web/src/). [Core](../../core/README.md) builds separately. See [CLI setup](../CLI.md).

## Build and verify

From the root use `just run`, `just check` and `just test` for the terminal, or `just core test <crate>` for Core. See [commands](../../skills/development-commands.md), [checks](../../skills/quality-checks.md) and [contributing](../../CONTRIBUTING.md).

## Main pages

[Create, import or watch](SETUP.md) on first run. Otherwise [unlock](../CLI.md#unlock-and-lock). Press `?` for shortcuts by focus. Leave text fields before pressing `L` to lock.

| Page                                           | How to open it                     | What you can do                                                              |
| ---------------------------------------------- | ---------------------------------- | ---------------------------------------------------------------------------- |
| [Wallets](PORTFOLIO.md#wallets)                | `h` or Esc from Portfolio overview | Switch wallets, organize groups, add accounts, export keys and sign messages |
| [Portfolio](PORTFOLIO.md#portfolio-and-assets) | Enter on a wallet                  | Inspect holdings, add networks and tokens, open Receive for a specific asset |
| [Statistics](PORTFOLIO.md#cli-statistics)      | `S` from Portfolio                 | Compare current holdings across the selected group and six time ranges       |
| [Contacts](TRANSACTIONS.md#contacts)           | `P`                                | Save recipients by network, including memos and destination tags             |
| [Nodes and explorers](SETTINGS.md)             | `N`                                | Inspect network endpoints and explorer choices                               |
| [Debug](SETTINGS.md#debug)                     | `0` with `DEBUG=1`                 | Inspect session logs and provider errors                                     |

## Browser

[gw-web](../../web/) serves [browser sessions](../CLI.md#browser-session) over HTTP/WS on loopback and HTTPS/WSS elsewhere. The [adapter](../../web/src/adapter/mod.rs) uses wallet workflows and rejects stale actions.

- All listeners accept one automatic connection without a browser password. Each session starts a fresh app with separate wallet unlock.
- Healthy idle connections stay open. Disconnect ends the session and leaves the listener running. Same-origin reload can resume within five seconds using a single-use code. Reload closes secret reveals.
- Native and known token [SVGs](../../web/icons/README.md) ship embedded. Other active wallet or Statistics group tokens use validated, cached PNG, WebP or JPEG icons from Gem Wallet.
- Portfolio shows one wallet. [Statistics](PORTFOLIO.md#cli-statistics) counts each address once per network across the group. Both separate Hyperliquid DeFi, deduplicate spot balances and exclude separate DeFi rows from allocation. Portfolio shares terminal currency and 24-hour P&L rules and distinguishes pending and failed prices.

## From a balance to a payment

1. Check the [Receive](TRANSACTIONS.md#receive) network even for identical addresses.
2. [Send](TRANSACTIONS.md#send) uses available funds. [Swaps](TRANSACTIONS.md#swaps) require a route and quote. Verify destination, amounts and fees before signing.
3. [Track saved hashes](TRANSACTIONS.md#transaction-status-and-recovery). Check sender history before retrying an interrupted broadcast.

## Secrets

The wallet password protects local keys. A [BIP-39 passphrase](../CLI.md#import-a-wallet) changes the account. Keep offline recovery records. Guard scrollback, recordings, shared screens and clipboards during export.

- `V` masks balances. Addresses, payment amounts and fees stay visible.
- `L` locks the wallet and clears remembered access. [Remember me](../CLI.md#unlock-and-lock) is optional on Linux and Windows.
- [Encrypted archives](../CLI.md#protect-and-restore-your-wallets) include local settings and contacts. Restoring a phrase alone cannot reconstruct those preferences.

## Feature availability

Check [network eligibility](../CHAINS.md#feature-coverage) and [Core vs CLI coverage](FEATURES.md). Live providers, routes and quotes may vary.
