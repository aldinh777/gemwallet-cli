# Frequently asked questions

<!-- nav:start -->

[Home](../README.md) · [CLI Guide](CLI.md) · [Chains](CHAINS.md) · **FAQ** · [About](FORK.md) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

## Wallet recovery

**Why does the same phrase show a different address?**

Check [phrase type, account path and address format](CHAINS.md#import-formats) and your BIP-39 passphrase. Verify the preview against a known address before saving.

**Does a phrase restore contacts and settings?**

A phrase restores keys. Restore contacts, settings and transaction state from an [encrypted backup](CLI.md#protect-and-restore-your-wallets).

## Balances and transfers

**Why can’t I send the whole balance?**

The total includes staked, locked and frozen funds. Check [Available](development/PORTFOLIO.md#staking-and-locked-balances) and reserve fees.

**What if a payment times out?**

Check sender activity independently before retrying. Press `U` in the wallet overview for [unresolved broadcasts](development/TRANSACTIONS.md#submission-checks).

### Balance notices

**Does an increase mean my payment arrived?**

A notice only means available funds rose. Verify the [payment status](development/TRANSACTIONS.md#transaction-status-and-recovery). No push notifications.

## Market changes and price alerts

**Why is my P&L missing?**

A dash in [Statistics](CLI.md#portfolio-and-statistics) means the selected period or currency lacks a reference price. Portfolio refreshes only while open. No background alerts.

## Help in the terminal

**How do I check a network error?**

Run `DEBUG=1 gw`. Press `0` for [Debug](development/SETTINGS.md#debug), `e` for errors, `N` for nodes or `?` for shortcuts.

**Is there a support team?**

This [personal fork](FORK.md#maintenance) offers no support chat or response guarantee. [Keep secrets private](../SECURITY.md).
