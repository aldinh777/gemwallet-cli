# Gem Wallet CLI

Gem Wallet CLI is an open-source, self-custodial, multi-chain cryptocurrency wallet terminal interface built in pure Rust on top of Gem Wallet's shared [core/](core) engine.

## Features

- Self-custodial multi-chain wallet powered by `gem_keystore`, `gem_derivation`, `signer`, and `gemstone`
- Passphrase-encrypted local v4 keystore (`argon2id` + `aes-256-gcm`) with `zeroize` memory hygiene
- Interactive terminal UI built with `ratatui` + `crossterm`
- Multi-chain portfolio balances, receive addresses, and terminal QR codes
- Full send flow: recipient validation, fee estimation, confirmation review, signing, and broadcast
- Configurable per-chain RPC nodes and block explorers

## Repository

- `tui/`: Pure Rust interactive terminal wallet application (`gw`)
- `core/gemstone/` and `core/crates/`: Shared Rust blockchain engine, keystore, derivation, signers, RPC providers, and explorers

## Getting Started

Run `just deploy` to build the release version and install it as `~/.local/bin/gw`. Run `gw` from any directory if `~/.local/bin` is on your `PATH`.

Build and run the TUI wallet:

```bash
just build
just run
```

Or directly with Cargo:

```bash
cargo run --manifest-path tui/Cargo.toml
```

Press `h` or Escape from Portfolio to open Wallets. Press Enter or `l` on a wallet to open its Portfolio. Use `N` for Nodes, `S` for Statistics, `P` for Contacts and `0` for Debug.

On Statistics (`S`), press `t` or `T` to cycle forward or backward, or click `24h`, `7d`, `30d`, `90d`, `1y` or `YTD`. Market PnL estimates how the value of your current holdings changed over that period. Purchases and transfers during the period are excluded from the calculation. Portfolio stays on 24h.

In any editable field, press `Ctrl+U` to clear the field and keep typing. In the seed phrase grid, this clears only the selected word.

## Create a wallet

Choose **Create Wallet** during setup or press `a` in Wallets to open the menu. Use ↑ and ↓ to move between fields and ← and → to change settings. **Mode** starts on **Multichain**. Switch to **Singlechain** to choose a network. On **Chain**, press Enter or `/` to search by name or ticker.

**Phrase Type** lists the formats supported by the selected network. For BIP-39, **Phrase Size** offers 12, 15, 18, 21 or 24 words.

Press Enter to generate a fresh phrase. Back up the words in order and record the network and phrase type. Enter the three requested words from your written copy before saving. Press Esc during verification to see the phrase again. Keep any optional BIP-39 passphrase separately. For Monero, record the restore height too. The default of 0 scans from the beginning, which can take a long time.

Choose **Watch Public Address** to monitor a public address without storing signing keys. Choose the network and paste the address. Networks that need local scanning keys cannot use this option.

## Protect and restore your wallets

Only one CLI process can open a data directory at a time. For SSH, reattach to the running tmux session or use a separate `--data-dir` for testing.

You can use `-d` for `--data-dir`, `-b` for `--backup` and `-r` for `--restore`.

Close the running wallet before backing it up. Use a new filename for each backup and a new directory for each restore.

```sh
gw --backup wallet.gwb
gw --restore wallet.gwb --data-dir ./restored
gw --data-dir ./restored
```

The terminal prompts for the wallet password. Watch-only installations ask you to choose a backup password. Archives include encrypted keys, optional passphrases, account paths, contacts, wallet settings and transaction state. They are limited to 128 MiB. Protect the archive and keep the password you used at backup time. Changing the wallet password later leaves older archives unchanged. Keep an offline phrase backup too. Verify restored addresses and recent activity before sending.

## Terminal shortcuts and activity

- Press `?` on a main page for its shortcuts. On Send, focus Priority or Submit first.
- Press `Ctrl+F` on a main page to search local wallets, addresses, assets, contacts and saved transactions. Use the arrows to read a match.
- Press `V` on a main page to mask balances, totals and personal gains or losses. Press it again to show them. Addresses, market prices and transaction amounts stay visible. Use `L` to lock signing.
- Press `r` on Portfolio to refresh. To refresh automatically while browsing the overview, set `GEMWALLET_REFRESH_SECONDS` to 30 or more. Automatic balance refresh is off by default. Refreshing queries the configured providers for wallet addresses.
- An increase in a previously observed available balance shows a notice. A balance change alone does not establish the source of funds. Portfolio marks balances and prices that may be stale after five minutes, before a successful refresh or after a fetch failure.

Pending transfers and swaps with known hashes resume status checks while their wallet is active. If a broadcast times out, the network may already have accepted the transaction. Press `U` from that wallet's overview to inspect the warning. Verify the sender's activity independently before typing `CHECKED` to permit another submission. Esc keeps the warning. The CLI never automatically resends an uncertain payment.

## Single-chain recovery

Choose **Import Recovery Phrase** and set Mode to **Singlechain**. On **Chain**, press Enter or `/` to search by name or symbol. Use ↑ and ↓ to select a result and Enter to confirm.

On Polkadot and Kusama, use ← and → on **Scheme** to choose Ed25519 or Sr25519. Ed25519 starts with the chain’s hardened path and uses that default when cleared. Sr25519 starts at the root with an empty path and accepts `//hard` and `/soft` junctions.

Use `Ctrl+U` to clear the suggested path before entering a custom one. Verify the receiving address before continuing. Keep your exact path with your recovery information. The path appears on Receive and is stored as public account information. Enter any passphrase separately.

