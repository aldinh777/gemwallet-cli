# Gem Wallet CLI guide

<!-- nav:start -->

[Home](../README.md) · **CLI Guide** · [Chains](CHAINS.md) · [FAQ](FAQ.md) · [About](FORK.md) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

Start with [installation](../README.md#quick-start), then choose a task.

| Task | Jump to |
| --- | --- |
| Set up | [Create](#create-a-wallet) · [Import](#import-a-wallet) · [Watch](#watch-a-public-address) · [Unlock](#unlock-and-lock) · [Browser](#browser-session) |
| Manage | [Shortcuts](#navigation-and-shortcuts) · [Statistics](#portfolio-and-statistics) · [Nodes](#nodes-and-explorers) |
| Transact | [Receive](#receive-funds) · [Contacts and transfers](#contacts-and-transfers) · [Swaps](#swaps) · [Sign messages](#sign-and-verify-messages) |
| Recover | [Backups](#protect-and-restore-your-wallets) · [Account paths](#single-chain-recovery) · [Private keys](#private-key-import) · [Export](#export-keys-and-recovery-phrases) · [Monero](#monero-preview) |

When using SSH, wallet data and remembered access belong to the remote account running `gw`. Use a host you trust.

To run directly with Cargo from the repository root, use `cargo run --manifest-path tui/Cargo.toml`.

## Create a wallet

Choose **Create Wallet** during setup or press `a` in Wallets to open the menu. Use ↑ and ↓ to move between fields and ← and → to change settings. **Mode** starts on **Multichain**. Switch to **Singlechain** to choose a network. On **Chain**, press `/` to search by name or ticker.

**Phrase Type** lists the formats supported by the selected network. For BIP-39, **Phrase Size** offers 12, 15, 18, 21 or 24 words.

Press Enter on any field, including Chain, to generate a fresh phrase. Back up the words in order and record the network and phrase type. Enter the three requested words from your written copy before saving. Press Esc during verification to see the phrase again. Keep any optional BIP-39 passphrase separately. For Monero, record the restore height too. The default of 0 scans from the beginning, which can take a long time.

A new Multichain wallet starts with [five networks](../session/src/wallet_service.rs) — Bitcoin, Ethereum, Solana, BNB Smart Chain and TRON. Press `a` in Portfolio to add more [supported networks](CHAINS.md).

See [creation settings](development/SETUP.md#cli-wallet-creation) and [phrase types by network](CHAINS.md#import-formats).

## Import a wallet

In the setup menu, match the [format you backed up](CHAINS.md#import-formats). For a recovery phrase, choose **Import Recovery Phrase**.

- **Multichain** uses one BIP-39 phrase across networks. Before importing, compare the Ethereum (EVM), Bitcoin (Native SegWit) and Solana addresses with your original wallet. After import, check the detected networks and use `a` in Portfolio to add missing ones. [Monero needs a restore point](#add-monero-to-a-multichain-wallet).
- **[Singlechain](#single-chain-recovery)** lets you match the original network, phrase type and account settings. Use it for native phrases or custom paths.
- For an individual account key, use [private-key import](#private-key-import). For a `.gwb` file, [restore the archive](#protect-and-restore-your-wallets) from the shell.

Enter any BIP-39 passphrase exactly as originally used. The wallet password protects the local copy. A different BIP-39 passphrase derives different addresses. Compare the preview with a known address before saving. See [setup navigation and previews](development/SETUP.md#cli-setup-navigation).

## Watch a public address

Choose **Watch Public Address** to monitor a public address without storing signing keys. Use ← and → to cycle through networks or `/` to search. Paste the public address, then press Enter to import. A [watch-only wallet](development/SETUP.md#watch-a-public-address) can track funds but cannot sign. Monero requires local scanning keys.

## Browser session

Run this on the wallet host to start the browser server. Press **Ctrl+C** to stop it and release the wallet directory lock.

```sh
gw --serve
```

1. The terminal lists all detected IPv4 and IPv6 addresses by interface. Only active loopback, private IPv4, unique-local IPv6 and Tailscale addresses get URLs on port 8443. Public and link-local addresses are listed as **Not listening**. **There is no browser sign-in.** Anyone who can reach the server can open the interface and occupy the only session. Restrict firewall access to your device.
2. Open the printed URL in a trusted browser. Use `http://localhost:8443/` or `http://127.0.0.1:8443/` on the same machine. On LAN or Tailscale, use the printed **HTTPS** URL. The server generates a new self-signed certificate on each start. Before accepting it, compare its entire SHA-256 fingerprint in your browser with the one on the wallet host. If you cannot verify it or it differs, stop and use the local terminal. The browser connects directly to the wallet server over HTTPS and encrypted WebSockets. Keep loopback HTTP local and never forward that port.
3. The browser connects automatically. Enter the wallet password when prompted. Anyone with browser access can interact with the wallet, including its send, export and reset screens. For testing, add `--data-dir PATH` with a new empty directory.

The theme toggle starts on **Light** or **Dark** based on your browser’s preference. Switching it saves your choice in this browser. Open the sliders menu for the theme toggle, **Network**, **Token**, **Change Password** and **Disconnect**. Select a wallet from the header to switch directly. In **Network**, tap a row to enable or disable that network. Checked rows show enabled networks.

On mobile, **Portfolio** shows the ticker and unit balance on the left, with the converted balance and 24-hour gain or loss on the right. The next line shows the unit price and the 24-hour percentage change. **Pricing** means a price update is in progress. An unavailable change means the wallet lacks a value or the history needed to calculate it. All 58 networks and selected contracts for USDC, USDT, USDe, PYUSD, WBTC, cbBTC, DAI and EURC have built-in SVG icons that work offline. The wallet matches tokens by network and contract ID. For other uncached tokens, the server requests the logo from `assets.gemwallet.com`, which can see the server’s IP address, chain and token ID. The server detects PNG, WebP and JPEG logos by their contents and caches them in `token-icons/` under the wallet data directory. Initials appear when icons are unavailable. One search filters **Native Assets** and **Contract Tokens**. Tap an asset to open **Receive**. Scroll the row of network names horizontally and tap a title to switch networks or addresses. Verify the network, token ID when shown and full receiving address before using the QR code or copy button. The balance includes available, staked, frozen and locked funds. Use the star to pin the asset.

In **Portfolio**, choose **Send**, **Receive** or **Swap** and search by asset, network or address. Select the row for the intended account. On Receive and after a transfer, an available explorer link opens in a separate tab. The explorer receives the selected public address or transaction ID when you open the link. Check the network, sender, recipient, amount and fee before confirming. **Wallets** lets you select a card, drag its left handle or tap the handle to set its position within the group. Use the pencil to rename a wallet or group. To customize a wallet, choose **Change icon**, select a PNG, JPEG or WebP file up to 10 MB, then drag and zoom in the square preview. **Save** sends only the cropped 64 × 64 pixels to the server, which stores a PNG thumbnail in `state.json`. Choose **Reset icon** and save to restore the default. Use the trash icon to delete a wallet or an empty group. For wallet deletion, check the confirmation box and enter the wallet password if prompted. The three dots open group moves, messages and exports. Private key export and message actions use searchable account cards. When verifying a message, you can replace the suggested address with another sender’s address. **Statistics** shows the current wallet’s allocation. **Contacts** and **Networks** manage addresses and endpoints.

On **Import recovery phrase**, choose the word count and type one word per box, or paste the full phrase into any box. The browser checks spellings locally. Only the active word is visible unless you choose **Show all**. **Review addresses** sends the phrase and optional BIP-39 passphrase to the wallet for validation and address review.

The browser uses its own forms and navigation. Enter sensitive information only on a trusted device. Creating a wallet displays its new recovery phrase in the browser for backup. Each seed phrase or private key export requires the wallet password again. Reveal secrets only in private. **Copy** copies the seed words in order, excluding the optional BIP-39 passphrase. Clipboard history can retain them. **Hide seed phrase** masks the words again and **Done** closes the export. A refresh clears the export. Use the local terminal for advanced contract operations and encrypted backups. Browser sessions do not use remembered unlock or debug request logging.

The server accepts one active session at a time. Refreshing the same tab within five seconds keeps the current session and wallet lock state when the browser allows tab storage. The tab uses a one-time code and does not store your wallet password. **An idle tab stays connected and an unlocked wallet stays unlocked.** Lock the wallet before leaving the device unattended. Use **Disconnect** to sign out and lock immediately. Closing the tab can leave the session open for up to five seconds. Quitting or losing the connection also ends the session and locks the wallet. Select **Connect** to start a new session with the wallet locked. The server keeps running until you stop it. If disconnected during a send, check transaction history before retrying.

## Unlock and lock

On Linux or Windows, type the wallet password, press ↓ to focus **Remember me for 24 hours**, then press `Space` to check it and `Enter` to unlock. Reopening the CLI does not extend the deadline. Press uppercase `L` on a main screen to lock and forget it early. While editing text, `L` types a letter. Leave the box unchecked to unlock only for the current run. If the system cannot save the unlock, the wallet still opens for this run. Press `Enter` or `Esc` to dismiss the warning popup.

Use this option only on a trusted account. Other programs running as your user may read the saved password. Linux uses the user keyring. Windows uses Credential Manager for the current sign-in session. Signing out clears the entry. If the CLI is closed when the 24 hours end, it rejects the expired entry and tries to delete it on the next launch.

[Session and data protection](development/PORTFOLIO.md#cli-session-and-data-protection) · [Backup and restore](#protect-and-restore-your-wallets)

## Navigation and shortcuts

| Key | Action |
| --- | --- |
| `↑` / `↓` | Move through a list |
| `Enter` / `Esc` | Open a selection or go back |
| `?` / `Ctrl+F` | Show page shortcuts or search |
| `s` / `w` | On [Receive](#receive-funds), [send](#contacts-and-transfers) or [swap](#swaps) the selected asset |
| `S` / `P` / `N` | Open [Statistics](#portfolio-and-statistics), [Contacts](#contacts-and-transfers), or [Nodes](#nodes-and-explorers) |
| `V` | Hide or show balances |
| `L` | [Lock the wallet and clear remembered access](#unlock-and-lock) |
| `q` | Quit |

Press `h` or Escape from Portfolio to open Wallets. Press Enter or `l` on a wallet to open its Portfolio. Use `N` for Nodes, `S` for Statistics and `P` for Contacts. Press Escape at the top level to leave these pages. Start with `DEBUG=1 gw` to enable `0` for [Debug](development/SETTINGS.md#debug). Press `c` in Wallets, Portfolio overview or Statistics to choose a [display currency](development/SETTINGS.md#display-currency).

In Wallets, use `a` to add a wallet, `g` for groups, `m` to move a wallet, `r` to rename and `e` for [export](#export-keys-and-recovery-phrases) or [messages](#sign-and-verify-messages). See [wallet actions](development/PORTFOLIO.md#cli-wallet-actions) and [deriving another wallet](development/SETUP.md#derive-a-wallet-from-an-existing-wallet).

On Wallets, press `d` to review deletion. Press Enter to confirm deletion. Press Escape to go back without deleting.

In lists and scrollable details, press `Ctrl+U` to move up half a page or `Ctrl+D` to move down half a page. In any editable field, press `Ctrl+U` to clear the field and keep typing. In the seed phrase grid, this clears only the selected word.

- Press `?` on a main page for its shortcuts. On Send, focus Priority or Submit first.
- Press `Ctrl+F` on a main page to search local wallets, addresses, assets, contacts and saved transactions. Use the arrows to read a match.
- Press `V` on a main page to mask balances, totals and personal gains or losses. Press it again to show them. The choice applies to all wallets and persists across locks and restarts. Addresses, market prices and transaction amounts stay visible. Use `L` to lock signing.

## Portfolio and statistics

On Portfolio, use `/` to filter, `p` to pin an asset, `a` to add a chain and `t` to add a token on [eligible networks](CHAINS.md#feature-coverage).

On Statistics (`S`), press `/` to filter the asset tables. Type a symbol, name, network or contract address. Press Enter to finish editing and Escape to clear the filter. The group total and analytics stay unchanged.

Press `a` for full-screen analytics or use a terminal at least 120 columns wide and 20 rows tall to see both panels. Press `w` for the next wallet or `W` for the previous one. Both directions cycle through All wallets. The tables keep showing the group. Press `Tab` to switch from allocation to the largest gains, largest losses and market PnL by wallet. Press `r` to refresh.

On Statistics, press `t` or `T` to cycle forward or backward, or click `24h`, `7d`, `30d`, `90d`, `1y` or `YTD`. Market PnL estimates how the value of your current holdings changed over that period. Purchases and transfers during the period are excluded from the calculation. Portfolio stays on 24h. Within Statistics, `s` and `S` cycle through sort fields in opposite directions. Press `d` to reverse the order. See [how Statistics works](development/PORTFOLIO.md#cli-statistics).

- Press `r` on Portfolio to refresh. To refresh automatically while browsing the overview, set `GEMWALLET_REFRESH_SECONDS` to 30 or more. Automatic balance refresh is off by default. Refreshing queries the configured providers for wallet addresses.
- An increase in a previously observed available balance shows a notice. A balance change alone does not establish the source of funds. Portfolio marks balances and prices that may be stale after five minutes, before a successful refresh or after a fetch failure.

## Nodes and explorers

Press `N` and filter networks with `/`. Press Enter to open a network or select an option. Use `h` or Esc to step back within Nodes. Press Esc at the unfiltered chain list to close Nodes. Check the [network ID](CHAINS.md#evm) when choosing an EVM endpoint. For XMR, see [Monero scanning](#scan-receive-and-send).

## Receive funds

For TON, select the V4R2 or W5 address you funded. Press `A` to review deployment without sending funds. Check the account and estimated fee in GRAM, then confirm or press Esc to cancel. Deployment is optional before your first send. Press `r` to refresh the contract status.

Select an asset in Portfolio and press Enter. Confirm the [network and address type](CHAINS.md) before sharing the QR code or copying the address with `y`. Where supported, `f` fetches additional addresses.

**Balance** includes funds that may be staked, locked or frozen. Check **Available** in the breakdown when planning a payment and allow for fees. Press `s` to send or `w` to [swap](#swaps).

Press `t` on Receive for the selected asset’s [transaction history](development/TRANSACTIONS.md#receive). Each token has its own history, separate from the native coin. Monero history updates from the local scan while unlocked. On other networks, press `f` to share the selected address with its history provider or `a` to check a hash. The wallet saves results locally and shows them on your next visit. Network coverage varies.

On an [EVM network](CHAINS.md#evm), press `e` for [Execute Contract](development/TRANSACTIONS.md#execute-contract) beside Copy Address above the QR code. Enter the contract address and a method signature such as `transfer(address,uint256)`. Press Enter to fill in each argument, or paste raw hex calldata in Method instead. Check the full review before pressing `y` to sign and broadcast. A call can transfer tokens or grant spending permissions even when the native value is zero.

On [other supported networks](development/TRANSACTIONS.md#execution-on-other-networks), press `e` on Receive for **Execute**. The form changes with the network. Review the target, payload, attached funds, fee and permissions. Only use encoded data you can independently verify. Press Esc to edit or `y` to approve.

## Contacts and transfers

Press `P` for Contacts. Use `Ctrl+P` in Send to choose a contact or another wallet’s address on the selected network. Use `Ctrl+S` in Send to save a contact. Review shows the name alongside the full address and any memo or destination tag.

On **Amount** in Send or Swap, press `f` to switch between crypto and fiat. Switching clears the amount. Choose USD, EUR, IDR or JPY with `c` before opening the form. A crypto display currency uses USD for fiat entry. Enter a plain number such as `25.50` and check the crypto amount shown beside it. If the price is stale, refresh Portfolio with `r`. Fees are separate.

Pending transfers and swaps with known hashes resume status checks while their wallet is active. If a broadcast times out, the network may already have accepted the transaction. Press `U` from that wallet's overview to inspect the warning. Verify the sender's activity independently before typing `CHECKED` to permit another submission. Esc keeps the warning. The CLI never automatically resends an uncertain payment. See [submission and recovery](development/TRANSACTIONS.md#submission-checks).

## Swaps

Press `w` from Portfolio or Receive with an unlocked wallet. Move between rows with Up and Down or `j` and `k`. Press Enter or `l` to open a picker, and `/` to filter its choices. Type the amount to pay in crypto or press `f` on Amount for [fiat entry](#contacts-and-transfers). Press F2, F3, or F4 for 25%, 50%, or the maximum available in crypto. The Receive asset picker groups eligible assets by saved wallet. Choose a token under the wallet that should receive it. Clear the slippage field for Auto.

The `[w] Swap` hint is gray when the selected asset has no eligible destination or the wallet cannot sign.

Swap preselects a saved wallet when the receive asset is enabled only in another wallet. Open the Receive wallet picker with `Ctrl+P` or from its row to choose another address on the same network. NEAR Intents, Across, THORChain, Chainflip vault swaps, and Relay direct EVM deposits can quote payouts to another wallet when the route supports it. Review shows the selected wallet and its full receiving address. Origin-chain refunds go to the paying wallet.

The CLI’s Core library asks eligible providers for quotes. Review the estimated and minimum received, select a provider if desired, and open **Review swap**. Check the exact payment, destination, network fee, and any approval before pressing Enter to sign and submit. Expired quotes refresh through the same provider and require another review.

## Protect and restore your wallets

Only one CLI process can open a data directory at a time. For SSH, reattach to the running tmux session or use a separate `--data-dir` for testing.

| Option | Purpose |
| --- | --- |
| `-d`, `--data-dir PATH` | Choose a wallet directory. Overrides `GEMWALLET_DATA_DIR`. The default is `gemwallet` under the platform’s local data directory. |
| `-b`, `--backup FILE` | Write an encrypted archive. |
| `-r`, `--restore FILE` | Restore an archive into the selected directory. |
| `-h`, `--help` | Show command help. |

Close the running wallet before backing it up. Use a new filename for each backup and a new directory for each restore.

```sh
gw -b wallet.gwb
gw -r wallet.gwb -d ./restored
gw -d ./restored
```

The terminal prompts for the wallet password. Watch-only installations ask you to choose a backup password. Archives include encrypted keys, optional passphrases, account paths, contacts, wallet settings and transaction state. They are limited to 128 MiB. Protect the archive and keep the password you used at backup time. Changing the wallet password later leaves older archives unchanged. Keep an offline phrase backup too. Verify restored addresses and recent activity before sending.

## Single-chain recovery

Choose **Import Recovery Phrase** and set Mode to **Singlechain**. On **Chain**, use ← and → to cycle or press `/` to search by name or symbol. Use ↑ and ↓ to select a result and Enter to confirm.

**Import** turns active once the phrase and settings produce a valid address and any required restore height is valid. Move off **Chain** and press Enter to review the address before saving.

For Bitcoin, the wallet keeps your selected address and checks the standard Native SegWit, Legacy-SegWit, Legacy and Taproot addresses for funds after saving. This does not scan every account or address index.

On Polkadot and Kusama, use ← and → on **Scheme** to choose Ed25519 or Sr25519. Ed25519 starts with the chain’s hardened path and uses that default when cleared. Sr25519 starts at the root with an empty path and accepts `//hard` and `/soft` junctions.

Use `Ctrl+U` to clear the suggested path before entering a custom one. Verify the receiving address before continuing. Keep your exact path with your recovery information. The path appears on Receive and is stored as public account information. Enter any passphrase separately.

Examples include `m/44'/60'/0'/0/3` for Ethereum, `m/44'/501'/2'/0'` for Solana and `//account/0` for Substrate. On Bitcoin, use ← and → on **Address type** to fill in the path for Native SegWit (BIP84), Legacy-SegWit (BIP49), Legacy (BIP44) or Taproot (BIP86). You can then edit the account and address indices. Cardano uses the payment path and the same account’s staking key at `2/0`.

[Default paths and address types](CHAINS.md) · [TON contracts](development/SETUP.md#ton-single-chain-phrase-import) · [Starknet contracts](development/SETUP.md#starknet-single-chain-phrase-import)

## Private-key import

Choose **Import Singlechain Private Key**, search for the network with `/` and enter the [key format listed for that network](CHAINS.md#import-formats). Verify the restored address. A private key only restores the account or address forms controlled by that key. Keep the original phrase for other accounts.

[Bitcoin WIF](CHAINS.md#bitcoin-and-bitcoin-blake2b) · [Cardano key pairs](development/PORTFOLIO.md#cli-private-key-import) · [Monero keys](#restore-from-keys)

## Export keys and recovery phrases

In Wallets, select a wallet and press `e` to export the seed phrase or choose an account for private-key export. Re-enter the wallet password to continue.

The seed phrase opens as a numbered, masked grid. Click Show or press `s` to reveal the words and any separate BIP-39 passphrase. Click Hide or press `s` again to mask them. Click Copy seed phrase or press `y` in either state to copy the words in order, separated by spaces, without the passphrase.

For private keys, use ↑/↓ or `j`/`k` to select a key and `y` to copy it. Press `h` or Escape to return to the chain list. Cardano uses separate payment and stake keys for both export and import.

Seed phrase and private-key copying require a local Wayland session with `wl-copy` and GNU `timeout`. The clipboard owner serves one paste for up to 60 seconds. Disable clipboard history and sync before copying. Clipboard managers can retain sensitive content.

## Sign and verify messages

On the Wallets tab, select a wallet and press `e` (Export) for Sign Message or Verify Message. Choose the action and chain before filling in the form. Use ↑ and ↓ to move between fields and Enter to insert a newline in the message or activate Review or Verify. On the signing review, check the signer and exact message, then press Enter to sign. Press Escape to edit.

These actions support EVM personal messages (EIP-191), Solana Ed25519, Stellar SEP-53, NEAR NEP-413, and the Gem XRP message format. Verify Message works while locked and preserves the original message bytes, including spaces and line breaks.

For NEAR, paste a JSON payload with `message`, `recipient`, a 32-byte base64 `nonce`, and an optional `callbackUrl`. Verify using the implicit address or the displayed Ed25519 public key.

Gem XRP message signatures are hex-encoded compact secp256k1 signatures with the recovery byte appended. The signed digest is SHA-256 over the UTF-8 prefix `Gem Wallet XRPL Signed Message v1:\n` (ending in a line feed) followed by the message bytes.

## Monero preview

### Restore from a phrase

To restore a Monero seed, choose **Import Recovery Phrase**, switch Mode to **Singlechain**, and select **Monero (monero)**. Use the arrows on **Phrase Type** to choose BIP-39, Polyseed (16 words), or Monero Legacy (25 words). For BIP-39, match the original wallet’s derivation path and optional passphrase. Enter a restore block height at or before the first payment and verify the receiving address. The wallet encrypts the phrase and supports seed and private key export.

### Restore from keys

To restore a Monero wallet from keys, choose **Import Singlechain Private Key**, select **Monero (monero)**, then enter the private spend key, private view key and restore block height. Use a height at or before the first payment. The importer accepts deterministic mainnet pairs with two 64-character hexadecimal keys.

### Add Monero to a multichain wallet

Unlock and select an existing BIP-39 Multichain wallet. Open Portfolio, press `a` for Add Chain, and check Monero. After the mainnet node check, enter a restore block height or a UTC date in `YYYY-MM-DD` format. Use a restore point at or before your first XMR payment.

### Scan, receive and send

The CLI scans locally while the selected wallet is unlocked and saves completed batches to disk. It resumes from the saved checkpoint when you return to the wallet. Portfolio shows the XMR price from CoinGecko and scan progress, then displays the balance once caught up. Open the XMR row to see the receive address and QR code. A checkmark marks XMR when the scan reaches the node’s current block height. Statistics includes the locally scanned XMR balance for each Monero-enabled wallet and values it at the latest available quote. Press `R` on Receive to rebuild the local balance from a block height or UTC date.

Select Send to enter a Monero mainnet recipient and XMR amount. Review the recipient, amount, and network fee before approving the locally signed transaction. The wallet keeps the signed transaction in its private state for retry and waits for it to settle before preparing another XMR send. Use a Monero daemon you trust for sending, since it supplies funding blocks and decoys for the transaction.

To edit or test the daemon RPC or copy the Cake Wallet explorer URL, select Monero in Nodes & Explorers.

[Back to top](#gem-wallet-cli-guide)
