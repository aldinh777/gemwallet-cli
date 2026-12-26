# Wallet storage and Gem Keystore v4

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · **Keystore** · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

## Terminal data directory

Each CLI instance exclusively locks one sensitive [data directory](../../session/src/storage.rs). Select it with `-d` or `GEMWALLET_DATA_DIR`.

| Location          | Contents                                                                                                                                |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------------- |
| `state.json`      | Local account metadata, settings, contacts, cached balances and transaction state. This file sits outside the encrypted secret records. |
| `keystore/`       | Encrypted recovery phrases and imported keys for signing wallets. Watch-only accounts have no signing secret.                           |
| `bip39_keystore/` | Optional BIP-39 passphrases encrypted separately under the corresponding keystore IDs.                                                  |

[Remembered access](../CLI.md#unlock-and-lock) caches the wallet password for up to 24 hours in Linux’s user keyring or Windows Credential Manager. BIP-39 passphrases separately affect derivation. [Password changes](../../session/src/rekey.rs) cover both stores.

[Encrypted archives](../../session/src/backup.rs) include both stores and local state. A v4 file alone cannot [restore all settings](../CLI.md#protect-and-restore-your-wallets).

## Core ownership

- `gem_keystore` handles mnemonic helpers, raw secrets, [v4 encryption](../../core/crates/gem_keystore/src/storage/secret.rs) and legacy v3 reads. Keep it independent of app primitives, chain crates, signers and derivation.
- `Keystore` defines import, decrypt, verify, password change, list and delete. Unix and Windows `FileKeystore` adds `open`, `import_v3` and `delete_v3`. Windows requires persistent file ACLs.
- `gem_derivation` derives wallet IDs, accounts, addresses and public keys and validates imported keys. `gem_auth` builds and verifies Ed25519 device headers.
- `gemstone` wraps storage, derivation and device auth. `GemKeystore.sign`, `sign_auth` and `MessageSigner.sign_with_keystore` dispatch to chain signers.
- `GemWalletService` manages creation, imports, duplicates, deletion, exports, wallet records, selection and subscription invalidation. The CLI has separate service and storage adapters.

## Keystore ID

`keystore_id_for_wallet(wallet.id)` derives a deterministic UUID v5 via `KeystoreId::from_wallet_id`. Use it only for filenames and authenticated headers. Keep it out of KDF inputs.

Accept only canonical lowercase UUID v5 or v4 (legacy, temporary, test or direct IDs). WalletCore v3 IDs can also be UUIDs. Never infer migration state from ID shape.

```text
<base_dir>/<keystore_id>.json
```

## v4 file format

The [v4 JSON example](../../core/crates/gem_keystore/README.md#file-format) gives the fields and [storage defaults](../../core/crates/gem_keystore/src/storage/constants.rs). See [secret payload](#secret-payload) for each authenticated `kind`.

- Trust canonical metadata only after AES-GCM authentication. JSON reformatting is harmless. Managed reads require the authenticated `id` to match the filename.
- Migration requires passworded `verify` or decryption. `list`, `get_meta` and `inspect` are insufficient.
- Reject unknown fields (`deny_unknown_fields`). Enforce file and ciphertext caps before parsing and on writes. Return typed errors for invalid versions, IDs, KDF or cipher parameters, malformed files and authentication failures.

Generate a fresh random salt and nonce per encryption. Write an owner-only temporary file, fsync it, rename atomically and sync the directory.

## Concurrency

Each `FileKeystore` locks the process-wide `OnceLock<Mutex<()>>` in `storage/queue.rs` before any disk access, including migration. Recover poisoned locks with `PoisonError::into_inner`. Deterministic IDs and atomic rename keep concurrent creation idempotent across threads and instances.

## Secret payload

- normalized BIP-39, Algorand Native, Monero or TON Native mnemonic phrase
- raw secret bytes in a `private_key` record, used for key material in `keystore/` and BIP-39 passphrase bytes in `bip39_keystore/`

v4 does not store wallet names, app wallet ids, account lists, addresses, public keys, derivation paths, xpubs, or WalletCore `activeAccounts`.

Monero `single_monero_<address>` stores the validated phrase. Keep derivation type and BIP-39 path separate from scan checkpoints. Verify the derived address before key use. Legacy `privateKey_monero_<address>` stores only the spend key.

`algorand-native` validates 25 English words, zero padding and SHA-512/256 checksum. Decode the Ed25519 seed directly without path or passphrase.

`ton-native` checks 24 English words against the TON seed version and derives Ed25519 directly. Store both native modes in the account path field. BIP-39 retains its checksum.

## Account public keys

Preserve addresses, paths and chain-specific `Account.extended_public_key` during migration. See [derivation](../../core/crates/gem_derivation/src) and [account formats](../CHAINS.md).

## Recovery phrase generation

`gem_keystore`’s `Mnemonic::generate` draws 32 bytes from the OS CSPRNG via `gem_crypto::random::bytes` and `getrandom::fill`. Truncate to 16–32 bytes for 12–24 English words. `Zeroizing` wipes entropy after encoding.

Split imports on Unicode whitespace, lowercase and validate against the English BIP-39 list. No Unicode normalization. Reject full-width letters and ligatures.

## Signing

The [CLI wallet service](../../session/src/wallet_service.rs) checks unlock state and wallet type. For single-chain transactions it matches the sender and chain to a stored account, obtains the account key locally and calls the chain signer. TON signing also uses the saved wallet ID. For multichain accounts with sibling derivation, signing passes the stored account path and any BIP-39 passphrase to Gemstone.

[Message signing](../../session/src/message.rs) and [swap submission](../../session/src/network/swap.rs) have their own input and review rules. The [Core signing router](../../core/gemstone/src/signer/chain.rs) handles chain-specific transaction signing. The storage crate stays independent of this dispatch.

## Device authentication

The [Core device protocol](INTEGRATIONS.md#authentication) uses a separate identity for API requests. It does not unlock CLI wallets.

## Migration semantics

Core migrates v3 explicitly. Normal v4 reads never upgrade files. CLI restore accepts only CLI archives.

1. `migrate_v3` derives the target ID from `wallet_id`. Retain v3 as the pending marker.
2. Authenticate existing v4 with the new password. Rebuild staged parse or authenticated-header corruption from v3. Never overwrite on wrong password.
3. Verify that the secret derives the wallet ID (address and wallet type). On mismatch delete staged v4, preserve v3 and fail.
4. Delete v3 only after verification. Retries repeat authentication and binding checks. Downgrades are unsupported.

Reimport returns `Existing` and rebuilds a missing secret only on file-not-found. Fail on unreadable files. On record-write failure remove only files this import created (`StoredSecretMeta.created`).

`GemWalletService.delete_wallet` removes v4 and any remaining v3 before metadata. Preserve the shared password.

Legacy scrypt salts may be empty. Accept zero through the maximum and verify the MAC. See `core/crates/gem_keystore/testdata/v3_empty_salt_mnemonic.json` and `migrate_v3_empty_salt_mnemonic_round_trip`.

## Import and create

[Setup](SETUP.md) previews locally and saves encrypted secrets with account metadata. [Watch-only](SETUP.md#watch-a-public-address) saves only the public account.

## Security invariants

- Do not log, print, persist, snapshot, or expose mnemonic/private-key material.
- Routine maintenance paths must call Rust APIs returning non-secret outputs.
- Keep signing material within the local signing path. Return signed records to the submission code.
- Mnemonic/private-key export is only for explicit backup/recovery UI.
- Follow [migration and deletion ordering](#migration-semantics) and [header authentication rules](#v4-file-format).
- All path construction must go through validated keystore ids.
- Keep v3 parsing capped and typed-error based.
- Keep WalletCore references out of production keystore flows except explicit legacy migration support during rollout.
- Handle missing files separately from failed reads, integrity errors and incorrect passwords. Never replace a secret on a failed read.

## Verification

Run `just core test gem_keystore` from the repository root. See [benchmarks](../../core/crates/gem_keystore/README.md#benchmarks) for encryption and decryption measurements. Test migrations and restores only with disposable fixtures.
