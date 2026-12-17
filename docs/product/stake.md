# Staking and locked balances

[Product guide](../PRODUCT.md) · [CLI guide](../CLI.md) · [Networks](../CHAINS.md)

Portfolio includes available, staked, frozen and locked amounts in the total. [Receive](transfer.md#receive) breaks down the selected address whenever any non-available component is nonzero. Send uses the available amount and must account for fees.

For example, a NEAR account with 1 NEAR available and 9 NEAR staked shows a balance of 10 NEAR. A price of $2 gives a $20 total and $2 available before fees.

The CLI [requests staking balances on selected networks](../CHAINS.md#feature-coverage). It has no delegation or unstaking form. Core’s [stake service](../../core/gemstone/src/services/stake/) is a separate integration surface.
