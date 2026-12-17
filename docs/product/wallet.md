# Wallet

The home screen and the wallets themselves: what the selected wallet holds and is worth, the way into every action, and switching, pinning and managing wallets.

## Wallet screen

```mermaid
flowchart LR
    A[Wallet opens from what is stored] --> B[Name, total, actions, asset rows, banner]
    B --> C[Prices arrive live]
    B --> D[Pull to refresh] --> E[Balances, new tokens, transactions and NFTs, all at once]
    B --> F[Search] --> G[Assets, perpetuals and NFTs, grouped] --> H[Add a missing asset]
    B --> I[Tap an asset] --> J[Asset screen]
```

1. The screen opens instantly with what the app already knows: wallet name, total with its 24h change, the action buttons, the asset rows with balance, price and value, and any banner.
2. Press `p` on a Portfolio row to pin or unpin it for the selected wallet. A star marks pinned rows. Pinned rows come first within each table — Native Assets, Contract Tokens and Hyperliquid DeFi. A pin follows the displayed group across its holdings. Native coins and contract tokens with the same symbol can be pinned independently.
3. Send, Receive and Buy show for every wallet that can sign, and Swap where a swap is possible.
4. Pull-to-refresh fetches balances, discovers new tokens, and loads new transactions and NFTs, all as separate requests at the same time.
5. One search covers assets, perpetuals and NFTs, grouped, and an asset the wallet does not have can be added from the result.

| When | Expected | Why |
|---|---|---|
| Several banners apply | the wallet and asset screens show at most one, the most important; closing it brings up the next | |
| The wallet's key no longer has full control of a network account | a non-dismissible warning; actions for the affected account are unavailable | the wallet must refuse transactions it cannot authorize |
| The wallet is watch-only | a notice instead of buttons, on the wallet and asset screens and in an empty transaction list; a link to receive, buy, sell or swap opens nothing and a payment link says it is not supported; no account-control warning | it holds no key that could lose control |
| The asset is a native coin | it is titled by its network | |
| The wallet has no address on a network | none of that network's assets are listed | a network without an address has nothing to send, receive or refresh |
| The user hides balances | one switch hides them everywhere | |
| Prices change | they arrive live, with no timer | |
| The user switches wallet | the screen is rebuilt for the new wallet | |
| NFTs answer after the rest of a refresh | the loading row and the pull-to-refresh spinner end without them, and Collections appears when they arrive | a slow NFT lookup never holds back balances, tokens or transactions |
| Search finds more assets than its preview shows | the Assets header opens the full list, also when some of the found assets are pinned | pinned rows share the fetched window, so they count toward more |
| A native asset has staked, frozen or locked balances | the CLI portfolio shows each nonzero amount on its own line, includes them in the converted balance and the portfolio total, and keeps the previous amounts visible with a loading indicator until staking data returns | those funds are not available to send |

Press `c` on Wallets, Portfolio overview, or Statistics to choose the global display currency. Use `j`/`k` or the arrow keys to move through the Fiat and Tokens groups. Press `/` to search, then Enter or Esc to return to the filtered list. Press Enter in the list to select a currency. Tokens include active assets across local wallets. Native ETH has one display-currency entry across Ethereum and its supported networks. When native Bitcoin is active, `sat` appears directly below BTC and uses the same USD quote at 100,000,000 sat per BTC. Hyperliquid DeFi positions are excluded from the picker. USD is the default. EUR, IDR, and JPY use units per USD, and active cryptocurrencies use their individual USD prices. The choice persists across restarts. A missing exchange rate leaves converted values unavailable. Prices, balances, and market gains or losses use the selected unit. The CLI compares the value of today's holdings in that currency now and at the start of the selected period. Holding one BTC gives zero market PnL in BTC or sats. An asset that falls less than BTC gains value in BTC. Group totals compare the combined values at both times. Gains are green, losses are red, and a flat change is muted. A dash means the required price history is unavailable. For EUR, IDR, and JPY the CLI uses daily ECB reference rates from [Frankfurter](https://frankfurter.dev/). Portfolio and Statistics label the result as an estimate and show the FX dates used. The CLI uses the latest published rate for current values and estimates which rate was available at the start of the period using a 15:00 UTC publication cutoff. On weekends and holidays the same rate can apply to both dates. If a refresh fails, the last loaded conversion stays visible with its date and PnL shows a dash.

