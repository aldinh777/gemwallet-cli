# Wallets and portfolio

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · **Portfolio** · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

## Wallets

| Key       | Action                                                                                                               |
| --------- | -------------------------------------------------------------------------------------------------------------------- |
| `a`       | Open [setup](SETUP.md) to add, import, watch or derive a wallet                                                      |
| `K` / `J` | Move the selected wallet up or down                                                                                  |
| `r` / `d` | Rename the selected wallet or open its deletion confirmation. Press Enter to confirm deletion. Use Escape to cancel. |
| `g` / `m` | Switch groups or move the wallet to another group                                                                    |
| `p`       | Change the shared password when signing keys exist                                                                   |
| `e`       | Open [export](../CLI.md#export-keys-and-recovery-phrases) and [message actions](../CLI.md#sign-and-verify-messages)  |

Each wallet belongs to one group. Existing wallets start in Main or Inactive. New wallets join the selected group. Selection and membership persist across Wallets, recipient pickers and Statistics. One password covers all groups.

On Wallets or Statistics press `g`. Browse with arrows or `j`/`k`. Enter or `l` switches. Esc or `h` closes.

- `a` creates and switches. `r` renames. Names must be nonempty and unique ignoring case. Esc cancels edits. Renaming preserves pending moves.
- `d` immediately deletes an empty group if another remains. Deleting the selected group selects the next or previous group.
- On Wallets, `m` moves a wallet to an existing or new (`a`) group. Stay in the source group. Moving the current wallet selects the first remaining wallet. Empty groups allow switching or adding wallets.

### CLI private-key import

Bitcoin and Bitcoin BLAKE2b restore Legacy, Nested SegWit, Native SegWit and Taproot from one compressed mainnet WIF. WIF omits address type. Other keys need separate backups or the original phrase.

Bitcoin Cash, Litecoin, Dogecoin, Dash and transparent Zcash accounts also use compressed mainnet WIF. Select the original network and compare the restored address. Bitcoin, Bitcoin BLAKE2b, Bitcoin Cash and Zcash share a WIF prefix.

Cardano base addresses require both [CIP-0005](https://cips.cardano.org/cip/CIP-0005) extended keys. Enter the payment key (`addr_xsk1…`) and stake key (`stake_xsk1…`) in separate fields.

Enable Monero (XMR) and choose a restore point to start multichain scans. Local scanning keeps addresses and view keys out of remote history and balance requests.

For deterministic mainnet import, enter matching private spend and view keys (64 hex characters each). Only the spend key is stored encrypted. Choose a restore block at or before first payment to avoid missing funds. Scanning checks height against the node. Press `R` on Receive to rescan. Statistics uses the latest scan once per address. Pending transfers block sends across wallets sharing the address.

### CLI wallet actions

From Portfolio use `h` or Esc for Wallets. Enter or `l` opens Portfolio. `N` opens Nodes, `S` Statistics, `P` Contacts and `0` Debug (`DEBUG=1 gw`). Esc returns. Debug also accepts `h`. Empty groups return to Wallets.

**Type** shows Multichain or Singlechain. **Derived From** shows Seed Phrase, Address, network private key or sibling source and account number.

Use [remembered access](../CLI.md#unlock-and-lock) only on trusted accounts. Programs running as your user may read the saved password.

[Export](../CLI.md#export-keys-and-recovery-phrases) rechecks the password for every reveal. Verify the selected path, address, network and other networks sharing the key.

Select one key to copy. Phrases and passphrases start masked. Phrase copies always exclude passphrases. Only supported local sessions allow copying. Wayland uses `wl-copy --sensitive --paste-once` for up to 60 seconds. Clipboard managers may ignore the flag. Clear keys with `h` or Esc to return, Enter to close.

Monero verifies the address before displaying separate hexadecimal private spend and view keys.

[Message actions](../CLI.md#sign-and-verify-messages) use the selected chain format. `l` opens, `h` returns. Unlock, check account, format and exact message, then approve with Enter only. Locked verification needs signer, original bytes and signature. NEAR checks full-access keys against the node when signing. Offline verification accepts an implicit address or public key.

## Portfolio and assets

Portfolio groups holdings under an asset. Open a row to see the addresses and networks behind it. The same ticker can appear on more than one network.

`p` pins or unpins a displayed group per wallet. Starred rows lead each table. Native and token pins are independent even for matching tickers.

### Networks and tokens

Tempo uses USDT0 as its default holding. Opening an existing wallet replaces the USD placeholder with USDT0 and keeps other TIP-20 tokens. Chain discovery checks the USDT0 balance. Fee settings stay unchanged.

`a` adds chains only to Multichain wallets.

Press `t` on a supported row for **Add Token**. On Chain cycle enabled networks with ←/→ or search names and tickers with `/`. Enter returns to Address. HyperCore uses DeFi instead.

Press `Ctrl+F` to discover tokens by wallet address. Browse names and contracts or IDs with arrows or `j`/`k`. Space selects, Enter adds and Esc returns to manual entry. Enabled tokens are hidden. Unavailable, partial and empty results are distinct.

| Network                  | Discovery                                                                                               |
| ------------------------ | ------------------------------------------------------------------------------------------------------- |
| Ethereum                 | Blockscout                                                                                              |
| BNB Smart Chain          | Binplorer                                                                                               |
| HyperEVM                 | HyperEVMScan holdings                                                                                   |
| X Layer                  | Selected RPC events from the last ten outgoing transactions. May miss receipts or include spent tokens. |
| Other supported networks | Account asset lists                                                                                     |

### Prices and balances

Native prices use Gem API then CoinGecko where available. Axelar, Bittensor, Internet Computer, Kaspa, Kusama, Monero and Starknet use CoinGecko directly. Bitcoin BLAKE2b uses XBT Live.

DefiLlama fills missing USD token quotes and 24-hour changes on mapped networks. Current prices suffice for valuation. Missing history on any nonzero priced holding hides combined change.

Portfolio and Statistics count spot HYPE once under Native Assets at the native price. Hyperliquid DeFi appears for nonzero balances. It includes HYPE Earn and other tokens’ Spot plus Earn at Hyperliquid prices. Show balance, price, value and available percentage and currency changes. Totals include Earn and deduplicate spot.

See [display currency](SETTINGS.md#display-currency) and [Statistics](#cli-statistics).

## Staking and locked balances

Portfolio includes available, staked, frozen and locked amounts in the total. [Receive](TRANSACTIONS.md#receive) breaks down the selected address whenever any non-available component is nonzero. Send uses the available amount and must account for fees.

For example, a NEAR account with 1 NEAR available and 9 NEAR staked shows a balance of 10 NEAR. A price of $2 gives a $20 total and $2 available before fees.

The CLI [requests staking balances on selected networks](../CHAINS.md#feature-coverage). It has no delegation or unstaking form. Core’s [stake service](../../core/gemstone/src/services/stake) is a separate integration surface.

## CLI statistics

`S` opens group Statistics. Refresh on first visit, after address or asset changes, on group switch (`g`) or manually (`r`). This read-only view skips discovery and unrequested balances. Unsupported Gem API assets leave other prices usable.

- Count each address once per network. Fetch the union of enabled contracts. Combine available, staked, frozen and locked balances. Use Portfolio’s DeFi rules. Merge native ETH and HYPE across networks, preferring Ethereum and HyperEVM prices respectively.
- **Accounts Tracked** counts unique network addresses returning native balances. The spinner becomes a check on success or a cross for incomplete updates.
- Tables show combined balances, prices, values and percentage and currency changes. Totals include priced holdings only.

| Key         | Action                                                                                                                                                     |
| ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/`         | Filter tables by symbol, name, network or token ID. Network matches include combined native rows. Summary and analytics stay unchanged.                    |
| Enter / Esc | Finish search, then open details / return to matches, then clear filter                                                                                    |
| `s` / `S`   | Cycle value, price, P&L percentage and P&L amount forward/backward                                                                                         |
| `d`         | Reverse sort. Missing values stay last.                                                                                                                    |
| `t` / `T`   | Cycle 24h, 7d, 30d, 90d, 1y and YTD in overview or details. Click to select. Starts at 24h and remembers the session selection. Portfolio always uses 24h. |
| `a` / Tab   | Toggle full-screen analytics / switch Allocation and Performance                                                                                           |
| `w` / `W`   | Cycle all or individual wallets in analytics only                                                                                                          |

Click or Enter opens full-precision balance, price, value and changes. Enabled wallets appear by descending balance, unavailable last.

### Analytics

At 120×20 or larger, analytics appear beside tables. Full screen works at any size. Masking hides the breakdown. Include priced native assets and tokens, excluding the separate DeFi table. Show up to ten assets by value. Combine overflow in Others.

**Allocation** shows top-three concentration, weights and available, staked and locked or frozen shares. Monero uses locally scanned spendable funds. Shared addresses count per wallet and once per group, so wallet shares can exceed 100% in total.

**Performance** ranks best and worst percentage returns and up to five gains and five losses by currency contribution. Exclude unavailable returns from coverage and flat positions from gain/loss lists. Wallet P&L lists largest wallets first. Missing conversion or position history yields a dash.

### Market P&L

Compare today’s quantities at current and opening prices. Ignore cost basis and cash flows. No snapshots or transaction history required. Longer ranges use hourly UTC cutoffs. 1y spans 365 days. YTD starts January 1 at 00:00 UTC.

- Batch historical USD prices through DefiLlama. Manual refresh clears the in-memory cache.
- Hyperliquid DeFi uses spot candle opens along the current USDC route, with four-hour candles for older dates.
- XBT Live supplies Bitcoin BLAKE2b. Without a nearby price, use the UTC date’s opening price (“XBT daily open”). No prelisting prices.
- Convert crypto at the same cutoff and fiat at the last available ECB rate. Missing history for a nonzero priced holding shows `—` for asset and total P&L. Current values remain visible unless masked.

## CLI session and data protection

One instance locks the directory. Show changes only after successful writes. Password changes stage and verify encrypted keys and passphrases. Restart discards incomplete preparation or finishes committed replacement before opening wallets. Reset checks both stores and reports read or deletion failures.

The [balance mask](../CLI.md#navigation-and-shortcuts) replaces quantities, converted values, totals and personal gains or losses with `****` across wallets and groups. Navigation and background updates continue. Asset names, prices, addresses, history, payment amounts and fees stay visible. Max can reveal the available amount. Narrow terminals show three columns and stack address details below networks.

[Backup and restore](../CLI.md#protect-and-restore-your-wallets) covers local state and both keystores. The CLI authenticates the archive and checks keys before publishing the restored directory. Existing directories and backup files cannot be overwritten.

Refresh can flag increased available balances, incomplete or failed updates and data five minutes old. Set `GEMWALLET_REFRESH_SECONDS` ≥ 30 for automatic refresh while Portfolio overview is visible.

## Retired networks

[Local storage](../../session/src/storage.rs) recognizes historical identifiers for Fantom, Noble, Sei, Abstract, ZetaChain, Blast, World and MAYAChain. The archived state is separate from the encrypted wallet backup. Sei EVM has its own identifier and remains available.

For Blast, World Chain and MAYAChain, upgrades archive old state in the wallet data directory and keep encrypted keystores intact. Retired accounts, dedicated wallets and cached activity disappear from active use.

| Network     | Archive                                        | Additional removals                 |
| ----------- | ---------------------------------------------- | ----------------------------------- |
| Blast       | `state.before-blast-removal.<digest>.json`     | —                                   |
| World Chain | `state.before-world-removal.<digest>.json`     | Node settings                       |
| MAYAChain   | `state.before-mayachain-removal.<digest>.json` | Node settings and contact addresses |