Examples include `m/44'/60'/0'/0/3` for Ethereum, `m/44'/501'/2'/0'` for Solana and `//account/0` for Substrate. On Bitcoin, use ← and → on **Address type** to fill in the path for Native SegWit (BIP84), Legacy-SegWit (BIP49), Legacy (BIP44) or Taproot (BIP86). You can then edit the account and address indices. Cardano uses the payment path and the same account’s staking key at `2/0`.

## Wallet Actions and Export

On the Wallets tab, select a wallet and press `e` (Export) for Sign Message or Verify Message. Choose the action and chain before filling in the form. Use ↑ and ↓ to move between fields and Enter to insert a newline in the message or activate Review or Verify. These actions support EVM personal messages (EIP-191), Solana Ed25519, Stellar SEP-53, NEAR NEP-413, and the Gem XRP message format. Verify Message works while locked and preserves the original message bytes, including spaces and line breaks. For NEAR, paste a JSON payload with `message`, `recipient`, a 32-byte base64 `nonce`, and an optional `callbackUrl`. Verify using the implicit address or the displayed Ed25519 public key. Gem XRP message signatures are hex-encoded compact secp256k1 signatures with the recovery byte appended. The signed digest is SHA-256 over the UTF-8 prefix `Gem Wallet XRPL Signed Message v1:\n` (ending in a line feed) followed by the message bytes.

On Linux, type the wallet password, press `Tab` to focus **Remember me for 24 hours**, then press `Space` to check it and `Enter` to unlock. Reopening the CLI does not extend the deadline. The Linux user keyring holds the password in memory. Other processes running as your user can read it, so use this only on a trusted account. Press uppercase `L` on a main screen to lock and forget it early. While editing text, `L` types a letter. Leave the box unchecked to unlock only for the current run.

Press `e` to export the seed phrase or choose an account for private-key export. Re-enter the wallet password to reveal the secret. Use ↑/↓ or `j`/`k` to select a key and `y` to copy it. Press `h` or Escape to return to the chain list. Cardano uses separate payment and stake keys for both export and import.

Seed phrase and private-key copying require a local Wayland session with `wl-copy` and GNU `timeout`. The clipboard owner serves one paste for up to 60 seconds. Disable clipboard history and sync before copying. Clipboard managers can retain sensitive content.

## Contacts

Press `P` for Contacts. Use `Ctrl+P` in Send to choose a contact or another wallet’s address on the selected network. Use `Ctrl+S` in Send to save a contact. Review shows the name alongside the full address and any memo or destination tag.

## Swaps

Press `w` from Portfolio or Receive with an unlocked wallet. Move between rows with Up and Down or `j` and `k`. Press Enter or `l` to open a picker, and `/` to filter its choices. Type an amount or press F2, F3, or F4 for 25%, 50%, or the maximum available. The Receive asset picker groups eligible assets by saved wallet. Choose a token under the wallet that should receive it. Clear the slippage field for Auto.

The `[w] Swap` hint is gray when the selected asset has no eligible destination or the wallet cannot sign.

Swap preselects a saved wallet when the receive asset is enabled only in another wallet. Open the Receive wallet picker with `Ctrl+P` or from its row to choose another address on the same network. NEAR Intents, Across, THORChain, Chainflip vault swaps, and Relay direct EVM deposits can quote payouts to another wallet when the route supports it. Review shows the selected wallet and its full receiving address. Origin-chain refunds go to the paying wallet.

Gem Wallet Core asks eligible providers for quotes. Review the estimated and minimum received, select a provider if desired, and open **Review swap**. Check the exact payment, destination, network fee, and any approval before pressing Enter to sign and submit. Expired quotes refresh through the same provider and require another review.

## Monero Preview

To restore a Monero seed, choose **Import Recovery Phrase**, switch Mode to **Singlechain**, and select **Monero (monero)**. Use the arrows on **Phrase Type** to choose BIP-39, Polyseed (16 words), or Monero Legacy (25 words). For BIP-39, match the original wallet’s derivation path and optional passphrase. Enter a restore block height at or before the first payment and verify the receiving address. The wallet encrypts the phrase and supports seed and private key export.

To restore a Monero wallet from keys, choose **Import Singlechain Private Key**, select **Monero (monero)**, then enter the private spend key, private view key and restore block height. Use a height at or before the first payment. The importer accepts deterministic mainnet pairs with two 64-character hexadecimal keys.

Unlock and select an existing BIP39 Multichain wallet. Open Portfolio, press `a` for Add Chain, and check Monero. After the mainnet node check, enter a restore block height or a UTC date in `YYYY-MM-DD` format. Use a restore point at or before your first XMR payment.

Gem scans locally while the selected wallet is unlocked and saves completed batches to disk. It resumes from the saved checkpoint when you return to the wallet. Portfolio shows the XMR price from CoinGecko and scan progress, then displays the balance once caught up. Open the XMR row to see the receive address and QR code. A checkmark marks XMR when the scan reaches the node’s current block height. Statistics includes the locally scanned XMR balance for each Monero-enabled wallet and values it at the latest available quote. Press `R` on Receive to rebuild the local balance from a block height or UTC date. Select Send to enter a Monero mainnet recipient and XMR amount. Review the recipient, amount, and network fee before approving the locally signed transaction. The wallet keeps the signed transaction in its private state for retry and waits for it to settle before preparing another XMR send. Use a Monero daemon you trust for sending, since it supplies funding blocks and decoys for the transaction. To edit or test the daemon RPC or copy the Cake Wallet explorer URL, select Monero in Nodes & Explorers.

## Developer Shortcuts

```bash
just build
just run
just test
just test-core
just lint
just format
```

## License

Gem Wallet is open-sourced software licensed under the [GPL-3.0](LICENSE).
