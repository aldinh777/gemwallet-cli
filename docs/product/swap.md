# Swaps

[Product guide](../PRODUCT.md) · [CLI guide](../CLI.md) · [Networks](../CHAINS.md)

Open Swap with `w` on Portfolio or Receive. The action needs a signing wallet and a compatible destination. Select the paying asset, receiving asset and amount. See [picker keys and amount shortcuts](../CLI.md#swaps).

## Receiving wallet

In the terminal, the receive picker groups enabled assets by saved wallet on swap-enabled networks. Choosing an asset also chooses the wallet that receives it. NEAR Intents, Across, THORChain, Chainflip vault swaps, and Relay direct EVM deposits can pay out to another saved address when the route supports it. Changing the receiving address invalidates the old quote. Confirmation shows the receiving wallet and full address. Origin-chain refunds go to the paying address.

## Review

Check the provider, estimated and minimum amounts received, slippage, network fee and any token approval. Clear the slippage field for Auto. An expired quote requires a fresh review. A listed network alone does not guarantee a live quote.

## Quote checks

The [review code](../../tui/src/network/swap.rs) checks both asset IDs, the sender and destination, and that the quoted amounts are positive. The input cannot exceed the request. When another wallet receives the swap, the address must still belong to that wallet on the receiving network.

The provider mode determines the quote lifetime. When Max changes the spendable native amount after fees, eligible routes need a new quote for that amount. A refreshed quote must still match the selected route.

## Rules

- Confirm the paying and receiving networks even if both assets have the same symbol.
- Check approval details separately from the proposed swap. A completed approval alone does not mean the trade succeeded.
- If submission is interrupted, follow [transaction recovery](transactions.md) before trying again.

The [terminal swap flow](../../tui/src/swap.rs) works with [Core swap providers](../../core/crates/swapper/src/). See the [provider checklist](../../core/skills/swapper-checklist.md) for route and contract validation.
