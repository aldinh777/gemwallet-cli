# Gem Keystore v4 Implementation Source of Truth

Last checked against implementation: 2026-09-02.

This is the short as-built reference for Gem Keystore v4. The long design doc keeps history and rationale; this file records the current implementation contract. The code remains canonical.

## One-Line Model

Gem Keystore v4 stores one encrypted secret file per controlled wallet. The CLI keeps wallet and account metadata in its local store. The keystore file id is deterministic from the wallet id.

## Core Ownership

- `gem_keystore`: BIP-39, Algorand Native, Monero and TON Native mnemonic helpers, v4 encrypted file format, v3 WalletCore reader, raw secret storage. The `Keystore` trait is the backend-neutral contract (import, decrypt, verify, change password, list, delete); `FileKeystore` is its unix file backend (owner-only files, atomic rename, process-global lock). Sealing and opening a v4 secret lives in `storage/secret.rs`, so a browser backend only has to supply record IO. `open`, `import_v3` and `delete_v3` are file-backend-only.
- `gem_derivation`: wallet id derivation, account derivation, private-key import validation, chain address creation, account public keys (`Account.extended_public_key`).
- `gem_auth`: shared device-auth header format (Ed25519 build + verify), used by both the client and the backend.
- `gemstone`: Rust service layer over `gem_keystore` and `gem_derivation`, plus keystore-internal signing (`GemKeystore.sign`/`sign_auth`, `MessageSigner.sign_with_keystore`) routed over the per-chain `gem_*` signer crates, and the client device-auth wrappers.
- `GemWalletService` owns create/import/delete/export orchestration, duplicate detection, wallet-store updates, current-wallet changes, and subscription invalidation. The CLI uses its own wallet service and local storage adapter.

`gem_keystore` must stay secret-storage-only. It must not depend on app primitives, chain crates, signer, or account derivation. The signing dispatch lives in `gemstone`, not in `gem_keystore`.

## Keystore ID

- The v4 `keystore_id` is `keystore_id_for_wallet(wallet.id)`.
- It is a deterministic UUID v5 from the wallet id, using the Rust `KeystoreId::from_wallet_id` namespace.
- It is a filename and authenticated header field only. It is not secret material and is not KDF input.
- Public keystore id inputs accept only canonical lowercase UUID v4 or v5.
- Real v4 wallet files should use v5. UUID v4 is accepted for legacy tests/temp/direct-id cases.
- Never infer migration state from "is this string a UUID". WalletCore v3 ids can also be UUIDs.

File path:

```text
<base_dir>/<keystore_id>.json
```

## v4 File Format

JSON layout (see [crates/gem_keystore/README.md](../core/crates/gem_keystore/README.md) for the full example):

```json
{
  "version": 4,
  "id": "<uuid v5>",
  "kind": "mnemonic | private_key",
  "crypto": {
    "kdf": { "algorithm": "argon2id", "memory_kib": 19456, "iterations": 2, "parallelism": 1, "salt": "<hex>", "output_len": 32 },
    "cipher": { "algorithm": "aes-256-gcm", "nonce": "<hex>", "tag_len": 16 },
    "ciphertext": "<hex, tag appended>"
  }
}
```

The plaintext inside the ciphertext is the raw secret bytes (UTF-8 phrase or raw key), interpreted by the authenticated `kind`.

Security rules:

- The metadata is plaintext but every field except `crypto.ciphertext` is authenticated as AES-GCM AAD, via a canonical re-serialization of the parsed values (reformatting the JSON is harmless; changing any value fails authentication).
- Managed reads require the authenticated `id` to match the filename id.
- Metadata from `list`, `get_meta`, or `inspect` is not proof of migration success.
- Passworded `verify` or a real decrypt is required before trusting a file for migration state.
- Unknown JSON fields are rejected (`deny_unknown_fields`); nothing unauthenticated can ride along in the file.
- Reads cap file and ciphertext sizes before parsing; writes reject anything the read cap would refuse later.
- Unknown versions, invalid ids, invalid KDF/cipher params, malformed files, and auth failures return typed errors.

Current crypto:

- Argon2id, 19 MiB, 2 iterations, parallelism 1 (OWASP-recommended; the password is a 256-bit random device secret, so the KDF is defense-in-depth).
- Random 16-byte salt per encryption.
- AES-256-GCM with random 12-byte nonce and 16-byte tag.
- Temp-file write, fsync, atomic rename, directory sync.
- Secret files are created with owner read/write permissions.

## Concurrency

`gem_keystore` serializes every file operation (create, read, delete, migrate) through a process-global lock (`OnceLock<Mutex<()>>` in `storage/queue.rs`); each `FileKeystore` operation takes the lock before touching disk.

- Concurrent create/read/delete on one wallet across threads and separate keystore instances cannot corrupt the file or produce duplicates, and create stays idempotent (deterministic id, atomic rename).
- A poisoned lock is recovered with `PoisonError::into_inner`, so subsequent file access remains serialized instead of panicking.

