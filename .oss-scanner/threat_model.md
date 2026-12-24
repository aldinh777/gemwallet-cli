# Threat model: Gem Wallet CLI

## What this project does and where untrusted input enters

Gem Wallet CLI is a self-custodial terminal wallet. The terminal owns input, account selection, transaction review, local persistence and submission. Core supplies cryptographic operations, account derivation, transaction construction and network providers. Trace each finding to a concrete caller.

Treat external inputs as untrusted.

- **Terminal input** includes bracketed paste, addresses, contact names, memos, payment URIs, amounts, custom paths and message bytes. Verify exactly what reaches review and signing.
- **Local state** includes `state.json`, encrypted keys and passphrases, restored archives, pending broadcast records and Monero scan checkpoints. Check recovery after interruptions.
- **Core-only integrations** include WalletConnect sessions, merchant payments and deep link routing. Distinguish library findings from behavior reachable through the CLI.
- **Swap and bridge provider APIs**: quotes, routers, spenders, approval targets, calldata, deposit addresses, Permit2 data and status responses (`core/crates/swapper`). A provider can be compromised or wrong; its response must never choose who gets spending authority.
- **Chain RPC nodes and indexers**: balances, nonces, fees, simulation and trace results, token metadata, contract code and transaction status. A node can lie.
- **Display data** includes token metadata, market prices, reference rates, provider errors and text rendered in the terminal.

## Components that matter most / least

Most important, in this order:

1. **Key material**: `session/src/wallet_service.rs`, `session/src/unlock_cache.rs`, `session/src/backup.rs`, `session/src/rekey.rs`, `core/crates/gem_keystore` (v4 file format, v3 reader, Argon2id + AES-256-GCM), `core/crates/gem_derivation`, `core/crates/gem_crypto`, `core/crates/gem_hash`, `core/gemstone/src/keystore`, `core/gemstone/src/mnemonic.rs`. `docs/development/KEYSTORE.md` is the contract. Invariants: secrets are zeroized, entropy comes from the OS CSPRNG, and every file path goes through a validated keystore id.
2. **Signing and transaction construction**: `core/gemstone/src/signer`, `core/crates/signer`, and the signer modules of every `core/crates/gem_*` chain crate (EVM, Bitcoin family, Solana, Sui, TON, Tron, Aptos, Cosmos, NEAR, XRP, Stellar, Algorand, Polkadot, Cardano, Hypercore, Tempo, Monero, Kaspa, Starknet, ICP). What is signed must match the chain, asset, amount, recipient, fee, nonce, chain id and calldata that were confirmed.
3. **What the user is shown before signing**: `tui/src/ui.rs`, `session/src/app.rs`, `session/src/message.rs`, `core/gemstone/src/services/confirm`, `core/gemstone/src/message` (EIP-712 and other typed messages), `core/gemstone/src/signer/decode.rs`, `core/crates/simulation`. A mismatch between the confirmation view and the signed bytes is as serious as a signing bug.
4. **Swap authority**: `session/src/network/swap.rs`, `core/crates/swapper/src/approval`, `core/crates/swapper/src/permit2_data.rs`, and each provider's route, router and spender handling. Spenders and transaction targets must be authorized against a policy that does not come from the same provider response.
5. **External input parsers**: WalletConnect request decoding and validation, payment URI decoders, deep links, address parsing and checksum handling, chain RPC response mappers.

Out of scope: `core/bin/*` (developer tools), `scripts/`, `docs/`, CI configuration, `core/Settings.yaml` defaults, `testkit` modules and anything under `tests/` or `testdata/` (except as fixtures to reproduce with), and bugs wholly inside a dependency. Report a dependency bug only when Gem Wallet's use of it makes it reachable, and show the path.

## How to exercise it

The [scanner image](Dockerfile) prebuilds Core in `/src/core` and sets `CARGO_NET_OFFLINE`. The CLI is a separate workspace. Use `just test` from the repository root in an environment with the TUI dependencies available.

- **Tests**: from `/src/core`, run `cargo test --workspace --all-features --lib --bins -- <filter> --skip integration_tests`. Keep `--workspace --all-features` so cargo reuses the built artifacts; narrowing with `-p` changes the feature set and recompiles. Tests whose names contain `integration_tests` need the network and will fail here.
- **Signer tests** live in `#[cfg(test)]` modules next to each chain's signer and in `core/gemstone/src`. Some are feature-gated (for example `gem_bitcoin`'s signer behind `signer`), which `--all-features` already enables.
- **Mocks**: providers and RPC clients have `testkit` mocks (`core/crates/*/src/testkit.rs`, `core/gemstone/src/testkit.rs`). A reproducer that feeds a hostile RPC, swap or WalletConnect response through a mock is the expected form.
- **Keystore**: `core/crates/gem_keystore/testdata` holds v3 and v4 fixtures; `core/crates/gem_keystore/README.md` documents the format.

## How you rate severity

A finding counts when one of the attackers above can cause it against a default install, with the user doing nothing more than what the flow asks of them (opening a link, connecting to a dApp, approving what the confirmation screen shows).

- **Critical**: recovery phrase, private key, or keystore password readable by an attacker, logged, or persisted outside the keystore. A keystore file accepted after tampering, or decrypted without the password. Predictable key or nonce generation. A signature over different bytes from those confirmed: another recipient, amount, asset, chain id, calldata, approval spender or Permit2 authority. Any remote input that makes the wallet sign or broadcast without a confirmation.
- **High**: a confirmation view, simulation or warning that a dApp, provider or RPC node can make lie about outflows, recipient, spender or chain, so that an approval the user reasonably accepts loses funds. Signatures replayable on another chain or contract. A swap provider able to pick an approval spender or transaction target that the independent policy does not authorize. Memory corruption reachable from any untrusted input.
- **Medium**: a remote input that crashes the app or locks a user out of their funds until they intervene. Wrong but visible amounts, fees or decimals that do not by themselves move funds.
- **Low**: anything that needs malware already on the machine or physical access to an unlocked terminal. Hardening suggestions with no demonstrated attack.

## How to report

- Give a reproducer in the affected workspace: a Rust test (preferably next to the code it targets, using the existing `testkit` mocks), the exact hostile input (WalletConnect payload, URI, RPC or provider JSON, keystore file), and what was signed, shown or leaked compared with what should have been.
- Name the chain and the flow (transfer, token transfer, swap, approval, stake, WalletConnect sign, message sign, payment link).
- Propose a minimal patch against `main` with a regression test. Tests use `.unwrap()`, not `.expect()`. Keep unrelated refactoring out of it.
- Report one root cause once. The same flaw on several EVM chains or several providers is one finding that lists each path.

## Anything to leave alone

- Signing arbitrary dApp payloads (EIP-712, Solana instructions, TON messages, raw calldata) is a feature. Report it only when the confirmation shows something different from what is signed, or a simulation or scan warning that should fire does not.
- Quote quality, price impact and slippage within the tolerance the user set are economics, not vulnerabilities.
- The v3 keystore reader accepts an empty scrypt salt and relies on the MAC (`docs/development/KEYSTORE.md`, "Migration Semantics"); legacy WalletCore files need it.
