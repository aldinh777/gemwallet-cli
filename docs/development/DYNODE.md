# Dynode

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · **Dynode**
<!-- nav:end -->

[Dynode](../../core/apps/dynode) optionally proxies chain RPCs, provider services or both. The CLI runs independently. See [Nodes and explorers](SETTINGS.md#nodes-and-explorers).

Run from `core/`.

```sh
cargo run -p dynode
```

Configure [Dynode](../../core/apps/dynode) with these files.

- `config.yml`: listener address, port, and metrics prefix/source.
- `chains.yml`: node inventory, monitoring, request settings, allowlists, and cache rules. Additional `chains*.yml` files load in filename order and override matching chains.
- `routes.yml`: provider services, endpoints, request settings, allowlists, and cache rules.

Supply the family files you need. Chains and provider routes share the cache implementation but have separate `cache.memory.max` budgets. Keep `allowlist` and `cache` rules separate.

## Routes

Use `/<chain>` for RPC and `/<source>/<service>/<path>` for providers. `source` identifies the caller.

For `group: [indexer, nft]`, use `/<source>/<group>/<service>/<path>` to label metrics and logs. Omitting the group selects the first. Groups share cache, quota and cooldowns. Route names must differ from groups.

```mermaid
flowchart TD
    Request["Provider request"] --> Route{"Route exists and request allowed?"}
    Route -->|No| Error["JSON error"]
    Route -->|Yes| Cache{"Cached response?"}
    Cache -->|Hit| Response["Return response"]
    Cache -->|Miss| Endpoint["Select endpoint"]
    Endpoint --> Headers["Forward allowed headers and apply endpoint headers"]
    Headers --> Upstream["Forward request upstream"]
    Upstream --> Filter["Filter response headers and cache when configured"]
    Filter --> Response
```

The local FastNear example allows:

```sh
curl http://localhost:3000/api/fastnear_transfers/
```

`/health` reports process health; `/metrics` exposes Prometheus metrics.

## Caching

Each host caches successful responses in memory. Split each family’s budget evenly across chain or route namespaces. Expire by rule TTL and evict oldest first.

Only matching cache rules apply.

| Rule                 | Matches                                                                                                                                                                                                                                                                                            | Example                                                                                                                  |
| -------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------ |
| `rpc_method`         | a JSON-RPC method                                                                                                                                                                                                                                                                                  | Solana `getEpochInfo`                                                                                                    |
| `path` with `params` | an HTTP path and method, and top-level JSON body fields equal to `params`; a path ending in `/**` matches everything under it                                                                                                                                                                      | TON `/api/v3/runGetMethod` whose `method` is `get_pool_address`, Algorand `/v2/assets/**`                                |
| `contracts.methods`  | contract calls decoded from the request: an `eth_call` to one of `addresses` with one of the 4-byte `identifiers`, a Sui transaction whose Move calls are all in `identifiers` on one of `addresses`, or a Solana `getProgramAccounts` of one of `addresses`; the address `*` matches any contract | Uniswap v3 factory `getPool`, Cetus `factory::pool_simple_info`, Meteora DAMM v2 pools, ERC-20 `decimals()` of any token |

Keys depend on request content. Callers share entries.

| Request           | Key                                                                     |
| ----------------- | ----------------------------------------------------------------------- |
| JSON-RPC call     | host, path with its query, method and params; the call `id` is left out |
| Any other request | host, HTTP method, path with its query and the full body                |

Skip JSON-RPC `null`, empty or zero hex (`0x` or a zero word) and `[]` to avoid hiding newly available data (`test_empty_answers_are_not_cached`).

Cache batch calls separately. Group misses by override, send groups concurrently and restore call order. Failed groups return per-call errors without losing other results (`test_batch_calls_follow_their_overrides`).

Use only override headers on overrides. Forwarding active-node headers risks leaking credentials.

[Swaps](TRANSACTIONS.md#rules) cache pool metadata and discovery. Price quotes live and compare pools locally by amount.

| Chain                     | Request                                                                                                                         | TTL   |
| ------------------------- | ------------------------------------------------------------------------------------------------------------------------------- | ----- |
| Ethereum and EVM networks | `eth_call` `getPool` to the Uniswap v3, Pancake, Aerodrome, Aero, Oku and Wagmi factories                                       | `1d`  |
| Ethereum and EVM networks | `eth_call` `getSlot0` to the Uniswap v4 StateView; the wallet reads it only to learn whether a pool exists, never for its price | `1d`  |
| Sui                       | `SimulateTransaction` calling Cetus `factory::new_pool_key`, `factory::pool_simple_info` or `factory::pool_id`                  | `1d`  |
| Solana                    | `getProgramAccounts` of the Meteora DAMM v2 and DLMM, Raydium CPMM and Raydium AMM v4 programs, the pools that hold a pair      | `1d`  |
| Aptos                     | `/v1/view` of Hyperion `pool_v3::liquidity_pool_address_safe` or `pool_v3::liquidity_pool_info`                                 | `1d`  |
| TON                       | `runGetMethod` `get_wallet_address`, `get_pool_address` or `get_vault_address`                                                  | `30d` |

## Transaction broadcast metrics

- `dynode_transaction_broadcasts_total` counts each recognized completed request once after retries. A 2xx with a decoded nonempty transaction ID means RPC acceptance only. Failure can still mean submission.
- `dynode_transaction_broadcast_latency_milliseconds` measures completion including retries. Both metrics use `chain`, `source`, `group`, `service` and `outcome` (`success` or `failure`). Never label IDs, addresses, bodies or free-form errors.
- Webhook classifiers cover single JSON-RPC calls and recognized HTTP/gRPC paths regardless of webhook delivery. Exclude batches, unknown requests, early rejections and cancellations. Count resubmissions separately.
- With `relay: true` on a URL or override, the responding Dynode counts, logs and notifies. The forwarder does so only on timeout or connection failure (`test_relay_broadcast_counts_only_when_the_relay_does_not_answer`). HyperCore forwarding to EU uses `../infra` region files.

`Broadcast accepted` logs request and transaction IDs. `Broadcast failed` logs group and error. Both include chain and final hostname after retries and overrides (`unknown` if absent). Exclude credentials, paths, queries, bodies, transaction payloads, error data and upstream URLs.

Keep chain decoder errors. Fall back to `error`, `error.message` or `message`, then a generic summary or bounded transport reason. Limit messages to one line and 1,024 characters. Alloy indexes `log_type="broadcast"`. Counts cover retained indexed logs and can differ from Prometheus. Query older Loki logs without that filter.

## Node monitoring

Each chain provider defines status and profile checks.

### Core rules

- Choose the first configured node passing status, profile, sync and optional `monitoring.trigger.latency` checks.
- Switch atomically only if the active URL stayed unchanged during observation.
- Monitoring changes the shared URL. Retries affect one request.

### Failure-triggered checks

Active URL thresholds control checks.

- `trigger.failures`: consecutive retryable failures.
- `trigger.rate`: retryable failure percentage within `trigger.window`, after at least `trigger.failures` failed requests.
- `trigger.latency`: maximum acceptable latency for one node monitoring observation before alternatives are checked.

Count transport errors and matching `retry.errors` responses. Check status-only rules first, then `retry.ignore` before message matches. Match case-insensitive substrings in JSON `error` or `error.message` at any status unless a specific status is also required. Ignore empty rules, blank patterns, cache hits and fallback attempts. The window doubles as cooldown.

```yaml
retry:
  errors:
    - status: 503
    - message: "rate limit"
    - status: 400
      message: "502 Bad Gateway"
  ignore:
    - message: "execution reverted"
```

The rolling rate uses bounded time buckets, so memory use does not grow with request volume.

### Monitoring cycle

Monitoring runs only for chains with more than one configured URL.

```mermaid
flowchart TD
    Poll["Poll chain at configured interval"] --> Current["Read active URL"]
    Current --> Preferred{"Active URL is first?"}

    Preferred -- "Yes" --> CheckActive["Observe active URL"]
    CheckActive --> ActiveHealthy{"Healthy and in sync?"}
    ActiveHealthy -- "Yes" --> Keep["Keep active URL"]
    ActiveHealthy -- "No" --> CheckRemaining["Check URLs in priority order until one is usable"]

    Preferred -- "No" --> CheckEarlier["Observe active URL, then check eligible URLs in priority order"]
    CheckRemaining --> Select["Apply ordered selection policy"]
    CheckEarlier --> Select

    Select --> CurrentHealthy{"Active URL healthy and in sync?"}
    CurrentHealthy -- "Yes" --> Earlier["Search only earlier URLs"]
    CurrentHealthy -- "No" --> FullList["Search full configured list"]
    Earlier --> Candidate["Choose first healthy, in-sync URL"]
    FullList --> Candidate

    Candidate --> Found{"Candidate found?"}
    Found -- "No" --> Keep
    Found -- "Yes" --> Switch["Switch only if active URL is unchanged"]
    Switch --> Record["Update metrics and log reason"]
```

### Observing one URL

```mermaid
flowchart TD
    Start["Build client with configured headers"] --> Status["Provider: get_node_status"]
    Status --> StatusResult{"Status succeeded?"}
    StatusResult -- "No" --> Error["Record unhealthy observation"]
    StatusResult -- "Yes" --> Profile["Run configured node-check profile"]
    Profile --> ProfileResult{"Checks succeeded?"}
    ProfileResult -- "No" --> Error
    ProfileResult -- "Yes" --> Healthy["Record status observation"]
    Healthy --> Sync{"In sync?"}
    Sync -- "Yes" --> Usable["Eligible for selection"]
    Sync -- "No" --> Unusable["Not eligible for selection"]
```

Providers implement `get_node_status` (e.g. EVM `eth_blockNumber`). Skip profiles after status failure.

All profiles verify chain identity and latest block.

- `basic` performs no additional checks.
- `wallet` checks the configured address balance on every chain and adds richer chain-specific checks where available.
- `parser` verifies the latest block number and that the node can return transactions for a recent block.

Failed required checks make the observation unhealthy. Optional checks may be recorded as warnings without rejecting the node.

### Ordered selection

Assume URLs are configured as `A, B, C`, where `A` has the highest priority.

| Active URL | State     | Eligible search range | Result                                               |
| ---------- | --------- | --------------------- | ---------------------------------------------------- |
| `A`        | Healthy   | None                  | Keep `A`; lower-priority URLs are not checked        |
| `A`        | Unhealthy | `A, B, C`             | Select the first healthy URL                         |
| `B`        | Healthy   | `A`                   | Return to `A` when it is healthy; otherwise keep `B` |
| `B`        | Unhealthy | `A, B, C`             | Select the first healthy URL                         |
| `C`        | Healthy   | `A, B`                | Prefer `A`, then `B`; otherwise keep `C`             |

Within threshold, priority outranks speed and block height.

### Endpoint construction

Trim trailing base separators. Insert a separator only for a nonempty path lacking one. Authenticated endpoints may distinguish `/v1/key` from `/v1/key/`.

### Metrics

Each observed URL publishes its last check success, sync state, latest and current block, check latency, and check timestamp. A cycle counter distinguishes `scheduled` checks from `failure_trigger` checks.

Node-switch metrics use the same stable reasons as request retries: `status=<code>`, `timeout`, `connect_error`, `transport`, `response_body`, `response_decode`, `invalid_rpc_batch`, and the uncategorized fallback `request_error`. Profile failures use `request_error`. Malformed non-2xx JSON-RPC responses retain their HTTP status in retry metrics; malformed 2xx responses use `response_decode` or `invalid_rpc_batch`. Parsing failures remain retryable, and retry limits and routing are unchanged.

`Upstream error` includes request ID, chain, hostname, HTTP method, RPC methods or HTTP path, reason and latency. Limit decode details to status, parser category, line and column, batch details to status and bounded reason, transport details to stage. Exclude raw exceptions, keyed URLs and response bodies. Monitoring logs use `upstream`, `request` or `node_check` and provider message. Never label raw provider errors.

`Retry attempt` logs attempt, preceding reason, `original_host`, `failed_host` and fallback `remote_host` after overrides. Strip credentials, paths and queries. Use `unknown` for missing or legacy hosts. The chart counts attempts per minute by original host, failed → fallback transition, attempt and reason. Retries can repeat and fail.

### Code map

- [Monitoring worker](../../core/apps/dynode/src/monitoring/worker.rs): creates one monitor per eligible chain.
- [Chain monitor](../../core/apps/dynode/src/monitoring/chain_monitor.rs): schedules periodic and failure-triggered checks.
- [Node health evaluator](../../core/apps/dynode/src/monitoring/evaluator.rs): observes eligible URLs and applies switches.
- [Node observer](../../core/apps/dynode/src/monitoring/node_observer.rs): creates one chain-provider observation.
- [Selection policy](../../core/apps/dynode/src/monitoring/selection.rs): applies configured priority and recovery behavior.
- [Telemetry](../../core/apps/dynode/src/monitoring/telemetry.rs): records observations and switch outcomes.
- [Node service](../../core/apps/dynode/src/node_service.rs): routes requests through the active URL and handles per-request retries.
- [URL construction](../../core/crates/gem_client/src/query.rs): joins base endpoints and request paths.
