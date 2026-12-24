# Architecture

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · **Architecture** · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

Use this map to trace a terminal action to the Rust module that owns it.

<details>
<summary>On this page</summary>

- [Find the relevant contract and example](#find-the-relevant-contract-and-example)
- [Domain rules](#domain-rules)
- [RPC request and client responsibilities](#rpc-request-and-client-responsibilities)

</details>

## Find the relevant contract and example

| Area | Owner |
| --- | --- |
| Command line and frontend selection | [gw](../../cli/src/main.rs) |
| Terminal events and drawing | [Main loop](../../tui/src/lib.rs), [UI](../../tui/src/ui.rs) |
| Active wallet, balances, prices and refresh state | [Wallet portfolio](../../core/gemstone/src/services/portfolio/wallet.rs), [holdings](../../core/gemstone/src/services/portfolio/holdings.rs) |
| Screen navigation, dialogs and background tasks | [Wallet session](../../session/src/app.rs) |
| Browser sessions and wallet views | [Server](../../web/src/lib.rs), [actions](../../web/src/actions.rs), [views](../../web/src/view.rs), [browser adapter](../../web/src/adapter/mod.rs) |
| Wallet operations and transaction signing | [Wallet service](../../session/src/wallet_service.rs), [keystore contract](KEYSTORE.md) |
| Local wallet metadata and cached balances | [Local store](../../session/src/storage.rs) |
| Contacts and payment URI parsing | [Contacts](../../session/src/contacts.rs), [payment decoder](../../core/crates/payment/src) |
| Signing messages | [Message formats](../../session/src/message.rs), [wallet service](../../session/src/wallet_service.rs) |
| Passwords and archives | [Linux unlock cache](../../session/src/unlock_cache.rs), [password changes](../../session/src/rekey.rs), [backups](../../session/src/backup.rs) |
| Portfolio and statistics | [Currency](../../session/src/display_currency.rs), [statistics](../../session/src/statistics.rs), [price history](../../session/src/network/history.rs) |
| Swaps | [Quote scheduling](../../core/gemstone/src/services/swap/round.rs), [review](../../core/gemstone/src/services/swap/review.rs), [form](../../session/src/swap.rs), [submission and tracking](../../session/src/network/swap.rs) |
| RPC transport | [CLI network adapter](../../session/src/network.rs), [Core client architecture](../../core/skills/architecture.md) |

The CLI depends on Core crates directly through Cargo path dependencies. Core owns wire models, chain metadata, derivation, signing, and provider logic. The CLI owns terminal input, routing, rendering, and local persistence. Reuse existing chain and provider owners when adding a capability.

The terminal and browser use the same Gemstone state types. Each invocation opens the data directory exclusively. Terminal mode creates one app and browser mode creates one per session. A successful browser reload resumes that session. The wallet session supplies persisted data and runs network tasks. Core applies their results to the portfolio and group statistics.

Only the `gw` executable depends on both frontends. The terminal translates Crossterm events into [session commands](../../session/src/input.rs). The [browser adapter](../../web/src/adapter/) maps browser actions directly to session operations. Both use the same forms, confirmation gates and [review data](../../session/src/presentation.rs). Keep terminal rendering in `gw-tui`, browser payloads in `gw-web` and local services in `wallet_session`.

## Domain rules

Put intrinsic behavior on its type. Use an existing rules module for pure decisions with multiple inputs. Keep network and storage operations on the service that owns the workflow. Prepare display state before drawing and keep selection and focus in the terminal application.

## RPC request and client responsibilities

**REST clients own a request target; JSON-RPC clients own a request enum.** Keep paths and request-specific metadata in the target. Credentials, transport, envelope handling, and pagination belong in the client. The deliberate exceptions are listed below.

The enum maps inputs to wire format. Clients own transport, credentials, and time. The two references are [`TronGridTarget`](../../core/crates/gem_tron/src/rpc/trongrid/target.rs) for REST (`FooTarget` in `rpc/target.rs`) and [`SolanaRpc`](../../core/crates/gem_solana/src/jsonrpc.rs) for JSON-RPC (`FooRpc` in `jsonrpc.rs`, method constants in `method.rs`). For a direct GET/POST without shared client work, use [`AptosClient`](../../core/crates/gem_aptos/src/rpc/client.rs); do not add a forwarding `send` helper.

Inspect the [target](../../core/crates/gem_tron/src/rpc/trongrid/target.rs) and [client](../../core/crates/gem_tron/src/rpc/trongrid/client.rs) together; keep examples linked to their implementation instead of maintaining a second code sample here.

Variant fields are named: `GetAccount(String)` does not say what the string is. No path or query string is a `const`; `path()` builds every one. The target implements `gem_client::Target` (`path()`, `headers()` when a request carries one, and `content_type()` when a body is not JSON); the client owns the transport, the credentials, the clock, the signature, the envelope and the pagination loop. A method is `self.client.get(target).await` or `self.client.post(target, &body).await`. For `gem_client::Target`, do not add a body enum or a second dispatch over GET/POST variants to unify these calls; the device client's `gem_jsonrpc::Target` has a separate contract below. A private helper exists only for shared work: credentials (`TronGridClient::send`), a 404 that is a value (`StellarClient::get_or_not_found`), an envelope (`SnsClient::get_result`). A GET-only host needs only `path()`; `GemDeviceApiTarget` is the full shape with `method()`, `body()` and a signed header.

| Case | Shape | Reference |
| --- | --- | --- |
| Path parameter | `format!` in `path()`. A chain or network segment is a field the target reads; a chain-to-slug map is a pure `fn` with its own test | `TronGridTarget`, Blockscout `/{chain_id}/…`, `alchemy_url` |
| Query string | Part of `path()`; a transport only ever sees a path. One or two fixed parameters are a `format!`; more, or any optional one, is a flat `Serialize` struct rendered by `build_path_with_query` (`None` omitted, values encoded, a slice of pairs for a repeated key). A client without a target yet calls `client.get(path).query(&query)`, which renders the same way | `GemApiTarget`, `CoinMarketsQuery`, Mayan `QuoteQuery` |
| Optional parameter | An `Option` field of the query struct, omitted when `None`, never a second variant | `TransactionsQuery { limit, fingerprint: Option<String> }`, `PaymentsQuery { cursor, .. }` |
| Method and body | The method calls `post(target, &body)` with the body it has; a POST variant carries nothing the path does not need. `Client` speaks GET and POST; the device client builds `gem_jsonrpc::Target` with a `method()` for PUT and DELETE. A host that multiplexes on the body (HyperCore `/info`, Cardano GraphQL) has a constant path and a variant per query | `AptosClient::submit_transaction`, `GemDeviceApiTarget` |
| Raw body | `String` for `text/plain` and form-urlencoded, `Vec<u8>` for binary; the content type from the target's `content_type()`, always a `ContentType` variant, never a `Content-Type` string in `headers()`. A body-carrying request declares `application/json` by default, so only a non-JSON body overrides it | Bitcoin `sendtx`, Stellar, Algorand, Aptos BCS, `SendSupportImage` |
| Credentials | `fn headers(&self)` on the client, empty when the key is blank (`Option<String>` decided once at construction), passed as `.headers(self.headers())`; a key the host wants in the query is appended by `send` the same way. Transport default headers are backend-only: `RpcClient` has none | `JupiterClient`, `NearIntentsClient`, Blockscout `apikey` |
| Request header | On the target: API version, idempotency key | TON emulate |
| Signature | A pure `fn` in `auth.rs` over method, path, body, timestamp and nonce; the client reads the clock and merges the result last. A refreshed token sits behind an injected port | `okx::auth::sign`, `build_device_auth_header` |
| Envelope | Unwrapped once in a private helper; a typed error body through `get_or_error::<_, ErrorResponse>`; a 404 that means "none" is a value | SNS `Response`, Mayan and THORChain `get_or_error`, Stellar `AccountResult` |
| Pagination | The cursor on the variant, the page size a `const`, the loop in the client with a page cap and a repeated-cursor guard; the loop takes a closure that builds the page's variant | `get_transaction_pages`, `AlchemyClient::get_nfts_by_owner` |
| JSON-RPC | `ToJsonRpcRequest` with constants from `method.rs` and typed parameter enums beside it; `requests` then `take_all`; the same enum posted to a path when a REST host has an RPC route | `SolanaRpc`, `EthereumRpc`, Chainflip broker |
| Construction | `new(client, key)` with `C: Client` already pointed at the host. Never `ReqwestClient::request` from a client: it bypasses `Client` and couples the caller to one transport | `TronGridClient` |

**Tests.** A client test over `MockClient` or `mock_jsonrpc_client` asserts behaviour the wire shape does not show: an envelope's failure branch, the paths a pagination loop produced, the body and content type of a broadcast, a merged credential header. Do not test `path()` by copying its implementation into the expectation. A wire-contract regression test uses an independently specified request and exercises the real client through its mock transport.

**Redirects.** Backend clients are built from `gem_reqwest::builder()`, which follows no redirects, so a provider key never travels to another host. A client opts in at its own construction only when its upstream is known to redirect.

**Deliberate exceptions.** Two things stay on raw `reqwest` because they are not REST clients: the off-chain NFT metadata fetch (an arbitrary HTTPS URL read under a byte cap) and the egress node health probe (only the status matters). The OKX client sends the string it signed rather than a target, and `gem_reqwest`'s `NativeProvider` is the transport itself.

### Chain families remain families

Reuse the existing `ChainType` when a network shares its transaction and RPC contracts. Model individual exceptions at the operation that differs. See the [chain checklist](../../core/skills/new-chain-checklist.md).

### Rust build cache

Local Cargo builds need no cache wrapper. Core CI uses sccache through the [Rust setup action](../../.github/actions/setup-rust-ci/action.yml). See [Core setup](../../core/skills/setup.md) for local commands.

### Number parsing: human input vs machine strings

Parse interactive amounts at the input boundary. Carry atomic amounts in typed integers throughout validation, confirmation, and signing. Use the protocol-defined encoding for RPC values and keep display rounding out of transaction construction.

[Back to top](#architecture)