## Secret Payload

The encrypted payload is exactly one of:

- normalized BIP-39, Algorand Native, Monero or TON Native mnemonic phrase
- raw private-key bytes

v4 does not store wallet names, app wallet ids, account lists, addresses, public keys, derivation paths, xpubs, or WalletCore `activeAccounts`.

Single-chain Monero phrase wallets use `single_monero_<address>` and store the validated phrase in an encrypted mnemonic record. The optional BIP-39 passphrase uses the existing separate encrypted store. The wallet metadata keeps the derivation type and any BIP-39 path independently of scan checkpoints. The wallet verifies the derived address before using the keys. Existing `privateKey_monero_<address>` records continue to hold only the spend key.

Single-chain Algorand Native import checks the 25 English words, zero padding and SHA-512/256 checksum before encrypting the normalized phrase. The account stores `algorand-native` in its derivation path field. Signing decodes the Ed25519 seed directly from the phrase without a passphrase or derivation path.

Single-chain TON Native import validates 24 English words against the TON seed version before storing the phrase as a mnemonic. The account records the derivation mode as `ton-native` in its derivation path field. Signing uses that mode to derive the Ed25519 key directly from the TON seed. BIP-39 import retains its own checksum validation.

## Account Public Keys

Public keys live in the account records (`Account.extended_public_key`), not in the keystore file. `gem_derivation` populates the field whenever it creates an account (import, create, and chain backfill via `add_accounts`):

- Bitcoin-family chains store the extended public key (xpub/zpub).
- Cardano stores nothing (no single reusable public key).
- Every other chain stores the hex-encoded raw public key (secp256k1 or ed25519 per chain).

Consumers read the field from the app DB — e.g. WalletConnect serializes the Sui account public key into `sessionProperties.sui_getAccounts`.

Caveat: account rows created by the pre-v4 WalletCore import only carry Bitcoin-family xpubs (empty otherwise). v3 migration moves the secret file only and never rewrites DB account rows, and chain backfill only adds accounts for missing chains. Rows from old imports therefore keep an empty public key until the user re-imports the wallet — that re-import is the supported remedy when a flow needs the public key (e.g. Sui WalletConnect). TON WalletConnect is the exception: when the row has no key, Core reads it from the deployed wallet contract (`get_public_key`) and sends it only if it derives the account address.

## Recovery Phrase Generation

New mnemonics are generated in `gem_keystore` (`Mnemonic::generate`):

- Entropy comes from `gem_crypto::random::bytes`, which calls `getrandom::fill` — reading the OS CSPRNG directly (`getrandom(2)` / `getentropy` / `BCryptGenRandom`), not a userspace or seeded PRNG.
- 32 random bytes are drawn and truncated to the BIP-39 entropy length for the requested word count (16 bytes / 12 words … 32 bytes / 24 words), then encoded as an English BIP-39 phrase.
- Entropy is held in `Zeroizing` and wiped once the phrase is built.
- Imported phrases are split on any Unicode whitespace, lowercased, and validated against the BIP-39 English wordlist before use. No Unicode normalization is applied, so words containing compatibility characters (full-width letters, ligatures) are reported as invalid words.

## Keystore-Internal Signing

Routine signing runs inside Rust. Core services pass the keystore id, chain, prepared input, and password bytes to the keystore and receive signatures.

- `GemKeystore.sign(keystore_id, chain, input, password) -> [signature]`: loads the key internally, routes by transaction input type (transfer, token transfer, swap, stake, token approval, perpetual, account action, data, etc.), signs, and returns signatures. Multi-signature chains return more than one.
- `GemKeystore.sign_auth(keystore_id, chain, hash, password) -> signature`: signs a device / WalletConnect auth hash.
- `MessageSigner.sign_with_keystore(keystore, keystore_id, password) -> signature`: typed/personal message signing, selected by `signType` (EIP-191, EIP-712, SIWE, Sui/Ton/Tron personal, base58).

Boundaries:

- Raw-key signing helpers are Rust APIs.
- `export_private_key` and `export_recovery_phrase` remain for explicit reveal/backup only, never for routine signing. The raw `private_key` helper is Rust-test-only.
- The signing router (`ChainTransactionSigner`) lives in `gemstone`, over the per-chain `gem_*` signer crates. `gem_keystore` stays storage-only.
- Core wraps password bytes in `Zeroizing` for each keystore read.

App entrypoints:

- Transaction signing is owned by [`GemConfirmTransferService`](../core/gemstone/src/services/confirm/transfer.rs): one password read per submit signs the transaction and, for a swap that needs one, its Permit2 permit.
- WalletConnect message signing is owned by [`GemSignMessageService`](../core/gemstone/src/services/wallet_connect/sign_message.rs).
- Wallet authentication signing is owned by [`GemAuthService`](../core/gemstone/src/services/auth/mod.rs).

## Device Authentication

