# Nodes, display and diagnostics

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · **Settings** · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

Use `N` for endpoints and `c` for display currency.

## Nodes and explorers

In the CLI, press `N` to open Nodes & Explorers. The page lists active wallet networks first, with the standard networks ordered by portfolio value. The remaining networks are grouped by ecosystem. When Monero is disabled, its Nodes row appears in the privacy group after Zcash.

Use `/` to filter. Open the network, then the RPC or explorer list with Enter or `l`. Press `h` or Esc to step back within Nodes. Esc clears an active filter first. At the unfiltered chain list, only Esc closes Nodes.

| List | Controls |
| --- | --- |
| Global RPC endpoints | Enter selects an endpoint, `t` tests the list, `a` adds an endpoint and `d` deletes one. |
| Explorers | Enter selects an explorer. |
| Monero RPC | Enter or `a` edits the daemon, `t` tests it and `d` restores the default. |
| Monero explorer | Enter copies the URL. |

RPC requests can reveal addresses to the selected provider. Review the [Monero scanning and sending notes](../CLI.md#scan-receive-and-send) when selecting a node.

## Display currency

Press `c` on Wallets, Portfolio overview, or Statistics to choose the global display currency. Use `j`/`k` or the arrow keys to move through the Fiat and Tokens groups. Press `/` to search, then Enter or Esc to return to the filtered list. Press Enter in the list to select a currency. Tokens include active assets across local wallets. Native ETH has one display-currency entry across Ethereum and its supported networks. When native Bitcoin is active, `sat` appears directly below BTC and uses the same USD quote at 100,000,000 sat per BTC. Hyperliquid DeFi positions are excluded from the picker. USD is the default. EUR, IDR, and JPY use units per USD, and active cryptocurrencies use their individual USD prices. The choice persists across restarts. A missing exchange rate leaves converted values unavailable. Prices, balances, and market gains or losses use the selected unit. The CLI compares the value of today's holdings in that currency now and at the start of the selected period. Holding one BTC gives zero market PnL in BTC or sats. An asset that falls less than BTC gains value in BTC. Group totals compare the combined values at both times. Gains are green, losses are red, and a flat change is muted. A dash means the required price history is unavailable. For EUR, IDR, and JPY the CLI uses daily ECB reference rates from [Frankfurter](https://frankfurter.dev/). Portfolio labels the estimate and shows the FX dates. Statistics omits the FX date line in both the overview and asset detail. The CLI uses the latest published rate for current values and estimates which rate was available at the start of the period using a 15:00 UTC publication cutoff. On weekends and holidays the same rate can apply to both dates. If a refresh fails, the last loaded conversion stays visible and PnL shows a dash.

The CLI rounds IDR estimates of one rupiah or more to whole rupiah and uses a comma as the thousands separator, for example `Rp32,000`. Values below one rupiah show up to three decimal places, for example `Rp0.123`. Positive values below that precision display as `<Rp0.001`.

## Debug

Start with `DEBUG=1 gw` and press `0` to open Debug. Otherwise the shortcut is hidden and inactive, and session logging is off. Debug keeps the latest 1,000 entries in memory. Press `a` for all entries, `i` for information or `e` for errors. Use the arrows to select a row or pan across long lines. Press Enter or click a row to open it. Use `Ctrl+U` and `Ctrl+D` to move half a page up or down in the log list and open details. You can also scroll with the wheel or arrows, or use Page Up and Page Down in details. Press Escape or `h` to return.

Each row shows the log time in UTC with milliseconds. Request rows show the HTTP method, host, up to six RPC methods, status and elapsed time. HTTP status colors are green for 2xx, cyan for 3xx, yellow for 4xx and red for 5xx. Request time shifts from green through yellow at 500 ms to red at 1,500 ms.

Open a row to see the endpoint, decoded query parameters in request order, app-supplied request headers, formatted JSON or URL-encoded form payload and response headers and data when available. Empty sections are skipped. Press `b` to hide or show response data across requests. This changes visibility only. **Request details show provider credentials in plain text**, including API keys, URL passwords, authorization headers, cookies and JSON credentials. Keep this screen out of recordings and shared screenshots.

Debug masks wallet signing fields and signed broadcast payloads. It displays formatted JSON and text responses. Binary responses and bodies over 64 KiB show their size. Formatted request details and response data are each capped at 64 KiB. Statistics and price errors identify the network or provider and include HTTP or JSON-RPC codes when available.

See [directory and backup options](../CLI.md#protect-and-restore-your-wallets) and [refresh settings](../CLI.md#portfolio-and-statistics) for configuration outside the interface.
