# Gem Wallet CLI

<!-- nav:start -->

**Home** · [CLI Guide](docs/CLI.md) · [Chains](docs/CHAINS.md) · [FAQ](docs/FAQ.md) · [About](docs/FORK.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)
<!-- nav:end -->

I built Gem Wallet CLI for my own use because several chains I hold assets on were missing from Gem Wallet. I wanted to manage them alongside my other wallets in one terminal.

`gw` is a self-custodial Rust wallet for tracking balances and market P&L, receiving funds by QR code, sending and swapping assets. Keys are encrypted on disk and transactions are signed locally.

> **Personal fork.** I share this project as is, with no promised support, updates or new chain integrations. The original Gem Wallet team is unaffiliated with this fork and does not endorse it. [Credits, changes and licenses](docs/FORK.md)

## Quick start

Install [Rust](https://rustup.rs/) and [just](https://github.com/casey/just), then run these commands from the repository root.

```sh
just deploy
~/.local/bin/gw
```

If `~/.local/bin` is on your `PATH`, you can launch the wallet with `gw`. To try it without installing, use `just run`.

On first launch, [create a wallet](docs/CLI.md#create-a-wallet), [import an existing one](docs/CLI.md#import-a-wallet), or [watch a public address](docs/CLI.md#watch-a-public-address). **Keep your recovery phrase offline** and store any optional passphrase separately.

## Explore the wallet

- Find your network among the [58 supported networks](docs/CHAINS.md) and check its [import formats](docs/CHAINS.md#import-formats).
- Press `?` for page shortcuts. See [keyboard controls](docs/CLI.md#navigation-and-shortcuts) and [backup and restore](docs/CLI.md#protect-and-restore-your-wallets).
- Read the [FAQ](docs/FAQ.md) or explore the [developer guide](docs/development/README.md).

[GPL-3.0](LICENSE) · [Core license](core/LICENSE)
