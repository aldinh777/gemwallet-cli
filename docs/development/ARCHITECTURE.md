# Architecture

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · **Architecture** · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

## Find the relevant contract and example

| Area                                              | Owner                                                                                                                                                                                                                          |
| ------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Command line and frontend selection               | [gw](../../cli/src/main.rs)                                                                                                                                                                                                    |
| Terminal events and drawing                       | [Main loop](../../tui/src/lib.rs), [UI](../../tui/src/ui.rs)                                                                                                                                                                   |
| Active wallet, balances, prices and refresh state | [Wallet portfolio](../../core/gemstone/src/services/portfolio/wallet.rs), [holdings](../../core/gemstone/src/services/portfolio/holdings.rs)                                                                                   |
| Screen navigation, dialogs and background tasks   | [Wallet session](../../session/src/app.rs)                                                                                                                                                                                     |
| Browser sessions and wallet views                 | [Server](../../web/src/lib.rs), [actions](../../web/src/actions.rs), [views](../../web/src/view.rs), [browser adapter](../../web/src/adapter/mod.rs)                                                                           |
| Wallet operations and transaction signing         | [Wallet service](../../session/src/wallet_service.rs), [keystore contract](KEYSTORE.md)                                                                                                                                        |
| Local wallet metadata and cached balances         | [Local store](../../session/src/storage.rs)                                                                                                                                                                                    |
| Contacts and payment URI parsing                  | [Contacts](../../session/src/contacts.rs), [payment decoder](../../core/crates/payment/src)                                                                                                                                    |
| Signing messages                                  | [Message formats](../../session/src/message.rs), [wallet service](../../session/src/wallet_service.rs)                                                                                                                         |
| Passwords and archives                            | [Linux unlock cache](../../session/src/unlock_cache.rs), [password changes](../../session/src/rekey.rs), [backups](../../session/src/backup.rs)                                                                                |
| Portfolio and statistics                          | [Currency](../../session/src/display_currency.rs), [statistics](../../session/src/statistics.rs), [price history](../../session/src/network/history.rs)                                                                        |
| Swaps                                             | [Quote scheduling](../../core/gemstone/src/services/swap/round.rs), [review](../../core/gemstone/src/services/swap/review.rs), [form](../../session/src/swap.rs), [submission and tracking](../../session/src/network/swap.rs) |
| RPC transport                                     | [CLI network adapter](../../session/src/network.rs), [Core client architecture](../../core/skills/architecture.md)                                                                                                             |

Cargo path dependencies connect the CLI to Core. Reuse Core’s wire models, chain metadata, derivation, signing and providers.

Each invocation locks its data directory exclusively. Terminal mode runs one app. Browser mode runs one per session and resumes it on successful reload. Both share Gemstone state types. The session loads persisted data and runs network tasks. Core updates portfolio and group statistics.

Only `gw` links both frontends. `gw-tui` renders and translates Crossterm events to [commands](../../session/src/input.rs). The [gw-web adapter](../../web/src/adapter/) maps browser payloads to session operations. Keep local services in `wallet_session`. Share forms, confirmations and [review data](../../session/src/presentation.rs).

## Domain rules

Keep intrinsic behavior on types, pure multi-input decisions in rules modules and I/O in workflow services. Prepare display state before drawing. Keep focus and selection in the terminal app.

## RPC request and client responsibilities

Use named variant fields. Enums encode requests. Clients handle transport, credentials, time, signatures, envelopes and pagination.

- REST uses `FooTarget` in `rpc/target.rs`. See [TronGridTarget](../../core/crates/gem_tron/src/rpc/trongrid/target.rs) and [client](../../core/crates/gem_tron/src/rpc/trongrid/client.rs). Build paths and queries in `path()`, never constants. Override `headers()` for request metadata and `content_type()` for non-JSON bodies.
- Call `self.client.get(target).await` or `self.client.post(target, &body).await` directly as in [AptosClient](../../core/crates/gem_aptos/src/rpc/client.rs). Avoid body enums and duplicate dispatch for `gem_client::Target`. The device client uses `gem_jsonrpc::Target` with `method()`, `body()` and a signed header.
- JSON-RPC uses `FooRpc` in `jsonrpc.rs` and constants in `method.rs`. See [SolanaRpc](../../core/crates/gem_solana/src/jsonrpc.rs).
- Extract private helpers only for shared work such as `TronGridClient::send`, `StellarClient::get_or_not_found` or `SnsClient::get_result`.

