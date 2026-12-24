# Development

<!-- nav:start -->

[Home](../../README.md) · **Development** · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

The optional [browser session](../CLI.md#browser-session) has its own responsive interface. The [gw-web package](../../web/) owns browser assets and session lifetime. It serves HTTP and WS on loopback and terminates HTTPS and WSS directly on every other listener. The [wallet adapter](../../web/src/adapter/mod.rs) supplies structured views and handles actions through the existing wallet workflows. The server rejects actions for stale views. The listener stays active across disconnects and accepts one session at a time. The browser connects automatically without a browser password on every listening address. Each new session starts a fresh app and keeps wallet unlock separate. A same-origin reload may resume that app within five seconds using a single-use code. Reload discards an open secret reveal before resuming. An idle browser session stays active while the connection is healthy. Disconnect ends the session immediately. The server embeds [SVG icons](../../web/icons/README.md) for native chains and known token contracts. For other tokens in the active wallet or the open Statistics group it downloads and caches validated PNG, WebP and JPEG images from Gem Wallet. The browser portfolio uses the terminal’s display currency and 24-hour market PnL calculation, and distinguishes pending prices from failed requests. Portfolio shows the selected wallet. [Statistics](PORTFOLIO.md#cli-statistics) totals all wallets in the selected group, counting each address once per network. Both views show Hyperliquid DeFi separately and count overlapping spot balances once in the total. The allocation chart excludes the separate DeFi table.

The [CLI workspace](../../tui/Cargo.toml) contains the [launcher](../../cli/src/main.rs), [wallet session](../../session/src/), [terminal](../../tui/src/) and [browser](../../web/src/). The [Core libraries](../../core/README.md) build in a separate workspace. For installation and everyday use, start with the [CLI guide](../CLI.md).

## Build and verify

From the repository root, `just run` starts the CLI, `just check` checks the terminal build and `just test` runs terminal tests. Use `just core test <crate>` for a Core library. See [all commands](../../skills/development-commands.md), [quality checks](../../skills/quality-checks.md) and [contributing](../../CONTRIBUTING.md).

## Main pages

The terminal wallet opens in setup when there are no wallets. Start with [creation, import and watch-only accounts](SETUP.md). For a saved wallet, see [unlock and lock](../CLI.md#unlock-and-lock).

| Page | How to open it | What you can do |
| --- | --- | --- |
| [Wallets](PORTFOLIO.md#wallets) | `h` or Esc from Portfolio overview | Switch wallets, organize groups, add accounts, export keys and sign messages |
| [Portfolio](PORTFOLIO.md#portfolio-and-assets) | Enter on a wallet | Inspect holdings, add networks and tokens, open Receive for a specific asset |
| [Statistics](PORTFOLIO.md#cli-statistics) | `S` from Portfolio | Compare current holdings across the selected group and six time ranges |
| [Contacts](TRANSACTIONS.md#contacts) | `P` | Save recipients by network, including memos and destination tags |
| [Nodes and explorers](SETTINGS.md) | `N` | Inspect network endpoints and explorer choices |
| [Debug](SETTINGS.md#debug) | `0` with `DEBUG=1` | Inspect session logs and provider errors |

Press `?` for shortcuts on the current page. A key can do different things depending on focus. For example, `t` opens Add Token in Portfolio and changes the time range in Statistics. In a text field, uppercase `L` types a letter. Leave the field to lock the wallet.

## From a balance to a payment

1. [Receive](TRANSACTIONS.md#receive) shows the selected network, address, QR code and balance breakdown. Check the network even when two addresses look identical.
2. [Send](TRANSACTIONS.md#send) spends available funds. [Swap](TRANSACTIONS.md#swaps) also requires a route and a quote. Verify the full destination, amounts and fees before signing.
3. [Track the outcome](TRANSACTIONS.md#transaction-status-and-recovery) using saved transaction hashes. An interrupted broadcast can leave the result unknown. Check the sender’s history before retrying.

## Secrets

The wallet password protects local signing material. A [BIP-39 passphrase](../CLI.md#import-a-wallet) changes the derived account. Keep a separate offline recovery record. Before exporting, consider terminal scrollback, session recording, screen sharing and clipboard managers.

- `V` masks balances. Addresses, payment amounts and fees stay visible.
- `L` locks the wallet and clears remembered access. [Remember me](../CLI.md#unlock-and-lock) is optional on Linux and Windows.
- [Encrypted archives](../CLI.md#protect-and-restore-your-wallets) include local settings and contacts. Restoring a phrase alone cannot reconstruct those preferences.

## Feature availability

Use the [network directory](../CHAINS.md#feature-coverage) for account formats and eligible operations. The [Core coverage guide](FEATURES.md) distinguishes libraries in this checkout from actions exposed by `gw`. A provider, route or quote can be unavailable even when a network is enabled.