Portfolio and Statistics count spot HYPE only in Native Assets, using the native price and its change over the selected period. Hyperliquid DeFi shows only Earn for HYPE and combines Spot and Earn for other tokens. The table appears below Native Assets and Contract Tokens when any of those DeFi balances is nonzero. Each DeFi token shows its balance, the current Hyperliquid price, and the balance value. When a reference price is available for the period, the price shows the percentage change and the balance value shows the change in the selected display currency. The portfolio total counts each spot balance once and includes Earn supply.

On Receive, the chain list and address details show the total of available, staked, frozen and locked funds for each address. When any funds are staked, frozen or locked, the details show the available amount and each nonzero component on separate rows, with the token amount and its value in the selected currency. Press `s` to open Send with the selected address and network. Send uses only the available amount. Enter and `l` stay on Receive.

In Portfolio, **Add Token** is gray when the selected row has no network that supports custom tokens. When it is available, pressing `t` opens the token form on a supported network from that row. Press `Ctrl+F` in Add Token to find tokens for the displayed wallet address on the selected network. The picker shows names and contract addresses or token IDs. Ethereum uses Blockscout, BNB Smart Chain uses Binplorer, and HyperEVM uses the holdings shown by HyperEVMScan. On X Layer, the selected RPC node supplies transfer events involving the address from its last ten outgoing transactions. This can include tokens already sent away and miss incoming transfers. Other supported networks use their account asset lists. Already enabled tokens are omitted. Use the arrow keys or `j` and `k` to move, Space to check tokens and Enter to add the selection. Esc returns to manual entry. The picker distinguishes unavailable discovery, incomplete results and an empty scan.

In Portfolio, **Add Chain** is available for Multichain wallets. In Singlechain wallets, **Add Chain** is gray and `a` has no effect.

