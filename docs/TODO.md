# Open work

## Needs review

- **AUD501** **S** **THORChain vault addresses fail on one bad Zcash TEX address.** `get_vault_addresses` ([`swapper.rs`](../core/crates/swapper/src/swapper.rs)) fails as a whole when one TEX address doesn't parse (d1c16e81aa). Wallet-critical.

## Blocked upstream

- **X171** **S** The connection banner stays off (`CONNECTION_BANNER_ENABLED` in [`constants.rs`](../core/gemstone/src/constants.rs)) until it is polished; turning it on is the owner's call.
- **X173** **M** `.sol` resolution is paused until the Solana Record Service publishes a supported resolver. SNS resolves `.sns` only; when SRS support ships, add `.sol` as a distinct provider and preserve its ownership independently from `.sns`.
