# Performance

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · **Performance**

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

Keep network I/O off the event loop. Recompute display values when inputs change. Keep cached data visible during refresh.

- Test Portfolio and [Statistics](PORTFOLIO.md#cli-statistics) on first refresh, revisit and mid-request group switch.
- Check [Monero](../CLI.md#monero-preview) scan progress and keyboard response.
- Time [swap](TRANSACTIONS.md#swaps) quotes and review opening separately.

Compare release builds before and after under identical wallet, terminal and network conditions. Measure input, rendering and provider latency separately. Follow the [verification matrix](../../skills/quality-checks.md).
