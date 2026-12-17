# WalletConnect Pay in Core

The [payment crate](../core/crates/payment/src/) and Gemstone implement a merchant payment protocol for integrations that call it. The terminal has no merchant checkout, verification web view or WalletConnect session. [Contacts](DEEPLINKS.md) uses the payment decoder for recipient input.

## Payment links

The service accepts a WalletConnect Pay payment ID or Solana Pay transaction request URL. Given a link and wallet addresses, `GemPaymentService` can return a transfer to review, a verification requirement or a final status. A client must handle the result before proceeding.

## Gateway

Base `https://api.pay.walletconnect.com/v1/gateway/payment/{payment_id}`, headers `WCP-Version: 2026-02-18`, `App-Id` (the WalletConnect project id) and `Client-Id` (a UUID minted per process).

| Call                                     | Request                                                 | Answer                                                                                                                                                                                           |
| ---------------------------------------- | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `POST …/options?includePaymentInfo=true` | `accounts`: CAIP-10 accounts of the wallet's EVM chains | `info` (status, merchant, price), `options` (one per payable asset: `id`, `account`, CAIP-19 `amount`, optional inline `actions`, optional `collectData`), optional response-level `collectData` |
| `POST …/fetch`                           | `optionId`, `data`                                      | `actions` the wallet must perform, or the error `IC data required`                                                                                                                               |
| `POST …/confirm`                         | `optionId`, `results` (one per action, in order)        | status                                                                                                                                                                                           |
| `GET …/status?maxPollMs=0`               |                                                         | status, `info.txId` once the payment settled                                                                                                                                                     |

Facts the code relies on:

- Only options whose account is one of the wallet's are kept; EVM token ids are checksummed on the way in because the gateway sends them lowercase. No usable option is `PaymentError::NoPaymentOptions`.
- Option ids are ephemeral: every `/options` call issues new ids and rejects the previous ones, so a quote is re-selected by asset id and an option id is only valid for the `/confirm` that follows its own `/fetch`.
- Token options usually carry their actions inline; coin options and `build` options need `/fetch`. The gateway refuses a `/fetch` for an option that already carries actions ("corrupted contents"), so inline actions are used as they are.
- The transaction and typed data carry the quote deadline. Late signatures can fail on chain.
- The provider accepts `succeeded` and `processing` from `/confirm`. Other states return `PaymentError::Status`.
- An option may require identity verification for one account. A response-level `collectData` URL covers the submitted accounts and takes precedence. The service returns a verification requirement before signing. Loading again retrieves the updated options.

## Actions

`/fetch` (or the inline actions) is mapped to one `PaymentAction`; anything else is refused with `PaymentError::InvalidRequest` before the user sees a confirm.

| Gateway actions                                                  | `PaymentAction`                     | The wallet                                                                                                                                        | Checks before it is accepted                                                                                                                |
| ---------------------------------------------------------------- | ----------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------- |
| `eth_sendTransaction`                                            | `Send { recipient, data }`          | Signs and broadcasts the router call the gateway built, pays its gas                                                                              | `from` is the quote's account, `chainId` is the quote's chain, `value` equals the quote                                                     |
| `eth_signTypedData_v4`                                           | `Sign(TypedDataTransfer)`           | Signs a Permit2 `PermitTransferFrom` or an EIP-3009 `ReceiveWithAuthorization`; the gateway's relayer sends it, so the payment has no network fee | Signer and `from` are the quote's account, `chainId` matches, token and amount equal the quote, the typed data names its verifying contract |
| `eth_sendTransaction` + `eth_signTypedData_v4`                   | `ApproveAndSign { approval, sign }` | Sends an ERC-20 approve first, then signs the permit; reports the approve hash and the signature in one `/confirm`                                | The approve is a token approval of the quote's token to the permit's verifying contract (Permit2) and carries no value                      |
| Anything else (`personal_sign`, three actions, a foreign method) | refused                             |                                                                                                                                                   |                                                                                                                                             |

Every action of a payment is signed as `TransactionInputType::Payment`; `is_broadcast` sends the router call and the approve leg and hands back the signature. A signature-only payment preloads a zero fee.

## On chain

Neither address the wallet interacts with is the merchant's, and the gateway never exposes the merchant's payout address:

| Payment | The record's `to`                                         | What happens on chain                                                                                                                                                |
| ------- | --------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Coin    | The WalletConnect Pay router (`eth_sendTransaction.to`)   | The router wraps the coin and forwards it through the settlement contract to the merchant's payout address                                                           |
| Token   | The permit `spender`, a WalletConnect settlement contract | The relayer calls the router, the spender pulls the token through Permit2 (or the token pulls it through `receiveWithAuthorization`) and forwards it to the merchant |

The merchant name comes from the invoice. The address in the transaction belongs to the settlement flow.

## Activity and tracking

Every payment leg is recorded as a `Transfer` to the address the gateway named, with `TransactionPaymentMetadata { link, merchant }`, so activity reads it as a sent transfer and the tracker knows which payment it belongs to. Naming that address after the merchant in activity is deferred. The approve leg is a plain token approval without payment metadata.

A coin payment has its own hash and is tracked on chain like any transfer. A token payment has no hash until the relayer sends it, so it is recorded with the payment id as its hash after `/confirm` accepted it, and while a record still carries that id the transaction tracker asks `/status` instead of the chain: `succeeded` swaps the hash for `info.txId` and confirms the record, a final status fails it, anything else keeps polling. Once the hash is a chain hash the tracker is back on chain.

## Failure and lifetime

- `load` rejects unsupported actions, mismatched accounts or chains and values that differ from the quote.
- A final payment status ends the flow.
- A gateway cancellation cannot reverse an already submitted on-chain router call.
- `/status` is polled with the chain's transaction timeout; a payment that never settles is failed like a stuck swap.

## Code map

- [Payment service facade](../core/crates/payment/src/service.rs) and [provider trait](../core/crates/payment/src/provider.rs)
- [Gateway client](../core/crates/payment/src/wallet_connect_pay/client.rs), [targets](../core/crates/payment/src/wallet_connect_pay/target.rs), [models](../core/crates/payment/src/wallet_connect_pay/model.rs)
- [Provider flow](../core/crates/payment/src/wallet_connect_pay/provider.rs): options, fetch, verify, confirm, status
- [Options and record mapping](../core/crates/payment/src/wallet_connect_pay/payment_mapper.rs), [action mapping](../core/crates/payment/src/wallet_connect_pay/action_mapper.rs), [typed data](../core/crates/payment/src/wallet_connect_pay/typed_data_mapper.rs)
- [Gemstone payment service](../core/gemstone/src/payment.rs): `load`, `select_asset`, `confirm`, `record_hash`, `transaction_update`
- [Confirm execute and report](../core/gemstone/src/services/confirm/transfer.rs), [broadcast rule](../core/gemstone/src/services/confirm/rules.rs), [signing](../core/gemstone/src/signer/chain.rs)
- [Record metadata](../core/gemstone/src/services/transfer/rules.rs), [activity rules](../core/gemstone/src/services/transactions/rules.rs), [tracker rule](../core/gemstone/src/services/transaction_state/rules.rs)
