# Wallet storage and Gem Keystore v4

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · **Keystore** · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

The CLI separates account metadata, encrypted signing material and optional BIP-39 passphrases.

<details>
<summary>On this page</summary>

- [Terminal data directory](#terminal-data-directory)
- [Core ownership](#core-ownership)
- [Keystore ID](#keystore-id)
- [v4 file format](#v4-file-format)
- [Concurrency](#concurrency)
- [Secret payload](#secret-payload)
- [Account public keys](#account-public-keys)
- [Recovery phrase generation](#recovery-phrase-generation)
- [Signing](#signing)
- [Device authentication](#device-authentication)
- [Migration semantics](#migration-semantics)
- [Import and create](#import-and-create)
- [Security invariants](#security-invariants)
- [Verification](#verification)

</details>

## Terminal data directory

The [local store](../../session/src/storage.rs) manages a single data directory per CLI instance. Select it with `-d` or `GEMWALLET_DATA_DIR`. A running instance holds the directory lock. Treat the entire directory as sensitive.

| Location | Contents |
| --- | --- |
| `state.json` | Local account metadata, settings, contacts, cached balances and transaction state. This file sits outside the encrypted secret records. |
| `keystore/` | Encrypted recovery phrases and imported keys for signing wallets. Watch-only accounts have no signing secret. |
| `bip39_keystore/` | Optional BIP-39 passphrases encrypted separately under the corresponding keystore IDs. |

The user chooses a wallet password. [Remembered access](../CLI.md#unlock-and-lock) can cache it in the Linux user keyring or Windows Credential Manager for up to 24 hours of access. A BIP-39 passphrase affects derivation and remains separate from this password. [Password changes](../../session/src/rekey.rs) cover both stores.

A [CLI archive](../../session/src/backup.rs) packages local state and both stores in an encrypted backup. A single v4 JSON file cannot restore every account setting. See [backup and restore](../CLI.md#protect-and-restore-your-wallets).

## Core ownership

- `gem_keystore`: BIP-39, Algorand Native, Monero and TON Native mnemonic helpers, v4 encrypted file format, v3 WalletCore reader, raw secret storage. The `Keystore` trait is the backend-neutral contract (import, decrypt, verify, change password, list, delete); `FileKeystore` is its file backend for Unix and Windows (Windows requires persistent file ACLs) (owner-only files, atomic rename, process-global lock). Sealing and opening a v4 secret lives in [storage/secret.rs](../../core/crates/gem_keystore/src/storage/secret.rs). `open`, `import_v3` and `delete_v3` are file-backend-only.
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

## v4 file format

JSON layout (see [crates/gem_keystore/README.md](../../core/crates/gem_keystore/README.md) for the full example):

```json
{
  "version": 4,
  "id": "<uuid v5>",
  "kind": "mnemonic | private_key",
  "crypto": {
    "kdf": {
      "algorithm": "argon2id",
      "memory_kib": 19456,
      "iterations": 2,
      "parallelism": 1,
      "salt": "<hex>",
      "output_len": 32
    },
    "cipher": { "algorithm": "aes-256-gcm", "nonce": "<hex>", "tag_len": 16 },
    "ciphertext": "<hex, tag appended>"
  }
}
```

The plaintext inside the ciphertext is the raw secret bytes (UTF-8 phrase or raw bytes), interpreted by the authenticated `kind`.

Security rules:

- The metadata is plaintext but every field except `crypto.ciphertext` is authenticated as AES-GCM AAD, via a canonical re-serialization of the parsed values (reformatting the JSON is harmless; changing any value fails authentication).
- Managed reads require the authenticated `id` to match the filename id.
- Metadata from `list`, `get_meta`, or `inspect` is not proof of migration success.
- Passworded `verify` or a real decrypt is required before trusting a file for migration state.
- Unknown JSON fields are rejected (`deny_unknown_fields`); nothing unauthenticated can ride along in the file.
- Reads cap file and ciphertext sizes before parsing; writes reject anything the read cap would refuse later.
- Unknown versions, invalid ids, invalid KDF/cipher params, malformed files, and auth failures return typed errors.

Current crypto:

- Argon2id defaults to 19 MiB of memory, two iterations and parallelism one. See the [storage constants](../../core/crates/gem_keystore/src/storage/constants.rs).
- Random 16-byte salt per encryption.
- AES-256-GCM with random 12-byte nonce and 16-byte tag.
- Temp-file write, fsync, atomic rename, directory sync.
- Secret files are created with owner read/write permissions.

## Concurrency

`gem_keystore` serializes every file operation (create, read, delete, migrate) through a process-global lock (`OnceLock<Mutex<()>>` in `storage/queue.rs`); each `FileKeystore` operation takes the lock before touching disk.

- Concurrent create/read/delete on one wallet across threads and separate keystore instances cannot corrupt the file or produce duplicates, and create stays idempotent (deterministic id, atomic rename).
- A poisoned lock is recovered with `PoisonError::into_inner`, so subsequent file access remains serialized instead of panicking.

## Secret payload

The encrypted payload is exactly one of:

- normalized BIP-39, Algorand Native, Monero or TON Native mnemonic phrase
- raw secret bytes in a `private_key` record, used for key material in `keystore/` and BIP-39 passphrase bytes in `bip39_keystore/`

v4 does not store wallet names, app wallet ids, account lists, addresses, public keys, derivation paths, xpubs, or WalletCore `activeAccounts`.

Single-chain Monero phrase wallets use `single_monero_<address>` and store the validated phrase in an encrypted mnemonic record. The optional BIP-39 passphrase uses the existing separate encrypted store. The wallet metadata keeps the derivation type and any BIP-39 path independently of scan checkpoints. The wallet verifies the derived address before using the keys. Existing `privateKey_monero_<address>` records continue to hold only the spend key.

Single-chain Algorand Native import checks the 25 English words, zero padding and SHA-512/256 checksum before encrypting the normalized phrase. The account stores `algorand-native` in its derivation path field. Signing decodes the Ed25519 seed directly from the phrase without a passphrase or derivation path.

Single-chain TON Native import validates 24 English words against the TON seed version before storing the phrase as a mnemonic. The account records the derivation mode as `ton-native` in its derivation path field. Signing uses that mode to derive the Ed25519 key directly from the TON seed. BIP-39 import retains its own checksum validation.

## Account public keys

Account metadata can carry `Account.extended_public_key`. Its contents depend on the chain and derivation method. Wallet addresses, derivation paths and public keys belong to the account record. Preserve them when migrating state. See [derivation](../../core/crates/gem_derivation/src) and [account formats](../CHAINS.md).

## Recovery phrase generation

New BIP-39 mnemonics are generated in `gem_keystore` (`Mnemonic::generate`):

- Entropy comes from `gem_crypto::random::bytes`, which calls `getrandom::fill` — reading the OS CSPRNG directly (`getrandom(2)` / `getentropy` / `BCryptGenRandom`), not a userspace or seeded PRNG.
- 32 random bytes are drawn and truncated to the BIP-39 entropy length for the requested word count (16 bytes / 12 words … 32 bytes / 24 words), then encoded as an English BIP-39 phrase.
- Entropy is held in `Zeroizing` and wiped once the phrase is built.
- Imported BIP-39 phrases are split on any Unicode whitespace, lowercased, and validated against the BIP-39 English wordlist before use. No Unicode normalization is applied, so words containing compatibility characters (full-width letters, ligatures) are reported as invalid words.

## Signing

The [CLI wallet service](../../session/src/wallet_service.rs) checks unlock state and wallet type. For single-chain transactions it matches the sender and chain to a stored account, obtains the account key locally and calls the chain signer. TON signing also uses the saved wallet ID. For multichain accounts with sibling derivation, signing passes the stored account path and any BIP-39 passphrase to Gemstone.

[Message signing](../../session/src/message.rs) and [swap submission](../../session/src/network/swap.rs) have their own input and review rules. The [Core signing router](../../core/gemstone/src/signer/chain.rs) handles chain-specific transaction signing. The storage crate stays independent of this dispatch.

## Device authentication

The [Core device protocol](INTEGRATIONS.md#authentication) uses a separate identity for API requests. It does not unlock CLI wallets.

## Migration semantics

The following rules describe Core’s legacy v3 migration APIs. The CLI archive command accepts its own backup format.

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

## Import and create

[Setup](SETUP.md) derives a preview locally. Saving a signing wallet writes the encrypted records and account metadata. The CLI uses its own wallet service and local store for this operation. [Watch-only setup](SETUP.md#watch-a-public-address) stores the public account without generating a secret.

## Security invariants

- Do not log, print, persist, snapshot, or expose mnemonic/private-key material.
- Routine maintenance paths must call Rust APIs returning non-secret outputs.
- Keep signing material within the local signing path. Return signed records to the submission code.
- Mnemonic/private-key export is only for explicit backup/recovery UI.
- Deleting a wallet must remove every on-disk secret copy (v4 and any v3) before wallet metadata; retain the shared app-wide password.
- Header inspection is diagnostic only and never migration proof.
- All path construction must go through validated keystore ids.
- Keep v3 parsing capped and typed-error based.
- Keep WalletCore references out of production keystore flows except explicit legacy migration support during rollout.
- Handle missing files separately from failed reads, integrity errors and incorrect passwords. Never replace a secret on a failed read.

## Verification

Run `just core test gem_keystore` from the repository root. In `core/`, use `cargo bench -p gem_keystore --features storage` for encryption and decryption measurements. Test migrations and restores only with disposable fixtures. Header inspection alone cannot establish ownership or integrity.

[Back to top](#wallet-storage-and-gem-keystore-v4)
