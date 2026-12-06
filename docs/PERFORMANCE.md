# Performance

Keep terminal input and rendering responsive during wallet, balance, history, and RPC operations. Avoid blocking the event loop on network requests, prepare display values when their inputs change, and keep cached data visible during refresh.

Measure the affected workflow with the same wallet, terminal, and network conditions before and after a change. Use release builds and distinguish local input and rendering latency from provider response times. Follow the [verification matrix](../skills/quality-checks.md).
