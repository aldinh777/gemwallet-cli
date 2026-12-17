# Gem Wallet CLI product guide

[Home](../README.md) · [CLI guide](CLI.md) · [Supported networks](CHAINS.md) · [Architecture](ARCHITECTURE.md)

The terminal wallet opens in setup when there are no wallets. Start with [creation, import and watch-only accounts](product/onboarding.md). For a saved wallet, see [unlock and lock](CLI.md#unlock-and-lock).

## Main pages

| Page                                           | How to open it                     | What you can do                                                              |
| ---------------------------------------------- | ---------------------------------- | ---------------------------------------------------------------------------- |
| [Wallets](product/wallet.md#wallets)           | `h` or Esc from Portfolio overview | Switch wallets, organize groups, add accounts, export keys and sign messages |
| [Portfolio](product/assets.md)                 | Enter on a wallet                  | Inspect holdings, add networks and tokens, open Receive for a specific asset |
| [Statistics](product/wallet.md#cli-statistics) | `S` from Portfolio                 | Compare current holdings across the selected group and six time ranges       |
| [Contacts](product/contacts.md)                | `P`                                | Save recipients by network, including memos and destination tags             |
| [Nodes and explorers](product/settings.md)     | `N`                                | Inspect network endpoints and explorer choices                               |
| [Debug](product/settings.md#debug)             | `0`                                | Inspect session logs and provider errors                                     |

Press `?` for shortcuts on the current page. A key can do different things depending on focus. For example, `t` opens Add Token in Portfolio and changes the time range in Statistics. In a text field, uppercase `L` types a letter. Leave the field to lock the wallet.

## From a balance to a payment

1. [Receive](product/transfer.md#receive) shows the selected network, address, QR code and balance breakdown. Check the network even when two addresses look identical.
2. [Send](product/transfer.md#send) spends available funds. [Swap](product/swap.md) also requires a route and a quote. Verify the full destination, amounts and fees before signing.
3. [Track the outcome](product/transactions.md) using saved transaction hashes. An interrupted broadcast can leave the result unknown. Check the sender’s history before retrying.

## Secrets

The wallet password protects local signing material. A [BIP-39 passphrase](CLI.md#import-a-wallet) changes the derived account. Keep a separate offline recovery record. Before exporting, consider terminal scrollback, session recording, screen sharing and clipboard managers.

- `V` masks balances. Addresses, payment amounts and fees stay visible.
- `L` locks the wallet and clears remembered access. [Remember me](CLI.md#unlock-and-lock) is optional on Linux.
- [Encrypted archives](CLI.md#protect-and-restore-your-wallets) include local settings and contacts. Restoring a phrase alone cannot reconstruct those preferences.

## Feature availability

Use the [network directory](CHAINS.md#feature-coverage) for account formats and eligible operations. The [Core coverage guide](FEATURES.md) distinguishes libraries in this checkout from actions exposed by `gw`. A provider, route or quote can be unavailable even when a network is enabled.
