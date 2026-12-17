# Portfolio and assets

[Product guide](../PRODUCT.md) · [CLI guide](../CLI.md) · [Networks](../CHAINS.md)

Portfolio groups holdings under an asset. Open a row to see the addresses and networks behind it. The same ticker can appear on more than one network.

Press `p` on a Portfolio row to pin or unpin it for the selected wallet. A star marks pinned rows. Pinned rows come first within each table — Native Assets, Contract Tokens and Hyperliquid DeFi. A pin follows the displayed group across its holdings. Native coins and contract tokens with the same symbol can be pinned independently.

## Networks and tokens

In Portfolio, **Add Chain** is available for Multichain wallets. In Singlechain wallets, **Add Chain** is gray and `a` has no effect.

In Portfolio, **Add Token** is gray when the selected row has no network that supports custom tokens. When it is available, pressing `t` opens the token form on a supported network from that row. Press `Ctrl+F` in Add Token to find tokens for the displayed wallet address on the selected network. The picker shows names and contract addresses or token IDs. Ethereum uses Blockscout, BNB Smart Chain uses Binplorer, and HyperEVM uses the holdings shown by HyperEVMScan. On X Layer, the selected RPC node supplies transfer events involving the address from its last ten outgoing transactions. This can include tokens already sent away and miss incoming transfers. Other supported networks use their account asset lists. Already enabled tokens are omitted. Use the arrow keys or `j` and `k` to move, Space to check tokens and Enter to add the selection. Esc returns to manual entry. The picker distinguishes unavailable discovery, incomplete results and an empty scan.

## Prices and balances

Portfolio and Statistics use Gem API prices first. When a token has no usable USD quote, the CLI requests its price and 24-hour change from DefiLlama by network and contract address. If a provider returns only a current price, the CLI still shows the balance value. A nonzero priced holding with missing history makes the combined change unavailable.

Portfolio and Statistics count spot HYPE only in Native Assets, using the native price and its change over the selected period. Hyperliquid DeFi shows only Earn for HYPE and combines Spot and Earn for other tokens. The table appears below Native Assets and Contract Tokens when any of those DeFi balances is nonzero. Each DeFi token shows its balance, the current Hyperliquid price, and the balance value. When a reference price is available for the period, the price shows the percentage change and the balance value shows the change in the selected display currency. The portfolio total counts each spot balance once and includes Earn supply.

For non-spendable balances, see [staking and locked funds](stake.md). For conversions, see [display currency](settings.md#display-currency). [Statistics](wallet.md#cli-statistics) explains the time ranges and when a change is unavailable.
