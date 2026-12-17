# Recipient input and deep links

## Pasting a payment request

In [Contacts](product/contacts.md), focus Address and paste a plain address or a supported payment URI. The [contact editor](../tui/src/contacts.rs) passes the text to Core’s [payment decoder](../core/crates/payment/src/). For a decoded payment request it uses the recipient, network and supported memo. It discards the amount. Changing the address or network clears the old memo.

Review the saved address and memo before using the contact in [Send](product/transfer.md#send). Pasting a request never authorizes payment. The QR code on Receive shares an address. There is no camera scanner or operating-system URL handler in the CLI.

## Core link routing

[Gemstone](../core/gemstone/src/deeplink.rs) can parse and build links for clients that use its navigation service. The `gem://` scheme and `https://gemwallet.com/` host are protocol inputs. Passing them to `gw` does not open a wallet screen. See [command-line options](CLI.md#protect-and-restore-your-wallets).

- [Deep link parsing and building](../core/crates/links/src/deeplink.rs)
- [URL action routing](../core/crates/links/src/url_action.rs) — WalletConnect and deep links are routed before payments
- [Gemstone API](../core/gemstone/src/deeplink.rs)
- [Target preparation](../core/gemstone/src/services/navigation/mod.rs) — one `GemNavigationTarget` for a deep link, with the asset opened and the perpetual decided, and one `GemCodeOutcome` for a scanned code or link (open, pair, prepare a payment, or the reason it cannot open)
- [Support message links](../core/crates/support/src/text.rs)
