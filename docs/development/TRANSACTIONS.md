# Transactions

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · **Transactions** · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

## Contacts

Press `P` for Contacts. `n` creates, `a` adds an address, Enter edits and `d` removes an address. Removing the last address deletes the contact. Paste an address or supported payment URI. Save the recipient and memo only.

Cycle networks with ←/→ or search by name or symbol with Enter or `/`. Browse with ↑/↓. Enter selects and focuses Address. Esc keeps the draft. Monero (XMR) validates mainnet addresses like Send and hides Memo.

In [Send](#send), `Ctrl+P` picks a recipient and `Ctrl+S` saves one. Editing a picked recipient clears the autofilled memo. Check the full address, contact and memo or tag in Review.

Contacts are shared across wallets in the same data directory and included in [encrypted backups](../CLI.md#protect-and-restore-your-wallets). See [recipient input](INTEGRATIONS.md#recipient-input-and-deep-links) and [Send](#send).

## Receive

Press `s` to send available funds from the selected network and address. Enter and `l` stay on Receive. Totals include staked, frozen and locked funds. Details break out nonzero components and available funds in asset and display units.

### Transaction history

On Receive, select the history icon beside the pin in the browser or press `t` in the terminal. Opening history shows saved transactions for the selected account and asset without contacting a provider. The browser shows 20 saved transactions per page. Expand a browser row for details or browse with ↑/↓ in the terminal. Back returns to Receive. Esc cancels input or closes history in the terminal.

- `f` **Fetch** shares the public address with the history provider for up to 20 recent transactions.
- In the browser, **Add by hash** opens a dialog. Enter one hash per field. **Fetch hashes** checks each distinct hash in turn. Hashes already saved for this wallet, network, address and asset skip the provider lookup. New imports appear green and previously saved hashes appear blue. **Clear completed hashes** removes both from the dialog and keeps the saved transactions. Correct failed entries and fetch again. Closing the dialog stops queued lookups.
- In the terminal, `a` **Add** accepts a hash. Press Enter to check network, hash and participants. Unconfirmed or unsupported transactions may be unavailable.
- **Monero** uses only unlocked local scans from the restore point. No Fetch or Add. Rows show height, hash and net XMR including change and fees. Rescanning rebuilds history.

Transaction details show the provider’s transaction fee and fee asset. The fee belongs to the transaction and may be paid by another account. Count it once when the same hash appears on multiple transfers. Unknown token units show the raw amount and asset ID. Older records without fee data show **Unavailable** until Fetch returns them again. Monero requires a rescan to recover older fees.

History separates wallets, networks, addresses and asset IDs. Matching symbols can have different contracts. Paying gas alone never adds a token transfer to native history. Mixed pages show only matching assets. Empty results can reflect incomplete coverage. Try Add for older transfers.

`state.json` and backups retain history. Refresh updates matching entries and preserves older ones. Wallet deletion removes history. Payment status and pending recovery remain separate.

### History providers

| Network                                                            | Fetch and Add                                                                                                                                                                                                           |
| ------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Bitcoin, Bitcoin Cash, Litecoin, Dash, Dogecoin, transparent Zcash | Gemnodes defaults use Zelcore Blockbook for addresses and hashes. Custom nodes handle both. Dash rewards count only watched outputs.                                                                                    |
| Cardano                                                            | Gemnodes defaults use Koios for addresses and transaction inputs and outputs by hash. Custom nodes keep their provider.                                                                                                 |
| Sui                                                                | Fetch via `graphql.mainnet.sui.io`. Add tries selected RPC then GraphQL.                                                                                                                                                |
| Algorand                                                           | AlgoNode Indexer handles ALGO payments and selected asset transfers by address or hash.                                                                                                                                 |
| THORChain                                                          | Selected node merges sender and recipient results by hash and handles Add.                                                                                                                                              |
| Cosmos Hub, Celestia                                               | PublicNode defaults use Citizen Web3 and Numia respectively for address and hash lookup. Other nodes handle both. See Cosmos limits below.                                                                              |
| Aptos                                                              | Default uses Aptos Labs indexer by address and archive by version or hash. Custom nodes handle both.                                                                                                                    |
| Polkadot, Kusama                                                   | Statescan Asset Hub transfers verified against node block hashes and native events. Empty pages fall back to Statescan and Parity relay REST. Add searches recent address transfers before sending hashes to Statescan. |
| Injective                                                          | Injective Explorer indexes bank sends and single-input multisends by denomination and handles Add.                                                                                                                      |
| Axelar                                                             | Axelarscan indexes bank transfers, staking and native AXL over IBC and handles Add. Selected node confirms incoming packets by channel and sequence. Ignore acknowledgements.                                           |
| Bittensor                                                          | `api.tao.com` receives the address for both actions and hash for Add. Confirmed TAO transfers only.                                                                                                                     |
| TRON                                                               | TronGrid receives address and optional TRC-20 contract for confirmed activity. TRX includes direct and contract payments. Token history excludes approvals. Fetch uses listed fees when available and checks missing fees by hash on the selected RPC. Add checks the selected RPC and token receipt logs.             |
| Solana                                                             | Token history checks accounts for the selected mint. Closed accounts may be missing.                                                                                                                                    |
| HyperCore                                                          | Both actions query recent trades, spot and internal transfers, deposits and withdrawals by address on the selected node. Add accepts a hash or trade hash with `:orderID`. Older activity and staking may be absent.    |

Cosmos Hub checks recent sends and receipts on PublicNode first. If empty, check one recent balance-change block on Citizen Web3. Successful bank events cover multi-message transactions and IBC receipts. Older or offsetting transfers may be missed.

### EVM history

Native Fetch checks direct transactions. Add uses the history RPC. Arbitrum and BSC default to BlastAPI. Token Fetch checks both directions for the selected contract. Both actions verify token transfers against successful receipts and matching blocks. Ignore approvals. Combine transfers per sender/recipient pair within a transaction. One hash can appear under several assets with distinct amounts.

| Network                             | Discovery                                                                                                                                                                                                                                                                                              |
| ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Ethereum, Avalanche C-Chain, Mantle | Routescan receives address and token contract when applicable. Configured RPC supplies details.                                                                                                                                                                                                        |
| BSC                                 | Binplorer receives address, IP and token contract when applicable. Native results include contract calls. Selected RPC verifies hashes. On archive denial keep verified results and retry with an archive node. If Binplorer fails, scan 4,096 blocks for up to three native balance or nonce changes. |
| HyperEVM                            | HYPE Fetch shares address and IP with HypurrScan. Selected RPC verifies native hashes and handles native Add. Default token Fetch sends address and contract to `hyperliquid-rpc.publicnode.com` for balance search. Token Add sends the hash there.                                                   |
| Sei EVM, Stable, opBNB              | Native Fetch sends addresses to SeiScan, StableScan or NodeReal’s opBNBScan. Stable falls back to native USDT0 token transfers. Selected RPC verifies up to 20 unique transactions.                                                                                                                    |
| Tempo                               | USDT0 by default, separate histories per TIP-20 contract. Search latest 1,000 blocks then up to three balance changes using historical code and balances.                                                                                                                                              |

**Historical state search** requires batch queries and archive state on Arbitrum, Arc, Base, Berachain, Celo, Gnosis, Ink, Linea, Manta Pacific, Monad, Optimism, Plasma, Polygon, Robinhood, Sonic, Unichain and zkSync Era.

- Check up to three recent native balance or nonce changes, or three token balance changes. X Layer checks OKB balance changes only for native payments to skip gas-free calls. Sampling can miss offsetting transfers and the newest blocks.
- Arbitrum starts after Nitro genesis (22,207,817). Celo native and token searches start after L2 migration (31,056,500). History checks the transaction fee currency by hash. An unrecognized fee adapter appears as its contract ID.
- For incoming MON without a direct transaction, Fetch checks block call traces. Both actions require transaction tracing to verify contract payments. Exclude reverts and multiple senders.
- Plasma falls back to 10,000 blocks of token logs after unchanged samples. Other EVM token lookups, including alternate HyperEVM nodes, scan 1,000 blocks subject to RPC log limits.
- Retry rate-limited balance or nonce requests after 1, 2 and 4 seconds. Keep successful batch results.

Use the selected RPC for historical state searches and verification, including custom nodes. These defaults redirect history requests.

| Network    | Selected endpoint        | History endpoint                                                               |
| ---------- | ------------------------ | ------------------------------------------------------------------------------ |
| Gnosis     | `gnosis.drpc.org`        | `rpc.gnosischain.com`                                                          |
| Celo       | Gemnodes                 | `forno.celo.org` for changes and tokens, `rpc.ankr.com/celo` for native hashes |
| Ink        | `rpc-qnd.inkonchain.com` | `rpc-gel.inkonchain.com`                                                       |
| zkSync Era | `zksync.drpc.org`        | `mainnet.era.zksync.io`                                                        |

### Address actions

On Receive, `y` copies the address. Depending on wallet and network, `f` fetches addresses, `c` opens Coin Control, `A` activates and `R` rescans.

Coin Control supports Bitcoin, Bitcoin Blake2b, Bitcoin Cash, Litecoin, Dogecoin, Dash, Zcash, Cardano and Kaspa. Select an unspent transaction ID and output index with arrows or `j`/`k`. Space or Enter toggles freeze immediately. `r` refreshes and Esc returns.

For Monero, unlock and sync before `c`. Local scans may show row numbers for missing indexes. Freezing moves locked XMR to Frozen. Unfreezing preserves network locks. Wait for pending signed transfers to settle before changing freezes.

Freezes apply across wallets sharing the address and network in this directory. Other apps can still spend. Send, Max and swaps exclude frozen outputs. Totals stay unchanged. Pending outputs count as Frozen once confirmed and mature.

TON status follows GRAM refresh (`r`). Fund non-bounceable V4R2 or W5 addresses before deployment, covering payment and fees. `A` reviews separate deployment with an estimated fee and no transfer. First send can deploy automatically. Inactive may mean frozen. Checks before review and signing reject active, frozen or unfunded addresses for deployment.

Starknet multichain import saves funded OpenZeppelin, Argent, Braavos and OKX accounts. `f` adds missing addresses. Each has separate balance and activation (`A`) under one Stark signer.

Receive marks implicit NEAR and Ed25519 Polkadot and Kusama addresses Legacy. Kusama mnemonic wallets default to Substrate. Fetch Addresses adds Legacy.

## Execute Contract

On Receive for an EVM coin or token in a signing wallet, press `e` beside Copy Address above the QR code. The selected network and sender stay fixed.

1. Enter the target contract address.
2. Enter a canonical Solidity signature without parameter names (`transfer(address,uint256)` or `deposit()`) or complete hex calldata with optional `0x`. Press Enter.
3. Enter ordered arguments as decimal base units, `true`/`false`, hex bytes or plain text. Use JSON arrays for arrays and tuples (`[1,2,3]`, `["Alice",true]`). Quote large JSON integers. Editing Method clears arguments.
4. Leave Value blank for zero. Value uses the network’s native currency even from a token screen. Tempo always sends zero native value and charges a fee token.

The encoded call can contain up to 32 KiB. The method signature comes from your input. The wallet does not verify it against a published contract ABI.

Enter on Review checks RPC chain ID, deployed code, gas and available funds. The node receives the call for estimation. Verify chain ID, sender, contract, native amount, nonce, gas, fee, recognized approvals and full calldata. Estimation cannot rule out nested transfers or permission changes.

Scroll to the end and press `y` to recheck, sign and broadcast. EIP-1559 retains reviewed caps while they cover base fee, even if suggested tips change. Changed nonce, gas limit or fee requires review. Esc returns to the form for a new quote.

## Execution on other networks

In a signing wallet press `e` on Receive. Sender and network stay fixed. Enter target and single-line calldata (32 KiB maximum, sometimes lower). Value attaches whole native units, blank for zero.

| Network                                | Target                         | Call data                                                                                                                                                                                                                                                                                                                                                      |
| -------------------------------------- | ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| TRON                                   | Base58 contract                | Solidity signature and arguments or hex calldata including the selector. Use 20-byte `0x` addresses in ABI arguments. Value is TRX.                                                                                                                                                                                                                            |
| Cosmos Hub, Osmosis, Injective, Axelar | Chain-specific Bech32 contract | One execute message such as `{"claim":{"id":1}}`. The RPC must confirm deployed code at this address. Value attaches the native denomination. The gas limit is 2,000,000.                                                                                                                                                                                      |
| NEAR                                   | Contract account               | Method, a space and JSON arguments such as `claim {}`. Value is the deposit. The call uses 30 TGas.                                                                                                                                                                                                                                                            |
| Starknet                               | Contract address               | Hex or decimal selector followed by space-separated field elements. Deploy the sending account first.                                                                                                                                                                                                                                                          |
| TON                                    | User-friendly contract address | Single-root base64 BOC message body. The address determines bounce behavior.                                                                                                                                                                                                                                                                                   |
| Solana                                 | Program public key             | Hex instruction bytes followed by ordered accounts as `r:publicKey` or `w:publicKey`. The payer is the only signer. Use `w:` for the payer.                                                                                                                                                                                                                    |
| Aptos                                  | Package address                | Entry function JSON with `type` set to `entry_function_payload`, `function` set to `package::module::function`, `type_arguments` and `arguments`. Core must be able to encode the argument types.                                                                                                                                                              |
| Sui                                    | Package address                | Version 2 transaction builder JSON with inputs, one MoveCall and no gasData. Core resolves the transaction and gas objects.                                                                                                                                                                                                                                    |
| Algorand                               | Application ID                 | NoOp call with space-separated hexadecimal arguments or `-` for none. No foreign resources.                                                                                                                                                                                                                                                                    |
| Internet Computer                      | Canister ID                    | Update method followed by hex Candid bytes such as `name 0x4449444c0000`. The request ID confirms submission only. Check the result with the canister.                                                                                                                                                                                                         |
| XRP                                    | Issuer address                 | TrustSet currency and decimal limit such as `USD 50`. A new line may increase the account reserve.                                                                                                                                                                                                                                                             |
| Stellar                                | Issuer starting with G         | ChangeTrust asset code such as `USD`. This uses the maximum trust limit.                                                                                                                                                                                                                                                                                       |
| Stellar                                | Contract starting with C       | Base64 unsigned v1 Soroban envelope prepared with resource data, the current sequence and one invocation. Only source-account authorization without sub-invocations is supported.                                                                                                                                                                              |
| Polkadot, Kusama, Bittensor            | Current runtime spec version   | Full hex SCALE call, including pallet and call indices. On Asset Hub this includes encoded Revive calls. The wallet checks the genesis hash and displays both indices. Verify all argument bytes against the current runtime. Bittensor requires a supported Finney runtime.                                                                                   |
| Cardano                                | Expected transaction body ID   | Unsigned definite-length Conway CBOR in hex, up to 16,200 bytes. Supports a single Plutus input with redeemers, one available ADA collateral output, explicit total collateral, no collateral return and only ADA payouts to the sender in map outputs. Include expiry. Minting, withdrawals, certificates, governance actions and frozen inputs are excluded. |

Independently verify the full payload and encoded funds. Calls may spend funds, change permissions or consume collateral. Preparation can disclose data to providers. Simulation varies and fixed-limit fees may be estimates. `y` rechecks and signs. Transaction or fee changes require review.

## Send

Check account and network. Press `s` on Receive. Enter recipient, required memo or tag and amount. Watch-only wallets cannot sign. Esc returns from Review to draft or from draft to Receive.

**Native UTXO and Monero payments**

- `Ctrl+A` adds and focuses a recipient. `Ctrl+D` removes the selected output, keeping at least one. From Recipient press ↑ then ←/→ to switch outputs. Enter or ↓ edits.
- Repeated addresses and amounts create separate outputs. Each accepts crypto or fiat. Max requires one output. Memo and fee speed apply to the whole transaction.
- Review focuses the first invalid field. Verify sender, spendable balance, input IDs, indexes and amounts, every payment, memo or tag, fee and total. Change (`ch`) stays outside the total. Frozen outputs are excluded.
- Scroll to the end before signing. Recheck changes to inputs, change or fees in Review. Monero verifies spendability before signing locally.

**Amounts**

Available shows spendable funds. Remaining subtracts valid payments before fees and warns on excess. Send and Review show crypto and converted amounts when priced, including final fees in Review. USD estimates use up to six decimals.

On Amount, `f` switches crypto and fiat (USD for crypto display units), clearing amount and Max. Max always uses crypto. Paste replaces input. Use positive decimals with a period and no symbols or grouping.

Fiat requires a price under five minutes old and successful price and FX updates. Divide by fiat price and round down to whole atomic units. Reject amounts below one unit. This includes Monero. Verify full address, exact crypto amount and separate fee before signing.

The CLI sends native TAO to Bittensor mainnet addresses without a memo. Regular transfers keep the sender account open. Choosing Max allows the sender account to close if its remaining balance is too low.

`Ctrl+P` lists [contacts](#contacts) and other wallets enabled on this network, including Monero. Wallet selection clears prior memos. Verify name and full address.

## Submission checks

Standard transfers and Starknet activation recheck the fee and available balance after confirmation. Esc cancels a pending check. Changes to the amount or fee require another review. A matching pending transfer blocks a duplicate.

Save a wallet warning before transfer or swap broadcast. Store returned hashes before clearing it. Restart resumes pending transfers, activations and swaps for the active wallet. Unknown outcomes block standard transfers and swaps. Verify sender history before typing `CHECKED` in `U`. Clearing cannot reverse payment. Monero has separate signed transfer recovery.

See [transaction status](#transaction-status-and-recovery) and [Monero recovery](../CLI.md#scan-receive-and-send).

## Swaps

Press `w` in Portfolio or Receive with a signing wallet. Choose compatible assets, destination and amount. Esc leaves a picker or closes the draft. See [picker keys and amount shortcuts](../CLI.md#swaps).

`f` uses [Send conversion](#send). Changing paying asset or using percentages or Max restores crypto. Conversion changes invalidate quotes on refresh or review. Verify provider crypto amounts alongside available currency estimates.

### Receiving wallet

Picking an enabled asset selects its receiving wallet. Only [eligible routes](../CLI.md#swaps) support other saved addresses. Destination changes invalidate quotes. Confirm wallet and full address. Origin-chain refunds return to the payer.

### Review

Check the provider, estimated and minimum amounts received, slippage, network fee and any token approval. Clear the slippage field for Auto. An expired quote requires a fresh review. A listed network alone does not guarantee a live quote.

### Quote checks

The [review code](../../core/gemstone/src/services/swap/rules.rs) checks both asset IDs, the sender and destination, and that the quoted amounts are positive. The input cannot exceed the request. When another wallet receives the swap, the address must still belong to that wallet on the receiving network.

The provider mode determines the quote lifetime. When Max changes the spendable native amount after fees, eligible routes need a new quote for that amount. A refreshed quote must still match the selected route.

### Rules

- Confirm the paying and receiving networks even if both assets have the same symbol.
- Check approval details separately from the proposed swap. A completed approval alone does not mean the trade succeeded.
- If submission is interrupted, follow [transaction recovery](#transaction-status-and-recovery) before trying again.

The [terminal swap flow](../../session/src/swap.rs) works with [Core swap providers](../../core/crates/swapper/src). See the [provider checklist](../../core/skills/swapper-checklist.md) for route and contract validation.

## Transaction status and recovery

Use `Ctrl+F` to search locally saved transactions. The results depend on the records in this data directory. A wallet restored from a phrase may have activity that is missing from local search.

| What happened                                                               | What to do                                                                                                                                                  |
| --------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A known transaction is pending                                              | Keep its wallet active for status checks. After a restart, reopen the same wallet and data directory.                                                       |
| A standard transfer or swap may have been broadcast without a returned hash | Press `U` in the wallet overview. Check the sender’s activity independently. Esc leaves the warning in place.                                               |
| You have verified the outcome                                               | Typing `CHECKED` clears the warning and permits another submission. It cannot cancel a payment.                                                             |
| A Monero send is unresolved                                                 | Follow the [Monero scan and retry flow](../CLI.md#scan-receive-and-send). Resending the saved signed transaction is different from preparing a new payment. |

A balance increase alone cannot identify the sender or prove a particular transaction settled. See [submission checks](#submission-checks) and [swap destinations](#swaps).