The `Gem <base64>` `Authorization` header format lives in the shared `gem_auth` crate, used by both the client and the backend — see [DEVICE.md](DEVICE.md#authentication) for the wire format.

Keystore side:

- `gemstone` exposes the Rust client wrappers over `gem_auth`: `generate_device_key_pair`, `device_public_key`, `sign_device_auth`.
- The device key pair is generated in Rust. The private key is a 32-byte Ed25519 seed drawn from `getrandom` (the OS CSPRNG, the same source as recovery-phrase entropy), held in the app's secure storage; the signature is produced by Rust.

## Migration Semantics

- Normal v4 decrypt APIs do not silently upgrade or rewrite v3 files.
- v3 support exists only for explicit migration.
- `migrate_v3` takes the app's `wallet_id`; Rust derives the deterministic keystore id from it.
- After import, Rust verifies the binding: the migrated secret must derive the wallet id (account address + wallet type) it is stored under. On mismatch the staged v4 file is deleted, the v3 file is preserved, and the migration fails.
- A verified migration deletes the v3 file. Its presence is the migration-pending marker.
- If the target v4 file already exists, Rust authenticates it with the supplied new password, re-verifies the binding, and finishes the v3 cleanup (crash-safe idempotent retry).
- A corrupt staged v4 file (parse/authenticated-header corruption, not a wrong password) is deleted and rebuilt from the v3 file on the next migration run.
- Wrong password never overwrites an existing v4 file.
- Importing the phrase of a wallet that already has a record but no v4 file rebuilds the file and answers `Existing`. A file is absent only on a not-found result; a file that exists but cannot be read or looked up is an error, never treated as absent, so it is neither rebuilt nor rolled back. The rollback after a failed record write deletes only a file that import itself wrote (`StoredSecretMeta.created`; gemstone tests `test_importing_the_phrase_again_rebuilds_a_missing_secret`, `test_an_unreadable_secret_is_never_rebuilt_or_removed`, `test_a_failed_wallet_write_keeps_a_secret_the_import_reused`).
- `GemWalletService.delete_wallet` removes every on-disk copy (the v4 file and any v3 file that never migrated) before deleting wallet metadata, so no secret is orphaned. Deleting one wallet must not delete the shared app-wide password.
- Downgrading to a pre-v4 build after migration is not supported: the v3 file is gone once the wallet has migrated.
- Legacy v3 files written by WalletCore can carry an empty scrypt salt. The v3 reader accepts salt lengths from zero up to the maximum and relies on the MAC for authentication. Do not reintroduce a minimum salt length; it strands real wallets with a blank phrase or a missing-password error (fixture `core/crates/gem_keystore/testdata/v3_empty_salt_mnemonic.json`, gemstone test `migrate_v3_empty_salt_mnemonic_round_trip`).

## Import and Create

- Preview/import planning derives wallet id and accounts without writing a keystore file.
- Create/import writes v4 under `keystore_id_for_wallet(wallet_id)`.
- `GemWalletService` inserts wallet/account metadata through the app's store adapter.
- New v4 wallets never write WalletCore v3 files.

## Security Invariants

- Do not log, print, persist, snapshot, or expose mnemonic/private-key material.
- Routine maintenance paths must call Rust APIs returning non-secret outputs.
- Routine signing runs inside Rust (`GemKeystore.sign`/`sign_auth`, `MessageSigner.sign_with_keystore`).
- Mnemonic/private-key export is only for explicit backup/recovery UI.
- Deleting a wallet must remove every on-disk secret copy (v4 and any v3) before wallet metadata; retain the shared app-wide password.
- Header inspection is diagnostic only and never migration proof.
- All path construction must go through validated keystore ids.
- Keep v3 parsing capped and typed-error based.
- Keep WalletCore references out of production keystore flows except explicit legacy migration support during rollout.
- A thrown Keychain or Keystore read error is not "absent". Only a confirmed not-found result may create a new password; errors propagate and never remove, overwrite, or regenerate existing password or keystore material.

## Misc

### Benchmarks

The Argon2id KDF defaults dominate every encrypt/decrypt. Measure with:

- Rust (release): `cargo bench -p gem_keystore --features storage`



### Inspecting v4 Files

v4 files are plaintext JSON, so `cat`/`jq` work directly for debugging. The metadata is unauthenticated until a passworded `verify`/decrypt runs in Rust — do not use it to decide migration success, wallet ownership, or secret validity.

## Known Follow-Ups

- Migration failures are logged and retried on next launch; decide whether they also need durable telemetry or user-visible recovery.
- Adding another platform backend (web over IndexedDB): implement the `Keystore` trait over that platform's record storage, reusing `storage/secret.rs` to seal and open the v4 envelope and the `SecretPayload` constructors to validate input. The trait is synchronous today, so a browser backend needs an in-memory mirror or an async variant.

## Migration failures

A failed migration preserves the v3 file and its legacy password.

The synchronous `Keystore` trait is shaped for a platform that stores a secret behind a blocking call. A browser backend would need an in-memory mirror to satisfy it; reopen that when there is a browser backend to satisfy, not before.
