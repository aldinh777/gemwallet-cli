# Gem Wallet CLI

<!-- nav:start -->

**Home** · [CLI Guide](docs/CLI.md) · [Chains](docs/CHAINS.md) · [About](docs/FORK.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md)
<!-- nav:end -->

I built Gem Wallet CLI for my own use because several chains I hold assets on were missing from Gem Wallet. I wanted to manage them alongside my other wallets in one terminal.

`gw` is a self-custodial Rust wallet for tracking balances and market P&L, receiving funds by QR code, sending and swapping assets. Keys are encrypted on disk and transactions are signed locally.

> **Personal fork.** I share this project as is, with no promised support, updates or new chain integrations. The original Gem Wallet team is unaffiliated with this fork and does not endorse it. [Credits, changes and licenses](docs/FORK.md)

[58 supported networks](docs/CHAINS.md) · [Import formats](docs/CHAINS.md#import-formats) · [Backup and restore](#backup-and-restore)

## Quick start

Install [Rust](https://rustup.rs/) and [just](https://github.com/casey/just), then run these commands from the repository root.

```sh
just deploy
~/.local/bin/gw
```

If `~/.local/bin` is on your `PATH`, you can launch the wallet with `gw`. To try it without installing, use `just run`. See [build commands](skills/development-commands.md).

On first launch, [create a wallet](docs/CLI.md#create-a-wallet), [import an existing one](docs/CLI.md#import-a-wallet), or [watch a public address](docs/CLI.md#watch-a-public-address). **Keep your recovery phrase offline** and store any optional passphrase separately.

## Keyboard shortcuts

| Key             | Action                                                                                                                                               |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `↑` / `↓`       | Move through a list                                                                                                                                  |
| `Enter` / `Esc` | Open a selection or go back                                                                                                                          |
| `?` / `Ctrl+F`  | [Show page shortcuts or search](docs/CLI.md#navigation-and-shortcuts)                                                                                |
| `s` / `w`       | On [Receive](docs/CLI.md#receive-funds), [send](docs/CLI.md#contacts-and-transfers) or [swap](docs/CLI.md#swaps) the selected asset                  |
| `S` / `P` / `N` | Open [Statistics](docs/CLI.md#portfolio-and-statistics), [Contacts](docs/CLI.md#contacts-and-transfers), or [Nodes](docs/CLI.md#nodes-and-explorers) |
| `V`             | Hide or show balances                                                                                                                                |
| `L`             | [Lock the wallet and clear remembered access](docs/CLI.md#unlock-and-lock)                                                                           |
| `q`             | Quit                                                                                                                                                 |

## Backup and restore

Close the wallet first. Use a new filename for the encrypted backup and a new directory for the restore.

```sh
gw -b wallet.gwb                # Create an encrypted backup
gw -r wallet.gwb -d ./restored  # Restore into a new directory
gw -d ./restored                # Open the restored wallet
```

Keep the password used when the backup was created. Verify restored addresses before sending funds.

[Backup contents and data directories](docs/CLI.md#protect-and-restore-your-wallets) · [Recover from a phrase](docs/CLI.md#single-chain-recovery) · [Import keys](docs/CLI.md#private-key-import)

## Resources

[Feature coverage](docs/CHAINS.md#feature-coverage) · [Message signing](docs/CLI.md#sign-and-verify-messages) · [Product guide](docs/PRODUCT.md) · [Development](skills/development-commands.md) · [GPL-3.0](LICENSE) · [Core license](core/LICENSE)