| Case               | Shape                                                                                                                                                                                                                                                                                                                                                                 | Reference                                                                                  |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| Path parameter     | `format!` in `path()`. A chain or network segment is a field the target reads; a chain-to-slug map is a pure `fn` with its own test                                                                                                                                                                                                                                   | `TronGridTarget`, Blockscout `/{chain_id}/…`, `alchemy_url`                                |
| Query string       | Part of `path()`; a transport only ever sees a path. One or two fixed parameters are a `format!`; more, or any optional one, is a flat `Serialize` struct rendered by `build_path_with_query` (`None` omitted, values encoded, a slice of pairs for a repeated key). A client without a target yet calls `client.get(path).query(&query)`, which renders the same way | `GemApiTarget`, `CoinMarketsQuery`, Mayan `QuoteQuery`                                     |
| Optional parameter | An `Option` field of the query struct, omitted when `None`, never a second variant                                                                                                                                                                                                                                                                                    | `TransactionsQuery { limit, fingerprint: Option<String> }`, `PaymentsQuery { cursor, .. }` |
| Method and body    | The method calls `post(target, &body)` with the body it has; a POST variant carries nothing the path does not need. `Client` speaks GET and POST; the device client builds `gem_jsonrpc::Target` with a `method()` for PUT and DELETE. A host that multiplexes on the body (HyperCore `/info`, Cardano GraphQL) has a constant path and a variant per query           | `AptosClient::submit_transaction`, `GemDeviceApiTarget`                                    |
| Raw body           | `String` for `text/plain` and form-urlencoded, `Vec<u8>` for binary; the content type from the target's `content_type()`, always a `ContentType` variant, never a `Content-Type` string in `headers()`. A body-carrying request declares `application/json` by default, so only a non-JSON body overrides it                                                          | Bitcoin `sendtx`, Stellar, Algorand, Aptos BCS, `SendSupportImage`                         |
| Credentials        | `fn headers(&self)` on the client, empty when the key is blank (`Option<String>` decided once at construction), passed as `.headers(self.headers())`; a key the host wants in the query is appended by `send` the same way. Transport default headers are backend-only: `RpcClient` has none                                                                          | `JupiterClient`, `NearIntentsClient`, Blockscout `apikey`                                  |
| Request header     | On the target: API version, idempotency key                                                                                                                                                                                                                                                                                                                           | TON emulate                                                                                |
| Signature          | A pure `fn` in `auth.rs` over method, path, body, timestamp and nonce; the client reads the clock and merges the result last. A refreshed token sits behind an injected port                                                                                                                                                                                          | `okx::auth::sign`, `build_device_auth_header`                                              |
| Envelope           | Unwrapped once in a private helper; a typed error body through `get_or_error::<_, ErrorResponse>`; a 404 that means "none" is a value                                                                                                                                                                                                                                 | SNS `Response`, Mayan and THORChain `get_or_error`, Stellar `AccountResult`                |
| Pagination         | The cursor on the variant, the page size a `const`, the loop in the client with a page cap and a repeated-cursor guard; the loop takes a closure that builds the page's variant                                                                                                                                                                                       | `get_transaction_pages`, `AlchemyClient::get_nfts_by_owner`                                |
| JSON-RPC           | `ToJsonRpcRequest` with constants from `method.rs` and typed parameter enums beside it; `requests` then `take_all`; the same enum posted to a path when a REST host has an RPC route                                                                                                                                                                                  | `SolanaRpc`, `EthereumRpc`, Chainflip broker                                               |
| Construction       | `new(client, key)` with `C: Client` already pointed at the host. Never `ReqwestClient::request` from a client: it bypasses `Client` and couples the caller to one transport                                                                                                                                                                                           | `TronGridClient`                                                                           |

**Tests.** Exercise real clients through `MockClient` or `mock_jsonrpc_client`. Specify requests independently of `path()`. Check envelope failures, page paths, broadcast bodies and content types, or merged credentials.

**Redirects.** Use `gem_reqwest::builder()` to prevent cross-host key leaks. Enable redirects at construction only for known redirecting providers.

**Exceptions.** Raw `reqwest` handles byte-capped HTTPS NFT metadata and status-only egress health probes. OKX sends the exact signed string. `gem_reqwest`’s `NativeProvider` implements transport.

### Chain families remain families

Reuse the existing `ChainType` when a network shares its transaction and RPC contracts. Model individual exceptions at the operation that differs. See the [chain checklist](../../core/skills/new-chain-checklist.md).

### Rust build cache

Local Cargo builds need no cache wrapper. Core CI uses sccache through the [Rust setup action](../../.github/actions/setup-rust-ci/action.yml). See [Core setup](../../core/skills/setup.md) for local commands.

### Number parsing: human input vs machine strings

Parse interactive amounts at the input boundary. Carry atomic amounts in typed integers throughout validation, confirmation, and signing. Use the protocol-defined encoding for RPC values and keep display rounding out of transaction construction.
