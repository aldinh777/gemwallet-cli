# Nodes, display and diagnostics

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · **Settings** · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

## Nodes and explorers

Press `N`. Active networks come first, standard networks by portfolio value, then ecosystems. Disabled Monero follows Zcash under privacy.

Filter with `/`. Enter or `l` opens a network or list. Back with `h` or Esc. Esc clears filters first and alone closes the unfiltered chain list.

| List                 | Controls                                                                                 |
| -------------------- | ---------------------------------------------------------------------------------------- |
| Global RPC endpoints | Enter selects an endpoint, `t` tests the list, `a` adds an endpoint and `d` deletes one. |
| Explorers            | Enter selects an explorer.                                                               |
| Monero RPC           | Enter or `a` edits the daemon, `t` tests it and `d` restores the default.                |
| Monero explorer      | Enter copies the URL.                                                                    |

RPC requests can reveal addresses to the selected provider. Review the [Monero scanning and sending notes](../CLI.md#scan-receive-and-send) when selecting a node.

## Display currency

Press `c` in Wallets, Portfolio overview or Statistics. Navigate Fiat and Tokens with `j`/`k` or arrows. Search with `/`, return to matches with Enter or Esc, then press Enter to select. The global choice persists. USD is the default.

- Active assets across wallets share one native ETH entry. Active BTC adds `sat` below it at 100,000,000 sat/BTC. Hyperliquid DeFi positions are excluded.
- Convert prices and balances using each asset’s USD price or fiat units per USD. Missing rates leave conversions unavailable.
- Compare today’s holdings in the selected unit at both dates. Group P&L compares combined totals. BTC held in sats has zero change. Gains appear green, losses red, flat muted and missing history as a dash.
- EUR, IDR and JPY use daily ECB rates via [Frankfurter](https://frankfurter.dev/). Use the latest rate now and a 15:00 UTC cutoff to estimate historical availability. Holidays and weekends can repeat rates. Only Portfolio shows FX dates. Failed refresh keeps the last conversion and clears P&L.

IDR rounds to whole rupiah (`Rp32,000`), up to three decimals below one (`Rp0.123`), then `<Rp0.001` for smaller positive values.

## Debug

Run `DEBUG=1 gw` and press `0` for the latest 1,000 in-memory entries. Otherwise logging and the shortcut stay disabled.

- Filter with `a` (all), `i` (info) or `e` (errors). Arrows select or pan. Enter or click opens details. Esc or `h` returns.
- Scroll with arrows, wheel or `Ctrl+U`/`Ctrl+D` (half page). Details also support Page Up/Down.

Rows show UTC milliseconds, HTTP method, host, up to six RPC methods, status and duration. Status colors run green (2xx), cyan (3xx), yellow (4xx), red (5xx). Duration turns yellow at 500 ms and red at 1,500 ms.

**Debug exposes provider credentials in plain text**, including API keys, URL passwords, authorization headers, cookies and JSON credentials. Avoid recordings and shared screenshots. `b` only toggles response visibility across requests.

Details include endpoint, ordered decoded query, app headers, JSON or form payload and available response headers and data. Debug masks signing fields and signed broadcasts. Formatted requests and responses each cap at 64 KiB. Binary or oversized responses show size. Price and Statistics errors include provider or network and available HTTP or JSON-RPC codes.

See [directory and backup options](../CLI.md#protect-and-restore-your-wallets) and [refresh settings](../CLI.md#portfolio-and-statistics) for configuration outside the interface.
