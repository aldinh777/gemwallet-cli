# Receive and send

[Product guide](../PRODUCT.md) · [CLI guide](../CLI.md) · [Networks](../CHAINS.md)

## Receive

On Receive, the chain list and address details show the total of available, staked, frozen and locked funds for each address. When any funds are staked, frozen or locked, the details show the available amount and each nonzero component on separate rows, with the token amount and its value in the selected currency. Press `s` to open Send with the selected address and network. Send uses only the available amount. Enter and `l` stay on Receive.

Starknet Receive lists OpenZeppelin, Argent, Braavos and OKX accounts derived from the wallet's Starknet key. For an existing wallet, `f` adds any missing Starknet addresses. Each account has its own balance and activation status. `A` reviews activation for the selected account. The CLI uses a single Stark signer for these accounts.

The CLI labels the implicit NEAR address and the Polkadot and Kusama Ed25519 addresses `Legacy` in Receive. The Kusama Substrate address is the primary address for mnemonic wallets. Use **Fetch Addresses** in KSM Receive to add the Legacy address to an existing mnemonic wallet.

## Send

Check the selected account and network, then press `s` on Receive. Enter the recipient, any required memo or destination tag and the amount. Confirm the full address and fee in Review. A watch-only wallet has no signing key.

Send shows the entered amount and available balance in both the asset's units and the selected display currency. Review shows the final amount and network fee in both units using the price of each asset. USD estimates use up to six decimal places on both screens. If the price or exchange rate is unavailable, the CLI shows the crypto amount alone.

The CLI sends native TAO to Bittensor mainnet addresses without a memo. Regular transfers keep the sender account open. Choosing Max allows the sender account to close if its remaining balance is too low.

`Ctrl+P` in Send lists contacts and addresses in the other wallets on the selected network. For Monero, the list includes saved XMR contacts and other wallets with Monero enabled. Press `Ctrl+S` to save the recipient. Selecting a wallet address clears any previous memo. Review shows the selected contact or wallet name and the full recipient address.

## CLI submission and recovery

Standard transfers and Starknet activation recheck the fee and available balance after confirmation. Esc cancels a pending check. Changes to the amount or fee require another review. A matching pending transfer blocks a duplicate.

Before broadcasting a transfer or swap, the CLI saves a warning for that wallet. It records returned transaction hashes before clearing the warning. After restart it resumes status checks for known pending transfers, activations and swaps on the active wallet. An unknown outcome blocks further standard transfers and swaps until the user verifies the sender’s history and types `CHECKED` in the `U` dialog. Clearing a warning cannot reverse a transaction. Monero retains its own signed transfer recovery flow.

See [transaction status](transactions.md) and [Monero recovery](../CLI.md#scan-receive-and-send).
