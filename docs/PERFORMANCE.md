# Performance

[Product guide](PRODUCT.md) · [Architecture](ARCHITECTURE.md)

Keep terminal input and rendering responsive during wallet, balance, history, and RPC operations. Avoid blocking the event loop on network requests, prepare display values when their inputs change, and keep cached data visible during refresh.

For Portfolio and [Statistics](product/wallet.md#cli-statistics), check the first refresh, a repeat visit and a group switch while requests are in flight. For [Monero](CLI.md#monero-preview), check that scan progress and keyboard input remain responsive. For [swaps](product/swap.md), separate quote latency from the time to open the review.

Measure the affected workflow with the same wallet, terminal, and network conditions before and after a change. Use release builds and distinguish local input and rendering latency from provider response times. Follow the [verification matrix](../skills/quality-checks.md).
