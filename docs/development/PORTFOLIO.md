# Wallets and portfolio

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · **Portfolio** · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

Wallet groups determine which accounts appear in Statistics. A portfolio shows the holdings of one wallet.

<details>
<summary>On this page</summary>

- [Wallets](#wallets)
- [Portfolio and assets](#portfolio-and-assets)
- [Staking and locked balances](#staking-and-locked-balances)
- [CLI statistics](#cli-statistics)
- [CLI session and data protection](#cli-session-and-data-protection)
- [Retired networks](#retired-networks)

</details>

## Wallets

| Key | Action |
| --- | --- |
| `a` | Open [setup](SETUP.md) to add, import, watch or derive a wallet |
| `K` / `J` | Move the selected wallet up or down |
| `r` / `d` | Rename the selected wallet or open its deletion confirmation. Press Enter to confirm deletion. Use Escape to cancel. |
| `g` / `m` | Switch groups or move the wallet to another group |
| `p` | Change the shared password when signing keys exist |
| `e` | Open [export](../CLI.md#export-keys-and-recovery-phrases) and [message actions](../CLI.md#sign-and-verify-messages) |

Each CLI wallet belongs to one named group. Existing wallets start in Main and previously inactive wallets start in Inactive. New wallets join the selected group. The selected group and wallet membership persist across restarts. The Wallets list, wallet recipient pickers and Statistics use the same selected group. The global password still covers all stored wallets.

On Wallets or Statistics, press `g` to open the group list. Use the arrows or `j` and `k`, then Enter or `l` to switch. Press `a` to create and switch to a group or `r` to rename the highlighted group. Press Escape while creating or renaming a group to return to the list with the same group highlighted. Saving a rename also returns to the list. Both actions preserve a pending wallet move. Names must be nonempty and unique regardless of case. Escape or `h` closes the list.

Press `d` in the group list to delete the highlighted group immediately. Only empty groups can be deleted, and at least one group must remain. Deleting the current group selects the next group or the previous one if it was last.

On Wallets, press `m` to move the highlighted wallet to another group. Choose a destination or press `a` to create one. The source group stays selected. Moving the current wallet selects the first remaining wallet. An empty group still lets you switch groups or add a wallet.

### CLI private-key import

For Bitcoin and Bitcoin BLAKE2b, import a compressed mainnet WIF to restore the Legacy, Nested SegWit, Native SegWit and Taproot addresses for that one key. WIF does not record which address type was used. Other keys from the original wallet still require their own backups or the original Secret Phrase.

Bitcoin Cash, Litecoin, Dogecoin, Dash and transparent Zcash accounts also use compressed mainnet WIF. Select the original network and compare the restored address. Bitcoin, Bitcoin BLAKE2b, Bitcoin Cash and Zcash share a WIF prefix.

Cardano base addresses require both [CIP-0005](https://cips.cardano.org/cip/CIP-0005) extended keys. Enter the payment key (`addr_xsk1…`) and stake key (`stake_xsk1…`) in separate fields.

Monero appears in network searches under Monero and XMR. A multicoin wallet starts scanning only when you enable Monero and choose a restore point. The wallet scans blocks locally and keeps its Monero address and view key out of remote balance and history requests.

Select Monero (monero) to import a standard deterministic mainnet wallet using its private spend key, private view key and restore block height. Both keys must be 64 hexadecimal characters. The CLI checks that the view key matches the spend key before saving the spend key in the encrypted keystore. Choose a block at or before the first payment. A later block can miss earlier payments. The restore height is checked against the node at scan time. Press `R` on Receive to rescan. Statistics counts each Monero address once using the latest scan, and a pending transfer blocks new sends from the same address across wallets.

### CLI wallet actions

From Portfolio overview, press `h` or Escape to open Wallets. Press Enter or `l` on a wallet to open its Portfolio. The footer shows `N` for Nodes, `S` for Statistics and `P` for Contacts. Starting with `DEBUG=1 gw` adds `0` for Debug. At the top level of Nodes, Statistics and Contacts, press Escape to return to the main page you came from. Debug also accepts `h`. If the selected group is empty, Back opens Wallets.

In the Wallets table, **Type** shows **Multichain** or **Singlechain**. **Derived From** shows **Seed Phrase**, **Address**, or the network followed by **Private Key**, such as **Bitcoin Private Key** or **TON Private Key**. A sibling wallet shows the source wallet name and account number there.

On Linux or Windows, type the wallet password, press ↓ to focus **Remember me for 24 hours**, then press `Space` to check it and `Enter` to unlock. Reopening the CLI does not extend the deadline. Press uppercase `L` on a main screen to lock and forget it early. While editing text, `L` types a letter. Leave the box unchecked to unlock only for the current run. If the system cannot save the unlock, the wallet still opens for this run. Press `Enter` or `Esc` to dismiss the warning popup.

Use this option only on a trusted account. Other programs running as your user may read the saved password. Linux uses the user keyring. Windows uses Credential Manager for the current sign-in session. Signing out clears the entry. If the CLI is closed when the 24 hours end, it rejects the expired entry and tries to delete it on the next launch.

The Wallets tab opens with the active wallet highlighted in its current position. The Wallets tab puts seed phrase and account private-key export under Export. The user re-enters the wallet password before either secret is revealed. Account export uses the selected account's derivation path and shows the network, address, and any other wallet networks that share the key.

On the private-key screen, click a key or use Up/Down or `j`/`k` to select it. Click the copy button or press `y` to copy just the selected value. Seed phrase export always opens with the numbered grid and any BIP-39 passphrase masked. Click Show or Hide or press `s` to toggle visibility. In either state, click Copy seed phrase or press `y` to copy all the words in order without the separate BIP-39 passphrase. The CLI requests one paste on the local Wayland clipboard using `wl-copy --sensitive --paste-once` with a 60-second timeout. Clipboard managers can ignore the sensitive flag. The CLI disables secret copying outside supported local sessions. Press `h` or Escape to clear the keys and return to the selected account in the chain list. A fresh password check is required to reveal a key again. Enter clears the keys and closes the screen.

An enabled Monero account appears under Export Private Key. After password verification, the wallet verifies the keys against the selected Monero address and shows the private spend key and private view key separately in hexadecimal.

Choose Sign Message or Verify Message in Export (`e`), then select the chain. The form opens with that chain’s signature format. Up and Down move between fields. Enter adds a newline in the message or activates the focused action. Use `l` to open a menu item or activate Review or Verify and `h` to go back. Only Enter approves the signature on the final review. Signing requires an unlocked wallet and a review of the account, signature format, and exact message before the user approves. Verification uses only the claimed signer, original message, and signature and is available while locked. Both actions support EVM personal messages, Solana Ed25519, Stellar SEP-53, NEAR NEP-413, and the Gem XRP message format. NEAR signing checks the selected account’s full-access key against the configured node. Offline NEAR verification checks the signature against an implicit address or a supplied public key. Spaces and line breaks are part of the message.

## Portfolio and assets

Portfolio groups holdings under an asset. Open a row to see the addresses and networks behind it. The same ticker can appear on more than one network.

Press `p` on a Portfolio row to pin or unpin it for the selected wallet. A star marks pinned rows. Pinned rows come first within each table — Native Assets, Contract Tokens and Hyperliquid DeFi. A pin follows the displayed group across its holdings. Native coins and contract tokens with the same symbol can be pinned independently.

### Networks and tokens

In Portfolio, **Add Chain** is available for Multichain wallets. In Singlechain wallets, **Add Chain** is gray and `a` has no effect.

In Portfolio, **Add Token** is gray when the selected row has no network that supports custom tokens. When it is available, pressing `t` opens the token form on a supported network from that row. On Chain, use ← and → to cycle through enabled token networks or press `/` to search by name or ticker. Press Enter to select a match and return to Address. HyperCore holdings appear in DeFi and are excluded from custom token entry. Press `Ctrl+F` in Add Token to find tokens for the displayed wallet address on the selected network. The picker shows names and contract addresses or token IDs. Ethereum uses Blockscout, BNB Smart Chain uses Binplorer, and HyperEVM uses the holdings shown by HyperEVMScan. On X Layer, the selected RPC node supplies transfer events involving the address from its last ten outgoing transactions. This can include tokens already sent away and miss incoming transfers. Other supported networks use their account asset lists. Already enabled tokens are omitted. Use the arrow keys or `j` and `k` to move, Space to check tokens and Enter to add the selection. Esc returns to manual entry. The picker distinguishes unavailable discovery, incomplete results and an empty scan.

### Prices and balances

Portfolio and Statistics skip Gem API for Axelar, Bittensor, Internet Computer, Kaspa, Kusama, Monero and Starknet. CoinGecko supplies their native prices. Bitcoin Blake2b uses XBT Live. For other networks, the CLI tries Gem API first and checks CoinGecko for missing native prices where available.

When a token has no usable USD quote, the CLI requests its price and 24-hour change from DefiLlama where the network has a provider mapping. If a provider returns only a current price, the CLI still shows the balance value. A nonzero priced holding with missing history makes the combined change unavailable.

Portfolio and Statistics count spot HYPE only in Native Assets, using the native price and its change over the selected period. Hyperliquid DeFi shows only Earn for HYPE and combines Spot and Earn for other tokens. The table appears below Native Assets and Contract Tokens when any of those DeFi balances is nonzero. Each DeFi token shows its balance, the current Hyperliquid price, and the balance value. When a reference price is available for the period, the price shows the percentage change and the balance value shows the change in the selected display currency. The portfolio total counts each spot balance once and includes Earn supply.

For non-spendable balances, see [staking and locked funds](#staking-and-locked-balances). For conversions, see [display currency](SETTINGS.md#display-currency). [Statistics](#cli-statistics) explains the time ranges and when a change is unavailable.

## Staking and locked balances

Portfolio includes available, staked, frozen and locked amounts in the total. [Receive](TRANSACTIONS.md#receive) breaks down the selected address whenever any non-available component is nonzero. Send uses the available amount and must account for fees.

For example, a NEAR account with 1 NEAR available and 9 NEAR staked shows a balance of 10 NEAR. A price of $2 gives a $20 total and $2 available before fees.

The CLI [requests staking balances on selected networks](../CHAINS.md#feature-coverage). It has no delegation or unstaking form. Core’s [stake service](../../core/gemstone/src/services/stake) is a separate integration surface.

## CLI statistics

Press `S` to open Statistics. Balances and prices refresh on the first visit of the session and when returning after wallet addresses or enabled assets change. Press `r` to refresh manually. Press `g` to switch groups and refresh the totals. Statistics uses only wallets in the selected group, the addresses on their enabled networks and the contract tokens enabled in that wallet’s Portfolio. Shared addresses fetch the combined set of enabled contracts once per network. The summary shows the total value of priced balances in the selected currency and their market PnL over the selected period when market changes are available. Hyperliquid DeFi uses the same balances and current prices as Portfolio across wallets in that group. Spot HYPE counts only in Native Assets. The Native Assets and Contract Tokens tables show each asset’s combined balance, current price with its percentage change over the selected period, and value with its change in the selected currency. Combined balances include available, staked, frozen and locked amounts. Native ETH across networks shares one row and prefers the Ethereum price. Native HYPE across HyperCore and HyperEVM shares one row and prefers the HyperEVM price. The same address on the same network counts once in the combined balance.

On the Statistics overview, press `/` to filter native assets, contract tokens and DeFi holdings as you type. Search by symbol, asset name, network or token ID. A matching network includes its combined native asset row. The summary and analytics keep their original scope. Press Enter to finish editing, then Enter on a matching asset to open its details. Escape returns from details to the filtered list. Press Escape again to clear the filter.

At 120 columns and 20 rows or larger, Statistics shows portfolio analytics beside the group tables. Press `a` to open or close full-screen analytics at any size. Press `w` to cycle forward or `W` to cycle backward through All wallets and the individual wallets in the group. Only the analytics panel follows this selection. It includes priced native assets and contract tokens, excludes the separate Hyperliquid DeFi table and shows up to ten individual assets by value. Others combines all remaining assets, including any that do not fit in a short terminal. Balance masking hides the entire breakdown.

Allocation shows the share of the three largest positions, asset weights and the available, staked and locked or frozen portions of priced holdings. Monero uses locally scanned spendable funds for available value. In group view the largest wallets are shown as shares of the deduplicated group value. Wallets with shared addresses can overlap and total more than 100%.

Press `Tab` to switch to Performance. The selected range controls the best and worst percentage returns and two separate lists of market PnL contributions. Largest gains and Largest losses each show up to five positions, ranked by the size of the gain or loss in the display currency. Flat positions appear in neither list. The coverage count excludes unavailable returns from the ranking. Wallet PnL shows the market change and percentage for each wallet’s priced holdings, largest wallets first. A dash means the change is unavailable for at least one priced position or the currency conversion. Press `w` or `W` to isolate any wallet, including those below the visible rows. Shared addresses contribute to each wallet independently and only once to the group total. Neither view requires recorded portfolio snapshots or transaction history.

Press `t` or `T` in the summary or asset detail to cycle forward or backward through 24h, 7d, 30d, 90d, 1y and YTD. Click a range to select it. Yellow marks the active range. Statistics starts at 24h and keeps the selection for the session. Portfolio always uses 24h.

Market PnL compares the current quantity at today's prices with that same quantity at the start of the selected range. It does not track purchase costs or cash flows. Longer ranges use hourly UTC reference times, with 1y covering 365 days and YTD starting January 1 at 00:00 UTC. Statistics requests historical USD prices from DefiLlama in batches of asset identifiers and caches them in memory. Hyperliquid DeFi uses the opening prices of spot candles along the same path to USDC as the current price. Older dates use four-hour candles. XBT uses the Bitcoin BLAKE2b series from XBT Live. If no nearby point exists, Statistics uses the opening price for that UTC date and shows “XBT daily open”. Dates before the first listing have no market price. A manual refresh clears the cache. Crypto display currencies use their USD reference price at the same cutoff. Fiat conversions use the last available ECB reference rate at the cutoff. If a nonzero priced holding lacks history, its PnL and the combined PnL show `—`. Current balances and prices stay visible unless masked.

The summary’s **Accounts Tracked** count shows how many unique network addresses returned a native balance in the current refresh. A spinner stays beside the count until the refresh finishes, then shows a check mark or a cross if any updates were unavailable. On the Statistics overview, press `s` to cycle forward or `S` to cycle backward through value, price, PnL percentage, and PnL amount for the selected range. The selected sort type is yellow. Press `d` to reverse the sort direction. Assets with a missing sort value appear last.

Clicking an asset or pressing Enter opens its detail. The detail shows the combined balance at full asset precision, the price with its change over the selected range, and the value in the selected currency with its PnL. A table lists balances and converted values only for wallets with that asset enabled, ordered from highest to lowest balance with unavailable balances last. Esc returns to the asset list. The tab is read-only. It skips token discovery and ignores unrequested balances. Missing prices and incomplete refreshes are visible in the tab. If Gem API identifies an unsupported asset in a price batch, the remaining assets still get a price update.

## CLI session and data protection

One running CLI holds the data directory until exit. Changes to saved wallet state are reflected in the terminal after the write succeeds. A password change prepares and verifies encrypted copies of the wallet keys and optional passphrases. A restart discards unfinished preparation or completes a committed replacement before opening the wallets. Reset checks both keystores first and reports unreadable entries or failed deletions.

Press `V` on a main page to mask asset quantities, converted values, totals and personal gains or losses with `****`. Navigation and background updates continue. Press `V` again to reveal balances. The setting applies to all wallets and groups and persists across locks and restarts.

Asset names, market prices, addresses, transaction history, payment amounts and fees remain visible. Choosing Max can reveal the available amount in the payment form.

Press `?` for page shortcuts and `Ctrl+F` to find local wallets, addresses, assets, contacts and saved transactions. Narrow terminals show a three-column portfolio and stack the address details below the network list.

Use `gw --backup FILE` to create an encrypted snapshot of local wallet state and both keystores. Restore with `gw --restore FILE --data-dir NEW_DIRECTORY` and the password used at backup time. The CLI authenticates the archive and checks the keys before publishing the restored directory. It refuses to replace existing directories or backup files.

A refresh can report an increase relative to an earlier available balance. The CLI warns about unrefreshed data, failed requests and balances or prices five minutes old. To refresh periodically while the portfolio overview is visible, set `GEMWALLET_REFRESH_SECONDS` to at least 30.

## Retired networks

[Local storage](../../session/src/storage.rs) recognizes historical identifiers for Fantom, Noble, Sei, Abstract, ZetaChain, Blast, World and MAYAChain. The archived state is separate from the encrypted wallet backup. Sei EVM has its own identifier and remains available.

When opening saved state from a version with Blast support, the CLI archives the old state as `state.before-blast-removal.<digest>.json` in the wallet data directory. Blast entries disappear from the active wallet list and caches. The migration leaves the encrypted keystore files in place.

World Chain is retired in Core and the CLI. On upgrade the CLI archives the old state as `state.before-world-removal.<digest>.json` and removes World Chain accounts, cached activity, and node settings from active use. Wallets dedicated to World Chain disappear from the wallet list. The migration keeps their encrypted keystore files in place.

MAYAChain is retired in Core and the CLI. On upgrade the CLI archives the old state as `state.before-mayachain-removal.<digest>.json` and removes MAYAChain accounts, contact addresses, cached activity, and node settings from active use. Wallets dedicated to MAYAChain disappear from the wallet list. The migration keeps their encrypted keystore files in place.

[Back to top](#wallets-and-portfolio)
