# Core integrations

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · **Integrations** · [Dynode](DYNODE.md)
<!-- nav:end -->

The terminal uses Core’s payment request decoder. The device and merchant protocols below document separate library integrations.

<details>
<summary>On this page</summary>

- [Recipient input and deep links](#recipient-input-and-deep-links)
- [Device services in Core](#device-services-in-core)
- [WalletConnect Pay in Core](#walletconnect-pay-in-core)

</details>

## Recipient input and deep links

### Pasting a payment request

In [Contacts](TRANSACTIONS.md#contacts), focus Address and paste a plain address or a supported payment URI. The [contact editor](../../session/src/contacts.rs) passes the text to Core’s [payment decoder](../../core/crates/payment/src). For a decoded payment request it uses the recipient, network and supported memo. It discards the amount. Changing the address or network clears the old memo.

Review the saved address and memo before using the contact in [Send](TRANSACTIONS.md#send). Pasting a request never authorizes payment. The QR code on Receive shares an address. There is no camera scanner or operating-system URL handler in the CLI.

### Core link routing

[Gemstone](../../core/gemstone/src/deeplink.rs) can parse and build links for clients that use its navigation service. The `gem://` scheme and `https://gemwallet.com/` host are protocol inputs. Passing them to `gw` does not open a wallet screen. See [command-line options](../CLI.md#protect-and-restore-your-wallets).

- [Deep link parsing and building](../../core/crates/links/src/deeplink.rs)
- [URL action routing](../../core/crates/links/src/url_action.rs) — WalletConnect and deep links are routed before payments
- [Gemstone API](../../core/gemstone/src/deeplink.rs)
- [Target preparation](../../core/gemstone/src/services/navigation/mod.rs) — one `GemNavigationTarget` for a deep link, with the asset opened and the perpetual decided, and one `GemCodeOutcome` for a scanned code or link (open, pair, prepare a payment, or the reason it cannot open)
- [Support message links](../../core/crates/support/src/text.rs)

## Device services in Core

The CLI manages [local wallet state](../../session/src/storage.rs), [password access](../CLI.md#unlock-and-lock) and [provider requests](../../session/src/network.rs) directly. Running `gw` does not register a device, subscribe wallet addresses to push notifications or start the device WebSocket. Refreshes can still send addresses to the selected providers.

The following protocol applies to clients using the Gemstone device service. A device signature authenticates the client. A wallet signature separately proves control of an account.

### Authentication

Requests are signed with [HTTP Message Signatures (RFC 9421)](https://www.rfc-editor.org/rfc/rfc9421) using the device's Ed25519 key, and carry the SHA-256 of the body as [`Content-Digest` (RFC 9530)](https://www.rfc-editor.org/rfc/rfc9530). A wallet-scoped request names its wallet in the `Gem-Wallet-Id` header, the way `Stripe-Account` scopes a Stripe request, so the wallet id stays out of the URL and no delimiter can split it:

```
GET /v1/devices/transactions?asset_id=near&limit=5
Gem-Wallet-Id: view_near_alice.near
Content-Digest: sha-256=:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=:
Signature-Input: device=("@method" "@path" "@query" "content-digest" "gem-wallet-id");created=1762870000;keyid="<device_id_hex>"
Signature: device=:<base64 Ed25519 signature>:
```

The signature covers the method, the path, the raw query as sent (`?` alone when there is none), the `Content-Digest`, and `Gem-Wallet-Id` on wallet-scoped requests. `created` is the Unix time in seconds and `keyid` the 64-hex Ed25519 public key. The signed message is the RFC 9421 signature base, one named line per component:

```
"@method": GET
"@path": /v1/devices/transactions
"@query": ?asset_id=near&limit=5
"content-digest": sha-256=:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=:
"gem-wallet-id": view_near_alice.near
"@signature-params": ("@method" "@path" "@query" "content-digest" "gem-wallet-id");created=1762870000;keyid="<device_id_hex>"
```

The backend accepts these headers only in exactly this form: the `device` label, these components in this order, then `created` and `keyid`, and a single `sha-256` digest. Any other spelling, order or extra parameter is rejected, and so is a `Gem-Wallet-Id` the signature does not cover.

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

Core owns the device key pair. `GemDeviceKeyService` reads the Ed25519 private key through `GemSecureStore` under `device_private_key`, with the public key beside it under `device_public_key`, generates the pair on the first read of an installation, and keeps it in memory for the process. The caller supplies the secure store.

### Device record and subscriptions

One record per install, the shared `Device` primitive: push token, locale, currency, app version, push and price-alert flags, and `subscriptionsVersion`, bumped whenever the subscription set changes so either side can tell the two disagree.

```
GET/POST/PUT  /v1/devices          GET  /v1/devices/is-registered
GET/POST/DELETE  /v1/devices/subscriptions
```

Wallet-scoped endpoints such as `/v1/devices/assets` return `404` until that wallet is subscribed, so a wallet is subscribed before the first wallet-scoped fetch for it.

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

Subscriptions are reconciled by diffing local wallets against `GET /v1/devices/subscriptions`: missing addresses are added per wallet grouped by chain, and wallets the backend still knows but the device no longer has are removed in full. A sync reconciles when the remote `subscriptionsVersion` differs from the local one, or when this install has never published its device, because a record adopted after a reinstall carries a version counted by the previous install. The backend keeps the version honest from its side: dropping a dormant device's subscriptions (no update for 120 days) resets its version to `0`, so the next sync sees the difference and resubscribes. Registration comes first; if it fails nothing else assumes the device exists and the next sync retries. App start always checks the remote record so one lost by the backend is recreated; every other trigger runs only when local state diverges.

[`GemDeviceService`](../../core/gemstone/src/services/device/mod.rs) owns registration, divergence detection, serialization of concurrent syncs and the published-state checkpoint; [`GemSubscriptionService`](../../core/gemstone/src/services/subscription/mod.rs) owns reconciliation. Divergence is derived from the current device and the local `subscriptionsVersion`, which Core bumps on wallet import, delete and chain setup, so a service that writes a record value (the currency) just writes it and the next occasion finds the difference; a new field needs the field and the comparison, no new call site. The values that decide whether the backend may push at all are written through `GemDeviceService` and synced at once: `set_push_enabled`, because the push token is read from the platform at that moment, and `set_price_alerts_enabled`, because the next occasion may be the next app open and price alerts are pushed while the app is closed.

#### Synchronization rules

- A wallet-scoped request never runs for a wallet the backend was not told about.
- Concurrent triggers produce one sync, not one per caller.
- Published state is recorded only after a successful sync; a failed sync leaves the divergence for the next trigger.
- Adding a wallet never removes other wallets' subscriptions; deleting one removes its own.
- Outside the app-start check, nothing changed since the last sync means no requests.

### WebSocket stream

`wss://api.gemwallet.com/v1/devices/stream`, authenticated once at upgrade with the signature headers above, carries price, balance, transaction, price-alert, NFT, perpetual, in-app-notification, fiat-transaction, wallet-configuration and support updates. It runs as its own service (`api websocket_stream`); reconnects replay at most `DeviceStreamHistoryLimit` (default 25) missed events, and price updates are batched every 5 seconds.

Client messages are `{"type": ..., "data": {"assets": [...]}}` with the type `subscribePrices` (the first request on every connection, answered with current USD prices and fiat rates), `addPrices` (prices for the expanded set, no rates), `unsubscribePrices` and `getPrices` (once). `subscribeRealtimePrices` and `unsubscribeRealtimePrices` are still accepted and ignored.

Server events, defined by `StreamEvent`:

| `event` | Payload |
| --- | --- |
| `prices` | prices and optional fiat rates |
| `balances` | wallet and affected asset ids |
| `transactions` | wallet, transaction ids and affected asset ids (no separate balance event follows) |
| `priceAlerts` | affected asset ids |
| `nft`, `perpetual`, `fiatTransaction` | affected wallet id |
| `walletConfiguration` | wallet id whose configuration must be refreshed |
| `inAppNotification` | wallet id and notification |
| `support` | support-stream event |

Balance and transaction events carry `assetIds` arrays. The server closes the connection when a client message cannot be processed, so the client reconnects and replays its subscriptions instead of keeping a silently failed one.

Core stream lifecycle

- Core provides `GemStreamService` for connection preparation, session eligibility, device synchronization, reconnect resets and event application in the current currency; native observers own foreground and session observation, socket I/O, cancellation and ordered forwarding. Session changes while backgrounded cannot open a connection, and a wallet change finishes the previous observer before opening its replacement.
- Wallet setup and asset enable or disable rebuild the price subscription from the stored enabled assets; nothing calls `POST /v1/prices`. Extra requests from asset details and swaps are retained across reconnects and cleared on a wallet switch.
- Subscription changes are serialized; a failed send keeps the assets pending, and each new connection resets the sent state before resubscribing.
- Events are applied in order, rates before later prices. `GemStreamService::decode_event` applies only local effects (prices, rates, notifications, support); the network follow-up for balance, transaction, NFT, perpetual, price-alert and fiat events runs through `GemStreamService::sync`, started outside the socket loop so a replayed backlog never delays the price snapshot.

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

The [payment crate](../../core/crates/payment/src) and Gemstone implement a merchant payment protocol for integrations that call it. The terminal has no merchant checkout, verification web view or WalletConnect session. [Contacts](#recipient-input-and-deep-links) uses the payment decoder for recipient input.

### Payment links

The service accepts a WalletConnect Pay payment ID or Solana Pay transaction request URL. Given a link and wallet addresses, `GemPaymentService` can return a transfer to review, a verification requirement or a final status. A client must handle the result before proceeding.

### Gateway

Base `https://api.pay.walletconnect.com/v1/gateway/payment/{payment_id}`, headers `WCP-Version: 2026-02-18`, `App-Id` (the WalletConnect project id) and `Client-Id` (a UUID minted per process).

| Call | Request | Answer |
| --- | --- | --- |
| `POST …/options?includePaymentInfo=true` | `accounts`: CAIP-10 accounts of the wallet's EVM chains | `info` (status, merchant, price), `options` (one per payable asset: `id`, `account`, CAIP-19 `amount`, optional inline `actions`, optional `collectData`), optional response-level `collectData` |
| `POST …/fetch` | `optionId`, `data` | `actions` the wallet must perform, or the error `IC data required` |
| `POST …/confirm` | `optionId`, `results` (one per action, in order) | status |
| `GET …/status?maxPollMs=0` |  | status, `info.txId` once the payment settled |

Facts the code relies on:

- Only options whose account is one of the wallet's are kept; EVM token ids are checksummed on the way in because the gateway sends them lowercase. No usable option is `PaymentError::NoPaymentOptions`.
- Option ids are ephemeral: every `/options` call issues new ids and rejects the previous ones, so a quote is re-selected by asset id and an option id is only valid for the `/confirm` that follows its own `/fetch`.
- Token options usually carry their actions inline; coin options and `build` options need `/fetch`. The gateway refuses a `/fetch` for an option that already carries actions ("corrupted contents"), so inline actions are used as they are.
- The transaction and typed data carry the quote deadline. Late signatures can fail on chain.
- The provider accepts `succeeded` and `processing` from `/confirm`. Other states return `PaymentError::Status`.
- An option may require identity verification for one account. A response-level `collectData` URL covers the submitted accounts and takes precedence. The service returns a verification requirement before signing. Loading again retrieves the updated options.

### Actions

`/fetch` (or the inline actions) is mapped to one `PaymentAction`; anything else is refused with `PaymentError::InvalidRequest` before the user sees a confirm.

| Gateway actions | `PaymentAction` | The wallet | Checks before it is accepted |
| --- | --- | --- | --- |
| `eth_sendTransaction` | `Send { recipient, data }` | Signs and broadcasts the router call the gateway built, pays its gas | `from` is the quote's account, `chainId` is the quote's chain, `value` equals the quote |
| `eth_signTypedData_v4` | `Sign(TypedDataTransfer)` | Signs a Permit2 `PermitTransferFrom` or an EIP-3009 `ReceiveWithAuthorization`; the gateway's relayer sends it, so the payment has no network fee | Signer and `from` are the quote's account, `chainId` matches, token and amount equal the quote, the typed data names its verifying contract |
| `eth_sendTransaction` + `eth_signTypedData_v4` | `ApproveAndSign { approval, sign }` | Sends an ERC-20 approve first, then signs the permit; reports the approve hash and the signature in one `/confirm` | The approve is a token approval of the quote's token to the permit's verifying contract (Permit2) and carries no value |
| Anything else (`personal_sign`, three actions, a foreign method) | refused |  |  |

Every action of a payment is signed as `TransactionInputType::Payment`; `is_broadcast` sends the router call and the approve leg and hands back the signature. A signature-only payment preloads a zero fee.

### On chain

Neither address the wallet interacts with is the merchant's, and the gateway never exposes the merchant's payout address:

| Payment | The record's `to` | What happens on chain |
| --- | --- | --- |
| Coin | The WalletConnect Pay router (`eth_sendTransaction.to`) | The router wraps the coin and forwards it through the settlement contract to the merchant's payout address |
| Token | The permit `spender`, a WalletConnect settlement contract | The relayer calls the router, the spender pulls the token through Permit2 (or the token pulls it through `receiveWithAuthorization`) and forwards it to the merchant |

The merchant name comes from the invoice. The address in the transaction belongs to the settlement flow.

### Activity and tracking

Every payment leg is recorded as a `Transfer` to the address the gateway named, with `TransactionPaymentMetadata { link, merchant }`, so activity reads it as a sent transfer and the tracker knows which payment it belongs to. Naming that address after the merchant in activity is deferred. The approve leg is a plain token approval without payment metadata.

A coin payment has its own hash and is tracked on chain like any transfer. A token payment has no hash until the relayer sends it, so it is recorded with the payment id as its hash after `/confirm` accepted it, and while a record still carries that id the transaction tracker asks `/status` instead of the chain: `succeeded` swaps the hash for `info.txId` and confirms the record, a final status fails it, anything else keeps polling. Once the hash is a chain hash the tracker is back on chain.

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

[Back to top](#core-integrations)
