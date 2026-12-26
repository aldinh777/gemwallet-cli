# Core integrations

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · **Integrations** · [Dynode](DYNODE.md)
<!-- nav:end -->

## Recipient input and deep links

### Pasting a payment request

Paste an address or payment URI into [Contacts](TRANSACTIONS.md#contacts) → Address. The [editor](../../session/src/contacts.rs) uses Core’s [decoder](../../core/crates/payment/src) for recipient, network and supported memo. It discards amounts. Changing address or network clears the memo.

Verify address and memo before [Send](TRANSACTIONS.md#send). Pasting never authorizes payment. Receive shares an address QR. The CLI has no camera scanner or OS URL handler.

### Core link routing

[Gemstone](../../core/gemstone/src/deeplink.rs) handles `gem://` and `https://gemwallet.com/` for navigation clients. [gw](../CLI.md#protect-and-restore-your-wallets) cannot open these links.

- [Deep link parsing and building](../../core/crates/links/src/deeplink.rs)
- [URL action routing](../../core/crates/links/src/url_action.rs) — WalletConnect and deep links are routed before payments
- [Target preparation](../../core/gemstone/src/services/navigation/mod.rs) returns `GemNavigationTarget` for deep links or `GemCodeOutcome` for scans (open, pair, prepare payment or explain failure).
- [Support message links](../../core/crates/support/src/text.rs)

## Device services in Core

`gw` handles [storage](../../session/src/storage.rs), [unlock](../CLI.md#unlock-and-lock) and [provider requests](../../session/src/network.rs) locally without device registration, push subscriptions or device WebSocket. Refreshes can disclose addresses to providers.

Device signatures authenticate clients. Wallet signatures prove account control.

### Authentication

Use Ed25519 [HTTP Message Signatures (RFC 9421)](https://www.rfc-editor.org/rfc/rfc9421) with SHA-256 [Content-Digest (RFC 9530)](https://www.rfc-editor.org/rfc/rfc9530). Scope wallet requests with `Gem-Wallet-Id` outside the URL.

```
GET /v1/devices/transactions?asset_id=near&limit=5
Gem-Wallet-Id: view_near_alice.near
Content-Digest: sha-256=:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=:
Signature-Input: device=("@method" "@path" "@query" "content-digest" "gem-wallet-id");created=1762870000;keyid="<device_id_hex>"
Signature: device=:<base64 Ed25519 signature>:
```

Sign method, path, raw query (`?` if absent), digest and wallet header when present. `created` uses Unix seconds. `keyid` is the 64-hex Ed25519 public key.

```
"@method": GET
"@path": /v1/devices/transactions
"@query": ?asset_id=near&limit=5
"content-digest": sha-256=:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=:
"gem-wallet-id": view_near_alice.near
"@signature-params": ("@method" "@path" "@query" "content-digest" "gem-wallet-id");created=1762870000;keyid="<device_id_hex>"
```

Require exact spelling, `device` label, component order, `created` then `keyid` and one `sha-256` digest. Reject extra parameters and unsigned wallet IDs.

The legacy protocol uses the `Gem` header for `/v3` and `/v2` requests.

```
Authorization: Gem base64(<device_id_hex>.<timestamp_ms>.<wallet_id>.<body_hash_hex>.<signature_hex>)
```

Five dot-separated parts: the 64-hex Ed25519 public key, the Unix timestamp in milliseconds, the wallet id (empty for a non-wallet endpoint, which leaves `..` between the timestamp and the hash), the SHA256 of the body, and the 128-hex Ed25519 signature over `{timestamp}.{method}.{path}.{walletId}.{bodyHash}`. Under `/v3` the signed path is the path and the raw query string exactly as sent; under `/v2` it is the path alone:

```
1706000000000.GET./v3/devices/transactions?asset_id=ethereum&limit=5.multicoin_0x742d35Cc6634C0532925a3b844Bc9e7595f0bEb.e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855
```

The backend checks the body hash on every signed request, including requests without a body, and keeps the timestamp within the configured tolerance.

The `gem_auth` crate implements both schemes. Core handles signing with the device key. [Keystore v4](KEYSTORE.md), [HTTP message signature](../../core/crates/gem_auth/src/http_signature.rs), [`Gem` header](../../core/crates/gem_auth/src/device_signature.rs)

### Device key storage

`GemDeviceKeyService` generates an Ed25519 pair on first read, persists `device_private_key` and `device_public_key` in caller-supplied `GemSecureStore` and caches them for the process.

### Device record and subscriptions

Each install’s `Device` holds push token, locale, currency, app version, push and alert flags and `subscriptionsVersion`. Subscription changes bump the version.

```
GET/POST/PUT  /v1/devices          GET  /v1/devices/is-registered
GET/POST/DELETE  /v1/devices/subscriptions
```

Subscribe before wallet-scoped calls such as `/v1/devices/assets` to avoid `404`.

```mermaid
flowchart LR
    Start["App start"] --> Sync["One device sync, concurrent callers join it"]
    Triggers["Wallet import or delete, currency, push token, wallet observer"] --> Check{"Local state changed?"}
    Check -- no --> Skip["No requests"]
    Check -- yes --> Sync
    Sync --> Subs["Reconcile subscriptions"]
    Sync --> Device["PUT device"]
    Subs --> Record["Record what was published"]
    Device --> Record
```

[GemDeviceService](../../core/gemstone/src/services/device/mod.rs) registers first, serializes sync and checkpoints published state. Always check the remote record at startup and recreate it if missing. Stop on registration failure and retry next sync.

[GemSubscriptionService](../../core/gemstone/src/services/subscription/mod.rs) compares local wallets with `GET /v1/devices/subscriptions` on first publication (including reinstalls) or version mismatch. Add missing addresses by wallet and chain. Remove stale wallets entirely. After 120 inactive days the backend drops subscriptions and resets the version to `0`.

Import, deletion and chain setup bump the local version. Compare new device fields during sync. Sync `set_push_enabled` immediately to read the platform token and `set_price_alerts_enabled` immediately for background delivery.

#### Synchronization rules

- A wallet-scoped request never runs for a wallet the backend was not told about.
- Concurrent triggers produce one sync, not one per caller.
- Published state is recorded only after a successful sync; a failed sync leaves the divergence for the next trigger.
- Adding a wallet never removes other wallets' subscriptions; deleting one removes its own.
- Outside the app-start check, nothing changed since the last sync means no requests.

### WebSocket stream

Authenticate `wss://api.gemwallet.com/v1/devices/stream` once at upgrade. `api websocket_stream` replays up to `DeviceStreamHistoryLimit` missed events (default 25) and batches prices every 5 seconds.

Client messages are `{"type": ..., "data": {"assets": [...]}}` with the type `subscribePrices` (the first request on every connection, answered with current USD prices and fiat rates), `addPrices` (prices for the expanded set, no rates), `unsubscribePrices` and `getPrices` (once). `subscribeRealtimePrices` and `unsubscribeRealtimePrices` are still accepted and ignored.

`StreamEvent` defines server events.

| `event`                               | Payload                                                                            |
| ------------------------------------- | ---------------------------------------------------------------------------------- |
| `prices`                              | prices and optional fiat rates                                                     |
| `balances`                            | wallet and affected asset ids                                                      |
| `transactions`                        | wallet, transaction ids and affected asset ids (no separate balance event follows) |
| `priceAlerts`                         | affected asset ids                                                                 |
| `nft`, `perpetual`, `fiatTransaction` | affected wallet id                                                                 |
| `walletConfiguration`                 | wallet id whose configuration must be refreshed                                    |
| `inAppNotification`                   | wallet id and notification                                                         |
| `support`                             | support-stream event                                                               |

Balance and transaction events carry `assetIds` arrays. The server closes the connection when a client message cannot be processed, so the client reconnects and replays its subscriptions instead of keeping a silently failed one.

#### Core stream lifecycle

- `GemStreamService` handles eligibility, preparation, device sync, reconnect resets and currency. Native observers manage foreground state, session, socket I/O, cancellation and ordering. Never open in background. Finish the old observer before switching wallets.
- Rebuild price subscriptions from enabled assets on setup or toggles. Avoid `POST /v1/prices`. Keep detail and swap requests across reconnects. Clear on wallet switch.
- Serialize updates, retain failed sends and reset sent state on reconnect.
- Apply events in order, rates before subsequent prices. `decode_event` handles local prices, rates, notifications and support. Run `sync` for balance, transaction, NFT, perpetual, alert and fiat follow-ups outside the socket loop to avoid delaying snapshots.

The server pings every 30 seconds and closes a connection that leaves two pings unanswered; on shutdown it sends a close frame before draining. Core models: [message types](../../core/crates/primitives/src/stream.rs), [price payload](../../core/crates/primitives/src/websocket.rs).

### Wallet authentication

Endpoints that act for a wallet (rewards and referrals, for example) also need proof of wallet ownership: the client fetches a nonce from `GET /v1/devices/auth/nonce` (`{"nonce", "timestamp"}`), signs the `AuthMessage` `{"chain", "address", "authNonce": {"nonce", "timestamp"}}` serialized as JSON with the wallet key (Keccak256 then ECDSA on Ethereum, hex with `0x`), and sends it in the body beside the payload:

```json
{
  "auth": {
    "deviceId": "…",
    "chain": "ethereum",
    "address": "0x…",
    "nonce": "…",
    "signature": "0x…"
  },
  "data": { "code": "myusername" }
}
```

The request is still device-authenticated: the signed `Content-Digest` binds the wallet-signed body to the request. The wallet signature is accepted only in its low-S form, so one nonce has exactly one valid signature encoding. Wire format: [wallet signature verification](../../core/crates/gem_auth/src/signature.rs), [auth primitives](../../core/crates/primitives/src/auth.rs).

## WalletConnect Pay in Core

The [payment crate](../../core/crates/payment/src) and Gemstone handle merchant payments. The terminal supports [recipient decoding](#recipient-input-and-deep-links) only. No checkout, verification web view or WalletConnect session.

### Payment links

Pass a WalletConnect Pay ID or Solana Pay transaction URL and wallet addresses to `GemPaymentService`. Handle transfer review, verification or final status before proceeding.

### Gateway

Base `https://api.pay.walletconnect.com/v1/gateway/payment/{payment_id}`, headers `WCP-Version: 2026-02-18`, `App-Id` (the WalletConnect project id) and `Client-Id` (a UUID minted per process).

| Call                                     | Request                                                 | Answer                                                                                                                                                                                           |
| ---------------------------------------- | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `POST …/options?includePaymentInfo=true` | `accounts`: CAIP-10 accounts of the wallet's EVM chains | `info` (status, merchant, price), `options` (one per payable asset: `id`, `account`, CAIP-19 `amount`, optional inline `actions`, optional `collectData`), optional response-level `collectData` |
| `POST …/fetch`                           | `optionId`, `data`                                      | `actions` the wallet must perform, or the error `IC data required`                                                                                                                               |
| `POST …/confirm`                         | `optionId`, `results` (one per action, in order)        | status                                                                                                                                                                                           |
| `GET …/status?maxPollMs=0`               |                                                         | status, `info.txId` once the payment settled                                                                                                                                                     |

- Keep wallet accounts only. Checksum incoming lowercase EVM token IDs. Empty selection returns `PaymentError::NoPaymentOptions`.
- Each `/options` invalidates previous IDs. Reselect by asset ID. Bind `/confirm` to the current option and corresponding `/fetch` when required.
- Use inline actions directly (usually tokens). Refetching them fails. Coin and `build` options require `/fetch`.
- The transaction and typed data carry the quote deadline. Late signatures can fail on chain.
- The provider accepts `succeeded` and `processing` from `/confirm`. Other states return `PaymentError::Status`.
- Response-level `collectData` covers submitted accounts and overrides per-account verification. Verify before signing and reload options.

### Actions

Map inline or fetched actions to one `PaymentAction`. Reject other shapes with `PaymentError::InvalidRequest` before confirmation.

| Gateway actions                                                  | `PaymentAction`                     | The wallet                                                                                                                                        | Checks before it is accepted                                                                                                                |
| ---------------------------------------------------------------- | ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `eth_sendTransaction`                                            | `Send { recipient, data }`          | Signs and broadcasts the router call the gateway built, pays its gas                                                                              | `from` is the quote's account, `chainId` is the quote's chain, `value` equals the quote                                                     |
| `eth_signTypedData_v4`                                           | `Sign(TypedDataTransfer)`           | Signs a Permit2 `PermitTransferFrom` or an EIP-3009 `ReceiveWithAuthorization`; the gateway's relayer sends it, so the payment has no network fee | Signer and `from` are the quote's account, `chainId` matches, token and amount equal the quote, the typed data names its verifying contract |
| `eth_sendTransaction` + `eth_signTypedData_v4`                   | `ApproveAndSign { approval, sign }` | Sends an ERC-20 approve first, then signs the permit; reports the approve hash and the signature in one `/confirm`                                | The approve is a token approval of the quote's token to the permit's verifying contract (Permit2) and carries no value                      |
| Anything else (`personal_sign`, three actions, a foreign method) | refused                             |                                                                                                                                                   |                                                                                                                                             |

Every action of a payment is signed as `TransactionInputType::Payment`; `is_broadcast` sends the router call and the approve leg and hands back the signature. A signature-only payment preloads a zero fee.

### On chain

The gateway hides the merchant payout address. Wallets interact with settlement addresses.

| Payment | The record's `to`                                         | What happens on chain                                                                                                                                                |
| ------- | --------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Coin    | The WalletConnect Pay router (`eth_sendTransaction.to`)   | The router wraps the coin and forwards it through the settlement contract to the merchant's payout address                                                           |
| Token   | The permit `spender`, a WalletConnect settlement contract | The relayer calls the router, the spender pulls the token through Permit2 (or the token pulls it through `receiveWithAuthorization`) and forwards it to the merchant |

Read the merchant name from the invoice.

### Activity and tracking

Store each payment as a `Transfer` to the gateway-specified address with `TransactionPaymentMetadata { link, merchant }`. Approvals use ordinary token approval records without payment metadata.

Track coin hashes on chain. After accepted `/confirm`, use the payment ID as a temporary token hash and poll `/status`. On `succeeded` replace it with `info.txId`, confirm and resume on-chain tracking. Other final states fail. Keep polling intermediate states.

### Failure and lifetime

- `load` rejects unsupported actions, mismatched accounts or chains and values that differ from the quote.
- A final payment status ends the flow.
- A gateway cancellation cannot reverse an already submitted on-chain router call.
- `/status` is polled with the chain's transaction timeout; a payment that never settles is failed like a stuck swap.

### Code map

- [Payment service facade](../../core/crates/payment/src/service.rs) and [provider trait](../../core/crates/payment/src/provider.rs)
- [Gateway client](../../core/crates/payment/src/wallet_connect_pay/client.rs), [targets](../../core/crates/payment/src/wallet_connect_pay/target.rs), [models](../../core/crates/payment/src/wallet_connect_pay/model.rs)
- [Provider flow](../../core/crates/payment/src/wallet_connect_pay/provider.rs): options, fetch, verify, confirm, status
- [Options and record mapping](../../core/crates/payment/src/wallet_connect_pay/payment_mapper.rs), [action mapping](../../core/crates/payment/src/wallet_connect_pay/action_mapper.rs), [typed data](../../core/crates/payment/src/wallet_connect_pay/typed_data_mapper.rs)
- [Gemstone payment service](../../core/gemstone/src/payment.rs): `load`, `select_asset`, `confirm`, `record_hash`, `transaction_update`
- [Confirm execute and report](../../core/gemstone/src/services/confirm/transfer.rs), [broadcast rule](../../core/gemstone/src/services/confirm/rules.rs), [signing](../../core/gemstone/src/signer/chain.rs)
- [Record metadata](../../core/gemstone/src/services/transfer/rules.rs), [activity rules](../../core/gemstone/src/services/transactions/rules.rs), [tracker rule](../../core/gemstone/src/services/transaction_state/rules.rs)
