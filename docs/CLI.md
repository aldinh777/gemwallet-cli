# Gem Wallet CLI guide

<!-- nav:start -->

[Home](../README.md) · **CLI Guide** · [Chains](CHAINS.md) · [FAQ](FAQ.md) · [About](FORK.md) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

[Install](../README.md#quick-start) and run `gw`. From the repo root, run `cargo run --manifest-path tui/Cargo.toml`. Over SSH, the remote account holds wallet data and remembered access. Use a trusted host.

[Create](#create-a-wallet) · [Import](#import-a-wallet) · [Watch](#watch-a-public-address) · [Unlock](#unlock-and-lock) · [Shortcuts](#navigation-and-shortcuts) · [Receive](#receive-funds) · [Send](#contacts-and-transfers) · [Swap](#swaps) · [Backup](#protect-and-restore-your-wallets) · [Monero](#monero-preview) · [Browser](#browser-session)

## Create a wallet

1. Choose **Create Wallet** at setup or press `a` in Wallets. Use ↑/↓ for fields, ←/→ for settings, `/` to find a chain.
2. Choose **Multichain** (default) or **Singlechain** and a network. Select [phrase type](CHAINS.md#import-formats). BIP-39 supports 12, 15, 18, 21 or 24 words.
3. Press Enter to generate. Record the ordered words, network and phrase type offline. Store any BIP-39 passphrase separately. Record [Monero’s restore height](#monero-preview).
4. Verify three requested words from your copy. Esc shows the phrase again.

Multichain starts with [Bitcoin, Ethereum, Solana, BNB Smart Chain and TRON](../session/src/wallet_service.rs). Add networks with `a` in Portfolio. [Creation settings](development/SETUP.md#cli-wallet-creation)

## Import a wallet

Choose **Import Recovery Phrase**. Match the [original format](CHAINS.md#import-formats) and exact BIP-39 passphrase. Changing it changes addresses. The wallet password protects the local copy.

- **Multichain** — compare [preview addresses](development/SETUP.md#cli-setup-navigation) for Ethereum, Bitcoin Native SegWit and Solana before saving. Add missing networks afterward. [Monero requires a restore point](#add-monero-to-a-multichain-wallet).
- **[Singlechain](#single-chain-recovery)** — native phrases, custom paths or account settings.
- Other formats — [private key](#private-key-import) or [`.gwb` archive](#protect-and-restore-your-wallets).

## Watch a public address

Choose **[Watch Public Address](development/SETUP.md#watch-a-public-address)**, select the network with ←/→ or `/`, paste the address and press Enter. Watch-only wallets cannot sign. Monero requires scanning keys.

## Unlock and lock

Enter your password. On trusted Linux or Windows accounts, ↓ then Space enables **Remember me for 24 hours**. Press Enter. Restarting never extends access. If saving fails, access lasts only this run.

**Other programs under your account may read the saved password.** Linux uses the user keyring. Windows Credential Manager clears it at sign-out. On launch, `gw` rejects expired entries and attempts deletion. Press `L` on a main page to lock and forget. [Session security](development/PORTFOLIO.md#cli-session-and-data-protection)

## Navigation and shortcuts

| Where                                                  | Keys                                                                                                                                    |
| ------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------- |
| Lists                                                  | ↑/↓ move · Enter open · Esc back · `Ctrl+U`/`Ctrl+D` half-page up/down                                                                  |
| Editing                                                | `Ctrl+U` clear field or selected seed word                                                                                              |
| Main pages                                             | `?` shortcuts · `Ctrl+F` local search · `L` lock · `q` quit                                                                             |
| Open                                                   | `S` [Statistics](#portfolio-and-statistics) · `P` [Contacts](#contacts-and-transfers) · `N` [Nodes](#nodes-and-explorers)               |
| [Wallets](development/PORTFOLIO.md#cli-wallet-actions) | `a` add · `g` groups · `m` move · `r` rename · `e` [export](#export-keys-and-recovery-phrases) or [messages](#sign-and-verify-messages) |
| Wallets                                                | Enter/`l` Portfolio · `d` review deletion, Enter confirm, Esc cancel                                                                    |
| Portfolio                                              | `h`/Esc Wallets · `/` filter · `p` pin · `a` add chain · `t` add [token](CHAINS.md#feature-coverage)                                    |
| Wallets, Portfolio overview, Statistics                | `c` [display currency](development/SETTINGS.md#display-currency)                                                                        |

`V` masks balances, totals and personal gains across wallets and restarts. Addresses, prices and transaction amounts remain visible. On Send, focus Priority or Submit for `?`.

[Derive another wallet](development/SETUP.md#derive-a-wallet-from-an-existing-wallet) · [Debug](development/SETTINGS.md#debug) with `DEBUG=1 gw` then `0`

## Portfolio and statistics

Press `r` in Portfolio or Statistics to refresh. Providers receive wallet addresses. Set `GEMWALLET_REFRESH_SECONDS` ≥ 30 for automatic overview refresh (default off). Balances and prices may be stale before refresh, after failure or after five minutes. Balance increases alone cannot identify the source.

| [Statistics](development/PORTFOLIO.md#cli-statistics) | Action                                                                                                |
| ----------------------------------------------------- | ----------------------------------------------------------------------------------------------------- |
| `/`                                                   | Filter tables by asset, network or contract. Enter finishes, Esc clears. Group totals stay unchanged. |
| `a`                                                   | Full-screen analytics. Both panels fit at 120 × 20.                                                   |
| `w`/`W`                                               | Next/previous wallet or All in analytics. Tables retain the group.                                    |
| Tab                                                   | Allocation, gains, losses, market PnL by wallet                                                       |
| `s`/`S` · `d`                                         | Cycle sort field · reverse order                                                                      |
| `t`/`T`                                               | Cycle 24h, 7d, 30d, 90d, 1y, YTD. Portfolio stays at 24h.                                             |

Market PnL estimates price changes on current holdings, excluding purchases and transfers.

## Nodes and explorers

`N` opens Nodes. Filter with `/`, select with Enter, go back with `h` or Esc. Esc closes the unfiltered list. Verify the [EVM network ID](CHAINS.md#evm). [Monero daemon](#scan-receive-and-send)

## Receive funds

Select an asset in Portfolio and press Enter. Verify [network, address type](CHAINS.md), token ID and full address before sharing the QR code or copying with `y`. **Balance** includes staked, locked and frozen funds. Ensure **Available** covers payment and fees.

- `f` more addresses where supported · `s` send · `w` swap.
- `t` [history](development/TRANSACTIONS.md#receive) by asset, saved locally. `f` shares the address with the provider. `a` checks a hash. Coverage varies. Monero scans locally while unlocked.
- `e` [Execute Contract](development/TRANSACTIONS.md#execute-contract) on EVM. Enter contract and method such as `transfer(address,uint256)`, then arguments, or paste verified hex calldata in Method. [Other networks](development/TRANSACTIONS.md#execution-on-other-networks) use network-specific forms. Check target, payload, funds, permissions and fees. **Zero native value can still move tokens or grant spending rights.** Esc edits. `y` signs and broadcasts.
- TON — select the funded V4R2 or W5 address. `r` refreshes status. `A` reviews optional deployment before sending. Check account and GRAM fee, then confirm or Esc.

## Contacts and transfers

Press `s` on Receive. In Send, `Ctrl+P` picks a contact or wallet on the selected network. `Ctrl+S` saves a contact. Verify sender, full recipient address, memo/tag, network, amount and fees.

On **Amount**, `f` switches crypto/fiat and clears input. Choose USD, EUR, IDR or JPY with `c` before opening Send or Swap. Crypto display uses USD. Enter a number such as `25.50`. Check conversion and separate fees. Refresh stale prices first.

**A timeout can mean the payment went through.** Press `U` in the sending wallet’s overview. Verify sender activity independently before typing `CHECKED` to allow resubmission. Esc keeps the warning. The CLI never resends uncertain payments automatically. Known hashes resume checks while the wallet is active. [Recovery](development/TRANSACTIONS.md#submission-checks)

## Swaps

1. Unlock and press `w` in Portfolio or Receive. Gray means signing or a destination is unavailable. ↑/↓ or `j`/`k` moves, Enter/`l` opens, `/` filters.
2. Enter payment. `F2`/`F3`/`F4` select 25%/50%/maximum in crypto. `f` switches to [fiat](#contacts-and-transfers). Blank slippage selects Auto.
3. Choose the receiving wallet and token. Check automatic selections. `Ctrl+P` changes the receiving address where supported. Refunds return to the paying wallet.
4. Compare estimates and minimums. In **Review swap**, check payment, full destination, fee and approvals. Enter signs and submits. Review refreshed quotes again. [Supported routes](development/TRANSACTIONS.md#receiving-wallet)

## Protect and restore your wallets

Close `gw` first. One process per directory. Over SSH, reattach to tmux. Use a new backup filename and an empty restore directory.

```sh
gw -b wallet.gwb
gw -r wallet.gwb -d ./restored
gw -d ./restored
```

| Option                  | Action                                                                                     |
| ----------------------- | ------------------------------------------------------------------------------------------ |
| `-d`, `--data-dir PATH` | Override `GEMWALLET_DATA_DIR`. Default under local app data in `gemwallet`.                |
| `-b`, `--backup FILE`   | Encrypt keys, passphrases, paths, contacts, settings and transaction state. Limit 128 MiB. |
| `-r`, `--restore FILE`  | Restore into the selected directory                                                        |
| `-h`, `--help`          | Show help                                                                                  |

Use the wallet password at backup time. Later password changes leave old archives unchanged. Watch-only users choose a backup password. Protect the archive and keep an offline phrase backup. Verify restored addresses and activity before sending.

## Single-chain recovery

**Import Recovery Phrase** · **Singlechain** · **Chain**. Search with `/`, select with ↑/↓ and Enter. Clear a suggested path with `Ctrl+U`. Leave Chain and press Enter to review. Verify a known address before saving.

| Network           | Path or setting                                                                                                                                                                  |
| ----------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Bitcoin           | **Address type** fills Native SegWit BIP84, Legacy-SegWit BIP49, Legacy BIP44 or Taproot BIP86. Edit account/address indices. Import checks standard addresses, not every index. |
| Ethereum · Solana | `m/44'/60'/0'/0/3` · `m/44'/501'/2'/0'` (examples)                                                                                                                               |
| Cardano           | Payment path plus same account’s stake key at `2/0`                                                                                                                              |
| Polkadot · Kusama | **Scheme** — Ed25519 defaults to the hardened path when blank. Sr25519 starts at root and accepts `//hard` and `/soft`, e.g. `//account/0`.                                      |

Save the exact path. Receive shows it as public account data. Keep passphrases separate. [Default paths](CHAINS.md) · [TON](development/SETUP.md#ton-single-chain-phrase-import) · [Starknet](development/SETUP.md#starknet-single-chain-phrase-import)

## Private-key import

Choose **Import Singlechain Private Key**. Press `/` to find the network, enter its [key format](CHAINS.md#import-formats) and verify the address. One key restores only addresses it controls. Keep the phrase for other accounts.

[Bitcoin WIF](CHAINS.md#bitcoin-and-bitcoin-blake2b) · [Cardano key pairs](development/PORTFOLIO.md#cli-private-key-import) · [Monero keys](#restore-from-keys)

## Export keys and recovery phrases

In Wallets, select a wallet, press `e` and re-enter the password for export. Reveal secrets only in private.

- Phrase — `s` shows/hides words and separate passphrase. `y` copies ordered words only, even when masked.
- Keys — ↑/↓ or `j`/`k` selects, `y` copies, `h`/Esc returns. Cardano uses separate payment and stake keys.

Copy requires local Wayland, `wl-copy` and GNU `timeout`. One paste within 60 seconds. **Disable clipboard history and sync first.** Managers can retain secrets.

## Sign and verify messages

Wallets · `e` · **Sign Message** or **Verify Message** · choose chain. ↑/↓ changes fields. Enter adds a newline or activates Review/Verify. Verify works while locked. Preserve spaces and line breaks. Check signer and exact message before Enter signs. Esc edits.

- EVM EIP-191 · Solana Ed25519 · Stellar SEP-53.
- NEAR NEP-413 — JSON with `message`, `recipient`, base64 `nonce` (32 bytes) and optional `callbackUrl`. Verify with implicit address or displayed Ed25519 public key.
- XRP — hex compact secp256k1 signature plus recovery byte. SHA-256 covers UTF-8 `Gem Wallet XRPL Signed Message v1:\n` (final line feed) followed by message bytes.

## Monero preview

Restore at or before the first XMR payment. Height `0` scans from genesis and can take a long time.

### Restore from a phrase

**Import Recovery Phrase** · **Singlechain** · **Monero**. Select BIP-39 (match path and passphrase), Polyseed (16 words) or Monero Legacy (25). Enter restore height and verify the address.

### Restore from keys

**Import Singlechain Private Key** · **Monero**. Enter the deterministic mainnet spend and view private keys (64 hex characters each) and restore height.

### Add Monero to a multichain wallet

Unlock the BIP-39 wallet. In Portfolio, press `a` and check Monero. After node verification, enter height or UTC date (`YYYY-MM-DD`).

### Scan, receive and send

Scanning resumes locally from saved batches while selected and unlocked. A checkmark means caught up. Open XMR for address and QR. `R` on Receive rescans from height or UTC date.

Use `N` to test the daemon or copy the Cake Wallet explorer URL. Use a trusted daemon for funding blocks and decoys. Check mainnet recipient, XMR amount and fee. The wallet retains the signed transaction for retry and waits for settlement before another send.

## Browser session

**No browser sign-in.** Anyone with access can occupy the only session and reach send, export and reset screens. Restrict firewall access to your trusted device before starting. Test with `--data-dir PATH` pointing to an empty directory.

```sh
gw --serve
```

- Local — `http://localhost:8443/` or `http://127.0.0.1:8443/`. Never forward loopback HTTP.
- LAN or Tailscale — open the printed HTTPS URL on port 8443. Verify the **entire SHA-256 fingerprint** against the wallet host before accepting each new self-signed certificate. If different or unverifiable, stop and use the terminal. Public and link-local addresses show **Not listening**.
- Enter the wallet password when prompted. Browser sessions omit remembered unlock and debug request logging. Use the terminal for advanced contracts and encrypted backups.

**Idle tabs never auto-lock.** Choose **Disconnect** to lock immediately. Closing a tab can leave access open for five seconds. With tab storage, refreshing within that window preserves lock state using a one-time code. Connection loss locks the wallet. **Connect** starts a new locked session. Ctrl+C stops the server and releases the directory lock. After a dropped send, check history before retrying.

| Screen    | Controls                                                                                                                                                                                                 |
| --------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Header    | Switch wallets. Sliders open theme, Network, Token, Change Password and Disconnect.                                                                                                                      |
| Portfolio | Search assets, networks or addresses. Tap to receive, scroll network tabs, star to pin. Verify account, network, token and full address.                                                                 |
| Wallets   | Drag handle to reorder, pencil to rename, trash to delete, three dots for moves, messages and exports. Icons accept PNG, JPEG or WebP up to 10 MB. Only the 64 × 64 crop uploads to `state.json` as PNG. |
| Import    | Type one word per box or paste the phrase. Spelling checks run locally. **Review addresses** sends phrase and optional passphrase to the wallet host.                                                    |
| Export    | Reveal secrets only in private. Re-enter password each time. **Copy** excludes the passphrase. Disable clipboard history and sync first. **Hide seed phrase** masks, **Done** closes, refresh clears.    |

Creating a wallet reveals its phrase in the browser. Explorer links share addresses or transaction IDs. Missing logos may expose server IP, chain and token ID to `assets.gemwallet.com`. Cache location is `token-icons/`.

[Back to top](#gem-wallet-cli-guide)
