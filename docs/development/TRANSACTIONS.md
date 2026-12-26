# Transactions

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · **Transactions** · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

Follow a payment from recipient selection through review, submission and recovery.

<details>
<summary>On this page</summary>

- [Contacts](#contacts)
- [Receive](#receive)
- [Execute Contract](#execute-contract)
- [Send](#send)
- [Submission checks](#submission-checks)
- [Swaps](#swaps)
- [Transaction status and recovery](#transaction-status-and-recovery)

</details>

## Contacts

In the CLI, press `P` to open Contacts and view saved addresses. Press `n` to create a contact, `a` to add an address to the selected contact, `Enter` to edit, or `d` to remove an address. Removing the last address removes its contact. The editor accepts pasted addresses and supported payment URIs. It saves the recipient and memo, leaving out any payment amount.

On Network, press Enter or `/` to search by network name or symbol. Use Up and Down to browse matches. Enter applies the selection and moves to Address. Escape cancels the search and keeps the draft. Left and Right cycle networks directly on the form.

In Send, `Ctrl+P` opens the recipient picker for the selected network and `Ctrl+S` saves the current recipient to Contacts. Review shows the contact name, full address, and memo or tag. Manually changing a recipient after picking a contact clears the auto-filled memo. Search for Monero or XMR to save a mainnet address. Monero sends offer saved contacts and other wallets with Monero enabled. The editor checks each address with the same validator used for transfers and hides the memo field.

Contacts are shared across wallets in the same data directory and included in [encrypted backups](../CLI.md#protect-and-restore-your-wallets). See [recipient input](INTEGRATIONS.md#recipient-input-and-deep-links) and [Send](#send).

## Receive

[Transaction history test coverage by network](TRANSACTION_HISTORY_TESTS.md)

Press `t` on Receive for the selected asset’s transaction history. The wallet separates native coins and tokens by wallet, network, address and asset ID. Tokens with the same symbol and different contracts have separate histories. Paying the network fee alone does not add a token transfer to the native coin history. The view opens with saved history, or starts empty on first use. Opening it makes no network request. Except on Monero, press `f` to request up to 20 recent transactions or `a` to enter a transaction hash and press Enter. Use Up and Down to inspect results. Esc cancels input or closes the view.

Monero history uses only the unlocked wallet’s local scan. The list updates as blocks arrive and covers scanned blocks from the restore point. Each entry shows the block height, transaction hash and net XMR change, including returned change and fees. A rescan rebuilds the list. Fetch and manual hash entry are unavailable on Monero.

Fetching shares the public address with the network’s history provider. For Bitcoin, Bitcoin Cash, Litecoin, Dash, Dogecoin and transparent Zcash addresses with a Gemnodes endpoint, Fetch sends the public address to Zelcore Blockbook and Add sends the hash there. Dash block rewards include only outputs paid to the watched address. A custom node for any of these networks handles both lookups when selected. Sui sends the address to `graphql.mainnet.sui.io` for history. Hash lookup tries the selected Sui RPC first and sends the hash to GraphQL if the RPC request fails. For native coins, Ethereum, Avalanche C-Chain and Mantle use Routescan for recent direct transactions and the configured RPC for details. On HyperEVM, pressing Fetch for HYPE shares the address and your IP with HypurrScan. The selected RPC checks each returned hash. Add sends the hash only to the selected RPC.

Algorand Fetch sends the address to AlgoNode Indexer. It requests up to 20 ALGO payments or transfers for the selected asset ID. Add sends the hash to the same indexer. THORChain Fetch searches the selected node for recent transactions by sender and recipient, combines both lists and removes duplicate hashes. Add checks the hash on that node.

With the default PublicNode endpoints, Cosmos Hub uses Citizen Web3 and Celestia uses Numia for history. Fetch sends the address and Add sends the hash. Other nodes handle their own lookups. Cosmos Hub first checks recent outgoing and incoming activity on PublicNode. If no matching rows are available, it checks one block with a recent balance change on the Citizen Web3 archive. It also checks successful bank transfer events for multi-message transactions and IBC receipts. This can miss older transfers and activity that leaves the same balance between samples.

With the default Aptos node, Fetch sends the address to the Aptos Labs indexer and checks up to 20 recent account transactions by version on the Aptos Labs archive. Add sends the hash to the archive. Custom nodes handle both lookups themselves.

For native history, Fetch shares the address with SeiScan on Sei EVM, StableScan on Stable and NodeReal’s opBNBScan on opBNB. If StableScan lists no direct transactions, Fetch checks its token transfer page for the native USDT0 contract. The selected RPC verifies up to 20 unique transactions. Add sends the hash only to the RPC.

For Cardano with a Gemnodes endpoint, Fetch sends the address to Koios and retrieves inputs and outputs by hash. Custom Cardano nodes keep their own history provider. Polkadot and Kusama use Statescan for Asset Hub transfers and check the block hash and native transfer events against the selected node. If the Asset Hub page is empty, the wallet checks relay-chain transfers with Statescan and Parity’s relay REST API. Injective Explorer supplies bank sends and single-input multisends by denomination. Axelarscan supplies Axelar bank transfers, staking messages and native AXL transfers over IBC. The selected Axelar node confirms incoming IBC packets by channel and sequence. Acknowledgements do not count as separate transfers. On Axelar, Cardano and Injective, Add sends the hash to the indexer. On Polkadot and Kusama, Add searches recent transfers by address first and sends the hash to Statescan if needed. Bittensor uses api.tao.com for confirmed TAO transfers. Both actions send the Bittensor address, and Add also sends the hash. These lookups cover recent transfers and can omit staking, swaps and other activity.

For native BNB on BSC, Fetch shares the address and your IP with Binplorer to find up to 20 recent direct transactions, including contract calls. The selected RPC verifies each hash. If the node denies archive access, the wallet keeps verified transactions and reports the denied lookups. Select a node with archive access and fetch again to retry. If the Binplorer request fails, the wallet checks the last 4,096 blocks through the selected RPC for up to three native balance or nonce changes. Add uses only the selected RPC.

For native history on Arbitrum, Arc, Base, Berachain, Celo, Gnosis, Ink, Linea, Manta Pacific, Monad, Optimism, Plasma, Polygon, Robinhood, Sonic, Unichain and zkSync Era, Fetch looks for the three most recent blocks where the native balance or account nonce changed. X Layer checks up to three OKB balance changes so gas-free calls cannot displace payments. It can miss transfers that cancel out between samples. The wallet checks direct transactions in those blocks against the history RPC. This search can miss the newest blocks. Arbitrum searches changes after Nitro genesis at block 22,207,817. Celo searches native and token changes after its L2 migration at block 31,056,500. These networks require historical state and batch queries. Fetch and Add use the selected RPC with four exceptions for native and token history. For Gnosis with `gnosis.drpc.org` selected, history uses `rpc.gnosischain.com`. For Celo with a Gemnodes endpoint, Fetch uses `forno.celo.org` for account changes and token history. Fetch and Add send native transaction hashes to `rpc.ankr.com/celo`. Add sends token hashes to `forno.celo.org`. For Ink with `rpc-qnd.inkonchain.com` selected, history uses `rpc-gel.inkonchain.com`. For zkSync Era with `zksync.drpc.org` selected, history uses `mainnet.era.zksync.io`. Custom RPCs remain in use. A rate-limited balance or nonce query retries after 1, 2 and 4 seconds. Successful results in the same batch are kept.

Tempo opens USDT0 history by default. Each additional TIP-20 token has its own history. Fetch checks the latest 1,000 blocks first. If there are no matching transfers, it searches for up to three token balance changes using historical contract code and balances. This search can miss transfers that cancel out between samples.

For EVM tokens, Fetch checks incoming and outgoing transfers for the selected contract. Ethereum, Avalanche C-Chain and Mantle send the address and contract to Routescan. BSC sends them to Binplorer. On networks that search for native balance changes, the history RPC checks up to three recent token balance changes. If Plasma balance samples show no change, Fetch checks transfer logs for the latest 10,000 blocks. With the default HyperEVM node, token Fetch sends the address and contract to `hyperliquid-rpc.publicnode.com` for the same balance search. Token Add sends the hash there. Balance searches can miss transfers that cancel out between samples. Other EVM networks and alternate HyperEVM nodes check the latest 1,000 blocks through the selected RPC, subject to the node’s log limits.

Fetch and Add verify EVM token transfers against successful receipts and the matching block on the history RPC. Approvals do not count as transfers. The wallet combines transfers between the same parties in one transaction and shows separate rows for different sender and recipient pairs. A single hash can appear in multiple asset histories with the amount for each asset.

TRON Fetch sends the address to TronGrid and includes the selected contract for TRC-20 tokens. It reads up to 20 confirmed records. TRX history includes direct payments and TRX sent with contract calls. Token history includes transfers for the selected contract and excludes approvals. Add sends the hash to the selected RPC and checks receipt logs for token transfers.

Solana token history queries accounts for the selected mint. Closed token accounts may be missing. Where providers return a mixed history page, only matching assets appear. Older entries may require Add by hash.

For received MON, Fetch checks the block’s call trace when a balance change has no direct transaction. Fetch and Add can verify a contract payment through the selected node’s transaction trace. The node must support call tracing. Reverted calls and payments with multiple senders are excluded.

On HyperCore, Fetch and Add both query the selected node for the address’s recent trades, spot and internal transfers, deposits and withdrawals. Add accepts a hash or a trade hash with its `:orderID` suffix. Older activity and other ledger actions such as staking may be missing.

Provider coverage varies. Missing results do not prove an address has no activity. Hash lookup checks the returned network, hash and transaction participants against the selected account. Unconfirmed or unsupported transactions may be unavailable.

Fetched transactions and manually added hashes persist in `state.json` per wallet, network, address and asset. Backups include this history. Refreshes update matching hashes for that asset and keep older entries. Deleting a wallet removes its history. History does not change saved payment status or pending transaction recovery.

On Receive, the chain list and address details show the total of available, staked, frozen and locked funds for each address. When any funds are staked, frozen or locked, the details show the available amount and each nonzero component on separate rows, with the token amount and its value in the selected currency. Press `s` to open Send with the selected address and network. Send uses only the available amount. Enter and `l` stay on Receive.

The address panel shows `y` Copy Address above the QR code. Depending on the network and wallet, it also shows `c` Coin Control, `A` Activate or `R` Rescan. The top bar shows `f` Fetch Addresses on supported networks.

On Bitcoin, Bitcoin Blake2b, Bitcoin Cash, Litecoin, Dogecoin, Dash, Zcash, Cardano and Kaspa, press `c` on Receive to list the selected address’s unspent outputs. Use the arrow keys or `j` and `k` to select a transaction ID and output index. Space or Enter freezes or unfreezes that output immediately. Press `r` to refresh the list or Esc to return.

For Monero, unlock the wallet and let it sync, then press `c` on Receive. The list comes from the local scan. Freezing a locked XMR output moves its value from Locked to Frozen. Unfreezing it leaves the network lock in place. Older scans show a row number when the transaction output index is unavailable. While a signed Monero transfer is pending, wait for it to settle before changing freezes.

Freezing is local to this data directory and applies to wallets sharing the same network and address. Send, Max and swaps exclude frozen outputs. Portfolio and Receive show frozen funds separately while keeping the same total. Outputs marked Pending count toward Frozen once confirmed and mature. A freeze cannot prevent spending from another application.

TON Receive shows the selected address's contract status from the latest native GRAM balance refresh. Press `r` to check again. New V4R2 and W5 wallets can receive GRAM at their non-bounceable address before deployment. Fund the selected address with enough GRAM for the payment and fees. Press `A` to review a separate deployment with no outgoing transfer, or let the first send deploy automatically. The fee is an estimate. Inactive can also mean frozen. The CLI checks the selected address before review and again before signing, and refuses deployment for active, frozen or unfunded addresses.

Multichain phrase import checks OpenZeppelin, Argent, Braavos and OKX addresses independently and saves only the Starknet addresses where the scan finds a balance. On Receive, press `f` to add the remaining Starknet addresses. Each account has its own balance and activation status. `A` reviews activation for the selected account. The CLI uses a single Stark signer for these accounts.

The CLI labels the implicit NEAR address and the Polkadot and Kusama Ed25519 addresses `Legacy` in Receive. The Kusama Substrate address is the primary address for mnemonic wallets. Use **Fetch Addresses** in KSM Receive to add the Legacy address to an existing mnemonic wallet.

## Execute Contract

On Receive for an EVM coin or token in a signing wallet, press `e` beside Copy Address above the QR code. The selected network and sender stay fixed.

1. Enter the target contract address.
2. In Method, enter a Solidity signature such as `transfer(address,uint256)` and press Enter. Use the exact method name and canonical types without parameter names. A method such as `deposit()` needs no arguments. If you already have calldata, paste complete hex bytes in Method, optionally prefixed with `0x`.
3. Fill in each argument in order. Use decimal integers in base units, `true` or `false` for booleans, hex for bytes and plain text for strings. Use JSON arrays for arrays and tuples, such as `[1,2,3]` or `["Alice",true]`. Quote large integers inside JSON to preserve precision. Editing Method clears the previous arguments.
4. Leave Value blank for zero. Value uses the network’s native currency even from a token screen. Tempo always sends zero native value and charges a fee token.

The encoded call can contain up to 32 KiB. The method signature comes from your input. The wallet does not verify it against a published contract ABI.

Press Enter on Review to check the RPC chain ID, deployed code, gas estimate and available funds. The selected node receives the call for estimation. Verify the chain ID, sender, contract, native amount, nonce, gas, fee and full calldata. Review shows recognized approval details where available. Unknown calls and nested operations can transfer assets or grant permissions. Gas estimation does not establish what the call will do.

Scroll to the end and press `y` to sign and broadcast. Escape returns to the form. Before signing, the wallet checks the transaction again. For EIP-1559 calls, it keeps the reviewed fee caps while they cover the current base fee, even if the suggested tip changes. A changed nonce, gas limit or fee requires another review. To request a new fee quote, press Escape and open Review again.

## Execution on other networks

Press `e` on Receive in a signing wallet. The network and sender stay fixed. Enter a target, then a single line of call data. Where Value is available, enter the attached native amount in whole-coin units. Leave it blank for zero. The payload limit is 32 KiB and individual networks can have lower limits.

| Network | Target | Call data |
| --- | --- | --- |
| TRON | Base58 contract | Solidity signature and arguments or hex calldata including the selector. Use 20-byte `0x` addresses in ABI arguments. Value is TRX. |
| Cosmos Hub, Osmosis, Injective, Axelar | Chain-specific Bech32 contract | One execute message such as `{"claim":{"id":1}}`. The RPC must confirm deployed code at this address. Value attaches the native denomination. The gas limit is 2,000,000. |
| NEAR | Contract account | Method, a space and JSON arguments such as `claim {}`. Value is the deposit. The call uses 30 TGas. |
| Starknet | Contract address | Hex or decimal selector followed by space-separated field elements. Deploy the sending account first. |
| TON | User-friendly contract address | Single-root base64 BOC message body. The address determines bounce behavior. |
| Solana | Program public key | Hex instruction bytes followed by ordered accounts as `r:publicKey` or `w:publicKey`. The payer is the only signer. Use `w:` for the payer. |
| Aptos | Package address | Entry function JSON with `type` set to `entry_function_payload`, `function` set to `package::module::function`, `type_arguments` and `arguments`. Core must be able to encode the argument types. |
| Sui | Package address | Version 2 transaction builder JSON with inputs, one MoveCall and no gasData. Core resolves the transaction and gas objects. |
| Algorand | Application ID | NoOp call with space-separated hexadecimal arguments or `-` for none. No foreign resources. |
| Internet Computer | Canister ID | Update method followed by hex Candid bytes such as `name 0x4449444c0000`. The request ID confirms submission only. Check the result with the canister. |
| XRP | Issuer address | TrustSet currency and decimal limit such as `USD 50`. A new line may increase the account reserve. |
| Stellar | Issuer starting with G | ChangeTrust asset code such as `USD`. This uses the maximum trust limit. |
| Stellar | Contract starting with C | Base64 unsigned v1 Soroban envelope prepared with resource data, the current sequence and one invocation. Only source-account authorization without sub-invocations is supported. |
| Polkadot, Kusama, Bittensor | Current runtime spec version | Full hex SCALE call, including pallet and call indices. On Asset Hub this includes encoded Revive calls. The wallet checks the genesis hash and displays both indices. Verify all argument bytes against the current runtime. Bittensor requires a supported Finney runtime. |
| Cardano | Expected transaction body ID | Unsigned definite-length Conway CBOR in hex, up to 16,200 bytes. Supports a single Plutus input with redeemers, one available ADA collateral output, explicit total collateral, no collateral return and only ADA payouts to the sender in map outputs. Include expiry. Minting, withdrawals, certificates, governance actions and frozen inputs are excluded. |

Use only independently verified call data. Arbitrary operations may spend funds, change permissions or consume collateral. A displayed fee may be an estimate based on a fixed limit. Preparation can send call data to the selected provider and does not guarantee execution or simulate every network. Review the full payload, including any funds encoded inside it. Press `y` to recheck and sign. A change in the reviewed transaction or fee requires another review.

## Send

Send opens in a centered popup over Receive. Review replaces the form in a second popup. Press Escape in Review to return to the draft, or Escape in Send to return to Receive. On small terminals, scroll through the entire review before signing.

For native UTXO coins and Monero, press `Ctrl+A` from any Send field to add a recipient or `Ctrl+D` to delete the selected output. Press Up from Recipient to focus Output, then Left or Right to select an output. At least one output stays open. Adding an output focuses its Recipient field. Press Enter or Down from Output to edit the selected payment.

Repeat an address to split a payment into separate outputs, even with identical amounts. Each output can use crypto or fiat entry. Max requires a single output. Memo and fee speed apply to the whole transaction where supported. Review checks every output and selects the first field that needs attention.

Review shows the sender and spendable balance in From. Input lists the selected coins by transaction ID and output index, with the amount of each. Output lists each payment separately and marks any change returning to the sender with `ch`. The last box shows the fee, memo or tag, payment amount and total including the fee. Change is excluded from the total. Scroll to the end before signing. All payments share one transaction and frozen outputs stay excluded.

If the selected inputs, change or fee change during the network recheck, review the updated transaction before signing. Monero signs the prepared transaction locally after checking that the selected outputs are still spendable.

Check the selected account and network, then press `s` on Receive. Enter the recipient, any required memo or destination tag and the amount. Confirm the full address and fee in Review. A watch-only wallet has no signing key.

Send shows the entered amount and available balance in both the asset's units and the selected display currency. Available shows the full spendable balance. Remaining updates as you type, subtracting all valid amounts across recipients before fees. As you type, the Amount field warns when the combined payments exceed the known spendable balance before fees. Review shows the final amount and network fee in both units using the price of each asset. USD estimates use up to six decimal places on both screens. If the price or exchange rate is unavailable, the CLI shows the crypto amount alone.

On Amount, `f` switches between crypto and the selected fiat currency, falling back to USD for a crypto display currency. Switching clears the draft amount and Max. Max always uses crypto. Fiat input accepts a positive decimal number with a period and no grouping or currency symbol. A paste replaces the amount. The price must be less than five minutes old, with no failed price or FX update. The CLI divides by the asset price in the selected fiat currency and rounds down to whole atomic units. An amount below one atomic unit cannot proceed. This applies to Monero too. The amount excludes fees. Review the exact crypto amount before signing.

The CLI sends native TAO to Bittensor mainnet addresses without a memo. Regular transfers keep the sender account open. Choosing Max allows the sender account to close if its remaining balance is too low.

`Ctrl+P` in Send lists contacts and addresses in the other wallets on the selected network. For Monero, the list includes saved XMR contacts and other wallets with Monero enabled. Press `Ctrl+S` to save the recipient. Selecting a wallet address clears any previous memo. Review shows the selected contact or wallet name and the full recipient address.

## Submission checks

Standard transfers and Starknet activation recheck the fee and available balance after confirmation. Esc cancels a pending check. Changes to the amount or fee require another review. A matching pending transfer blocks a duplicate.

Before broadcasting a transfer or swap, the CLI saves a warning for that wallet. It records returned transaction hashes before clearing the warning. After restart it resumes status checks for known pending transfers, activations and swaps on the active wallet. An unknown outcome blocks further standard transfers and swaps until the user verifies the sender’s history and types `CHECKED` in the `U` dialog. Clearing a warning cannot reverse a transaction. Monero retains its own signed transfer recovery flow.

See [transaction status](#transaction-status-and-recovery) and [Monero recovery](../CLI.md#scan-receive-and-send).

## Swaps

Press `w` on Portfolio or Receive to open the centered Swap popup. The form shows the quote above **Review swap**. Press Escape in a picker to return to the draft, or in the draft to return to the previous screen. The action needs a signing wallet and a compatible destination. Select the paying asset, receiving asset and amount. See [picker keys and amount shortcuts](../CLI.md#swaps).

On Amount, `f` uses the same fiat conversion as Send for the paying asset. Changing that asset or using the percentage or Max shortcuts returns to crypto. A changed conversion invalidates the old quote when refreshing or opening review. Review uses the provider’s actual crypto amounts and shows display currency estimates when available.

### Receiving wallet

In the terminal, the receive picker groups enabled assets by saved wallet on swap-enabled networks. Choosing an asset also chooses the wallet that receives it. Only [eligible swap routes](../CLI.md#swaps) can pay another saved address. Changing the receiving address invalidates the old quote. Confirmation shows the receiving wallet and full address. Origin-chain refunds go to the paying address.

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

| What happened | What to do |
| --- | --- |
| A known transaction is pending | Keep its wallet active for status checks. After a restart, reopen the same wallet and data directory. |
| A standard transfer or swap may have been broadcast without a returned hash | Press `U` in the wallet overview. Check the sender’s activity independently. Esc leaves the warning in place. |
| You have verified the outcome | Typing `CHECKED` clears the warning and permits another submission. It cannot cancel a payment. |
| A Monero send is unresolved | Follow the [Monero scan and retry flow](../CLI.md#scan-receive-and-send). Resending the saved signed transaction is different from preparing a new payment. |

A balance increase alone cannot identify the sender or prove a particular transaction settled. See [submission checks](#submission-checks) and [swap destinations](#swaps).

[Back to top](#transactions)
