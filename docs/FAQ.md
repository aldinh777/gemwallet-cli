# Frequently asked questions

<!-- nav:start -->

[Home](../README.md) · [CLI Guide](CLI.md) · [Chains](CHAINS.md) · **FAQ** · [About](FORK.md) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

Quick answers about recovery, available funds, market prices and connection errors.

## Wallet recovery

**Why does the same phrase show a different address?**

Check the [phrase type, account path and address format](CHAINS.md#import-formats). A different BIP-39 passphrase also creates different addresses. Compare the preview with a known address before saving.

**Does a phrase restore contacts and settings?**

A phrase recovers keys. Use an [encrypted backup](CLI.md#protect-and-restore-your-wallets) to bring back contacts, settings and saved transaction state.

## Balances and transfers

**Why can’t I send the whole balance?**

Receive includes staked, locked and frozen funds in the total. Check **Available** and allow for fees. [See a balance example](development/PORTFOLIO.md#staking-and-locked-balances).

**What if a payment times out?**

Check the sender’s activity independently before sending again. Press `U` from the wallet overview to inspect an [unresolved broadcast](development/TRANSACTIONS.md#submission-checks).

### Balance notices

**Does an increase mean my payment arrived?**

A notice means the available balance rose since the last observation. Check [transaction status](development/TRANSACTIONS.md#transaction-status-and-recovery) to identify a particular payment. There are no push notifications.

## Market changes and price alerts

**Why is my P&L missing?**

[Statistics](CLI.md#portfolio-and-statistics) needs a reference price for the selected time range and display currency. A dash means the comparison is unavailable. The CLI can refresh Portfolio while it’s open, but it has no background price alerts.

## Help in the terminal

**How do I check a network error?**

Start with `DEBUG=1 gw`, then press `0` to open [Debug](development/SETTINGS.md#debug) and `e` to filter errors. Use `N` to inspect the selected node. Press `?` on a page for its shortcuts.

**Is there a support team?**

This is a [personal fork](FORK.md#maintenance) with no support chat or promised response time. Keep sensitive information private and review the [security notes](../SECURITY.md).