Asset logos and charts follow the shared [Asset logos](../PRODUCT.md#asset-logos) and [Charts](../PRODUCT.md#charts) sections.

Portfolio and Statistics use Gem API prices first. When a token has no usable USD quote, the CLI requests its price and 24-hour change from DefiLlama by network and contract address. If a provider returns only a current price, the CLI still shows the balance value. A nonzero priced holding with missing history makes the combined change unavailable.

## CLI statistics

Press `S` to open Statistics. Balances and prices refresh on the first visit of the session and when returning after wallet addresses or enabled assets change. Press `r` to refresh manually. Press `g` to switch groups and refresh the totals. Statistics uses only wallets in the selected group, the addresses on their enabled networks and the contract tokens enabled in that wallet’s Portfolio. Shared addresses fetch the combined set of enabled contracts once per network. The summary shows the total value of priced balances in the selected currency and their market PnL over the selected period when market changes are available. Hyperliquid DeFi uses the same balances and current prices as Portfolio across wallets in that group. Spot HYPE counts only in Native Assets. The Native Assets and Contract Tokens tables show each asset’s combined balance, current price with its percentage change over the selected period, and value with its change in the selected currency. Combined balances include available, staked, frozen and locked amounts. Native ETH across networks shares one row and prefers the Ethereum price. Native HYPE across HyperCore and HyperEVM shares one row and prefers the HyperEVM price. The same address on the same network counts once in the combined balance.

Press `t` or `T` in the summary or asset detail to cycle forward or backward through 24h, 7d, 30d, 90d, 1y and YTD. Click a range to select it. Yellow marks the active range. Statistics starts at 24h and keeps the selection for the session. Portfolio always uses 24h.

Market PnL compares the current quantity at today's prices with that same quantity at the start of the selected range. It does not track purchase costs or cash flows. Longer ranges use hourly UTC reference times, with 1y covering 365 days and YTD starting January 1 at 00:00 UTC. Statistics requests historical USD prices from DefiLlama in batches of asset identifiers and caches them in memory. Hyperliquid DeFi uses the opening prices of spot candles along the same path to USDC as the current price. Older dates use four-hour candles. XBT uses the Bitcoin BLAKE2b series from XBT Live. If no nearby point exists, Statistics uses the opening price for that UTC date and shows “XBT daily open”. Dates before the first listing have no market price. A manual refresh clears the cache. Crypto display currencies use their USD reference price at the same cutoff. Fiat conversions use the last available ECB reference rate at the cutoff. If a nonzero priced holding lacks history, its PnL and the combined PnL show `—`. Current balances and prices stay visible unless masked.

The summary’s **Accounts Tracked** count shows how many unique network addresses returned a native balance in the current refresh. A spinner stays beside the count until the refresh finishes, then shows a check mark or a cross if any updates were unavailable. On the Statistics overview, press `s` to cycle forward or `S` to cycle backward through value, price, PnL percentage, and PnL amount for the selected range. The selected sort type is yellow. Press `d` to reverse the sort direction. Assets with a missing sort value appear last.

Clicking an asset or pressing Enter opens its detail. The detail shows the combined balance at full asset precision, the price with its change over the selected range, and the value in the selected currency with its PnL. A table lists balances and converted values only for wallets with that asset enabled, ordered from highest to lowest balance with unavailable balances last. Esc returns to the asset list. The tab is read-only. It skips token discovery and ignores unrequested balances. Missing prices and incomplete refreshes are visible in the tab. If Gem API identifies an unsupported asset in a price batch, the remaining assets still get a price update.

Press `0` to open Debug. Press `a` for all session logs, `i` for informational logs, or `e` for errors. Use the mouse wheel or up and down arrows to scroll and the left and right arrows to read long lines. Statistics logs identify the network and operation that failed. Price errors identify the pricing provider and whether the request failed or the provider omitted the quote. Provider errors include HTTP status or JSON-RPC code when available. Logs are kept in memory for the current session.

## Balances

```mermaid
sequenceDiagram
    participant Screen as Wallet screen
    participant App
    participant Chain as Each network
    Screen->>App: refresh
    par every network at once
        par coin
            App->>Chain: coin balance
        and staking
            App->>Chain: staking balance
        and tokens
            App->>Chain: token balances
        and earn
            App->>Chain: earn balances
        end
        App-->>Screen: that network's rows update as soon as it has answered
    end
```

1. A refresh asks every network at the same time; on each network the coin, staking, token and earn balances are separate requests.
2. Each network updates all its rows at once, as soon as it has answered.

| When | Expected | Why |
|---|---|---|
| Networks answer at different speeds | the fastest network shows first | the fastest answer is never held back by the slowest |
| A row did not change | it is not touched | |
| One balance request fails | the other balances of that network still update | a failing request holds nothing back |
| A network or balance fails or does not answer | it keeps its last values on screen; there is no "unknown" state | |

## Wallets

Each CLI wallet belongs to one named group. Existing wallets start in Main and previously inactive wallets start in Inactive. New wallets join the selected group. The selected group and wallet membership persist across restarts. The Wallets list, wallet recipient pickers and Statistics use the same selected group. The global password still covers all stored wallets.

On Wallets or Statistics, press `g` to open the group list. Use the arrows or `j` and `k`, then Enter or `l` to switch. Press `n` to create and switch to a group or `r` to rename the highlighted group. Press Escape while creating or renaming a group to return to the list with the same group highlighted. Saving a rename also returns to the list. Both actions preserve a pending wallet move. Names must be nonempty and unique regardless of case. Escape or `h` closes the list.

Press `d` in the group list to delete the highlighted group immediately. Only empty groups can be deleted, and at least one group must remain. Deleting the current group selects the next group or the previous one if it was last.

On Wallets, press `m` to move the highlighted wallet to another group. Choose a destination or press `n` to create one. The source group stays selected. Moving the current wallet selects the first remaining wallet. An empty group still lets you switch groups or add a wallet.

Switch between wallets, pin the ones used most, and manage a wallet: name, avatar, its Secret Phrase or Private Key, and delete.

```mermaid
flowchart LR
    A[Wallet] --> B[Show Secret Phrase] --> C[Authenticate] --> D[Security reminders] --> E[Words shown]
    A --> K[Show Private Key] --> L[Security reminders] --> M[Select account] --> N[Authenticate] --> O[Key shown]
    A --> F[Delete] --> G[Confirm] --> H[Authenticate] --> I[Removed] --> J[Next wallet selected]
```

1. Wallets lists "Create a New Wallet", "Import an Existing Wallet", then every wallet with its avatar, name and "Multichain" or its address; the current one has a checkmark.
2. Tapping another wallet selects it; a long press pins it into a "Pinned" section above the rest.
3. A wallet's screen edits the name and sets an avatar from an emoji or one of its own NFTs.
4. A wallet's screen has a Backup section with "Show Secret Phrase", or "Show Private Key" for a wallet imported from a key, and for a Secret Phrase wallet an Advanced section with "Show Private Key" for one of its accounts.
5. "Show Private Key" under Advanced opens the same security reminders, worded for one exported account key (the Secret Phrase still backs it up, so losing the key loses nothing; theft is the risk), then the account list (network and short address, in the same network order on both apps) under a neutral note that the Secret Phrase already backs these accounts up, then the key with a Copy button; a wallet with one exportable account skips the list.
6. Delete removes everything the wallet owned on the device.

| When | Expected | Why |
|---|---|---|
| Wallets are listed | Multichain first, then single-network, then watch-only | |
| Any wallet picker opens (WalletConnect, Rewards) | the same Pinned section | |
| The user edits the name | it is saved as typed; a blank name keeps the last one | |
| The wallet has a single network | its screen shows the address with an explorer link | |
| The wallet is watch-only | no "Show Secret Phrase" or "Show Private Key" row | |
| A Secret Phrase wallet lists accounts for a private key | the CLI includes Bitcoin-family accounts and exports each selected address's key in compressed WIF. EVM networks appear one per row | the exported key is for the selected address, while the Secret Phrase backs up the full wallet |
| A NEAR private key is exported | `ed25519:` followed by base58 of the 64-byte keypair (seed followed by public key) | uses the NEAR key format |
| A Solana private key is exported | base58 of the 64-byte keypair (seed followed by public key), for both Secret Phrase and imported-key wallets | other wallets can import the same account |
| A Sui, Aptos or Stellar private key is exported | Sui as `suiprivkey1…` (SIP-15), Aptos as `ed25519-priv-0x…` (AIP-80), Stellar as the `S…` secret seed | the network's own key format imports into its other wallets and cannot be mistaken for an address |
| A private key is shown | its warning names the key, not the Secret Phrase; when the wallet holds another account on a network sharing the key's derivation path, it adds that the key also controls the wallet's accounts on those networks, named EVM for the EVM family and listed by network name otherwise | one key unlocks every network that shares its derivation path; a single-network wallet has no other account to warn about |
| A wallet imported from a private key shows its key | the security reminders and the warning above the key name the private key, never the Secret Phrase | the phrase wording on a key screen misled users (#1394) |
| A wallet is deleted | the app switches to the next wallet: Multichain first, then the oldest | |
| The last wallet is deleted | the app returns to onboarding | |
| A wallet that trades perpetuals is deleted | the Hyperliquid key that signed its orders leaves the device with it, unless another wallet on the device has the same address | the key keeps trading the account until its approval expires |
| The Hyperliquid key of a deleted wallet cannot be removed | the wallet and its Secret Phrase or private key are still deleted | the secret leaving the device matters more than a trading key whose approval expires |
| A network is retired | it is no longer offered anywhere; Multichain wallets lose its account and everything stored for it; watch-only wallets on it are removed; a single-network or private key wallet on it stays with its address, so its Secret Phrase or private key can still be shown | the network no longer works, but deleting a wallet that holds a key could lose that key for good |

Showing and copying a Secret Phrase or private key follow the shared [Secrets](../PRODUCT.md#secrets) section.

### CLI private-key import

For Bitcoin and Bitcoin Blake2b, import a compressed mainnet WIF to restore the Legacy, Nested SegWit, Native SegWit and Taproot addresses for that one key. WIF does not record which address type was used. Other keys from the original wallet still require their own backups or the original Secret Phrase.

Bitcoin Cash, Litecoin, Dogecoin, Dash and transparent Zcash accounts also use compressed mainnet WIF. Select the original network and compare the restored address. Bitcoin, Bitcoin Blake2b, Bitcoin Cash and Zcash share a WIF prefix.

Cardano base addresses require both [CIP-0005](https://cips.cardano.org/cip/CIP-0005) extended keys. Enter the payment key (`addr_xsk1…`) and stake key (`stake_xsk1…`) in separate fields.

Monero appears in network searches under Monero and XMR. A multicoin wallet starts scanning only when you enable Monero and choose a restore point. The wallet scans blocks locally and keeps its Monero address and view key out of remote balance and history requests.

Select Monero (monero) to import a standard deterministic mainnet wallet using its private spend key, private view key and restore block height. Both keys must be 64 hexadecimal characters. The CLI checks that the view key matches the spend key before saving the spend key in the encrypted keystore. Choose a block at or before the first payment. A later block can miss earlier payments. The restore height is checked against the node at scan time. Press `R` on Receive to rescan. Statistics counts each Monero address once using the latest scan, and a pending transfer blocks new sends from the same address across wallets.

### CLI wallet actions

From Portfolio overview, press `h` or Escape to open Wallets. Press Enter or `l` on a wallet to open its Portfolio. The footer shows `N` for Nodes, `S` for Statistics, `P` for Contacts and `0` for Debug. From the top level of these pages, `h` or Escape returns to the main page you came from. If the selected group is empty, Back opens Wallets.

In the Wallets table, **Type** shows **Multichain** or **Singlechain**. **Derived From** shows **Seed Phrase**, **Address**, or the network followed by **Private Key**, such as **Bitcoin Private Key** or **TON Private Key**. A sibling wallet shows the source wallet name and account number there.

On Linux, type the wallet password, press `Tab` to focus **Remember me for 24 hours**, then press `Space` to check it and `Enter` to unlock. Reopening the CLI does not extend the deadline. The Linux user keyring holds the password in memory. Other processes running as your user can read it, so use this only on a trusted account. Press uppercase `L` on a main screen to lock and forget it early. While editing text, `L` types a letter. Leave the box unchecked to unlock only for the current run.

The Wallets tab opens with the active wallet highlighted in its current position. The Wallets tab puts seed phrase and account private-key export under Export. The user re-enters the wallet password before either secret is revealed. Account export uses the selected account's derivation path and shows the network, address, and any other wallet networks that share the key.

On the private-key screen, click a key or use Up/Down or `j`/`k` to select it. Click the copy button or press `y` to copy just the selected value. On the seed phrase screen, click Copy seed phrase or press `y` to copy all the words in order without the separate BIP-39 passphrase. The CLI requests one paste on the local Wayland clipboard using `wl-copy --sensitive --paste-once` with a 60-second timeout. Clipboard managers can ignore the sensitive flag. The CLI disables secret copying outside supported local sessions. Press `h` or Escape to clear the keys and return to the selected account in the chain list. A fresh password check is required to reveal a key again. Enter clears the keys and closes the screen.

An enabled Monero account appears under Export Private Key. After password verification, the wallet verifies the keys against the selected Monero address and shows the private spend key and private view key separately in hexadecimal.

Choose Sign Message or Verify Message in Export (`e`), then select the chain. The form opens with that chain’s signature format. Up and Down move between fields. Enter adds a newline in the message or activates the focused action. Use `l` to open or confirm and `h` to go back in menus and on action buttons. Signing requires an unlocked wallet and a review of the account, signature format, and exact message before the user approves. Verification uses only the claimed signer, original message, and signature and is available while locked. Both actions support EVM personal messages, Solana Ed25519, Stellar SEP-53, NEAR NEP-413, and the Gem XRP message format. NEAR signing checks the selected account’s full-access key against the configured node. Offline NEAR verification checks the signature against an implicit address or a supplied public key. Spaces and line breaks are part of the message.

When opening saved state from a version with Blast support, the CLI archives the old state as `state.before-blast-removal.<digest>.json` in the wallet data directory. Blast entries disappear from the active wallet list and caches. The migration leaves the encrypted keystore files in place.

World Chain is retired in Core and the CLI. On upgrade the CLI archives the old state as `state.before-world-removal.<digest>.json` and removes World Chain accounts, cached activity, and node settings from active use. Wallets dedicated to World Chain disappear from the wallet list. The migration keeps their encrypted keystore files in place.

MAYAChain is retired in Core and the CLI. On upgrade the CLI archives the old state as `state.before-mayachain-removal.<digest>.json` and removes MAYAChain accounts, contact addresses, cached activity, and node settings from active use. Wallets dedicated to MAYAChain disappear from the wallet list. The migration keeps their encrypted keystore files in place.

## Toasts

Toasts follow the shared [Toasts](../PRODUCT.md#toasts) section.

| When | Toast | Shows on |
|---|---|---|
| An asset is pinned | 📌 Pinned: Bitcoin | the wallet or search |
| An asset is unpinned | 📌 Unpinned: Bitcoin | the wallet or search |
| A token is added from search or a network's assets | ➕ Added to wallet | where it was added |
| A token is added but its balance cannot load | ❌ the reason | where it was added |

## Rules

- Coin, staking, token and earn balances are separate requests, never merged into one, because one slow or failing request must not hold back the others.
- An answer always belongs to the wallet it was requested for, never the wallet on screen.
- Prices are kept in USD. Each screen uses the same current benchmark quote for its prices and balances. Statistics compares changes against the benchmark for its selected period.
- The app selects a wallet whenever the selected group contains one.

## CLI session and data protection

One running CLI holds the data directory until exit. Changes to saved wallet state are published to the app after the write succeeds. A password change prepares and verifies encrypted copies of the wallet keys and optional passphrases. A restart discards unfinished preparation or completes a committed replacement before opening the wallets. Reset checks both keystores first and reports unreadable entries or failed deletions.

Press `V` on a main page to mask asset quantities, converted values, totals and personal gains or losses with `****`. Navigation and background updates continue. Press `V` again to reveal balances. The setting resets when the app exits.

Asset names, market prices, addresses, transaction history, payment amounts and fees remain visible. Choosing Max can reveal the available amount in the payment form.

Press `?` for page shortcuts and `Ctrl+F` to find local wallets, addresses, assets, contacts and saved transactions. Narrow terminals show a three-column portfolio and stack the address details below the network list.

Use `gw --backup FILE` to create an encrypted snapshot of local wallet state and both keystores. Restore with `gw --restore FILE --data-dir NEW_DIRECTORY` and the password used at backup time. The CLI authenticates the archive and checks the keys before publishing the restored directory. It refuses to replace existing directories or backup files.

A refresh can report an increase relative to an earlier available balance. The CLI warns about unrefreshed data, failed requests and balances or prices five minutes old. To refresh periodically while the portfolio overview is visible, set `GEMWALLET_REFRESH_SECONDS` to at least 30.
