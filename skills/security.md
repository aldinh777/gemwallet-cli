# Security

## Establish Security Invariants Before Editing

Identify invariants before editing. Proceed within authorization when they hold. Resolve out-of-scope or undecided security changes with the user.

- Seed phrases, private keys, backup material, wallet import and export
- Transaction construction, signing, simulation, and submission
- Address parsing, chain selection, asset identifiers, and amount conversion ([human input vs machine strings](../docs/development/ARCHITECTURE.md#number-parsing-human-input-vs-machine-strings))
- Authentication, the Linux keyring, Windows Credential Manager, locking, archives and password changes
- Pasted recipients, payment URIs, backup files and other external payloads. Apply the same rules to Core link and WalletConnect parsers when changing them.
- Any `core/` cryptographic, signing, encoding, or generated-model change

## Non-Negotiable Rules

- Never log, print, persist, or transmit secret material outside the approved secure-storage path
- Limit secret copies to the local operation that needs them. Use zeroizing buffers and clear drafts on exit. Address previews may derive accounts locally but must never persist the draft or start a network scan.
- Never add test fixtures containing real secrets, production credentials, or reusable wallet material
- Use request headers for provider API keys. If unsupported, use the JSON body. Only use URLs if the provider documents neither option. URLs can leak through logs, caches, metrics and errors.
- Pin every third-party GitHub Action and reusable workflow to a full commit SHA with its version in a trailing comment; a tag can be moved to other code after review
- Do not weaken existing confirmation, signing, simulation, or authentication checks for convenience
- Keep transaction-critical values explicit: chain, asset, amount, recipient, fee, nonce, calldata, and signature context must not become ambiguous
- Validate external input defensively and prefer existing parsers, mappers, and domain types over ad hoc string handling
- Distrust provider spenders, routers, targets, calldata and approval metadata. Before constructing an approval, validate each authority independently against provider-and-chain policy, including every Permit2 and multi-call step. Exact amounts cannot authorize spenders. Bind the final target to the validated route.
- Declare callable and approvable contracts per network. Reject mismatched quote data before signing. Document unbound providers (per-swap deposits or on-device construction) in the product binding table.

## Storage and Auth

- Use the [encrypted keystores](../docs/development/KEYSTORE.md) for wallet material and optional BIP-39 passphrases. Keep secrets out of `state.json`, diagnostics, terminal captures and shell arguments.
- Keep the [Linux](../session/src/unlock_cache.rs) and [Windows](../session/src/unlock_cache_windows.rs) unlock caches opt-in and time-limited. Explicit locking must clear remembered access. Preserve separate Core device authentication when working on those services.
- Keep lock, unlock, and session flows aligned with current platform behavior
- Before adding recovery behavior, classify the stored material as user-owned and irreplaceable or safely regenerable. Never reset seed phrases, imported private keys, wallet passwords, or other irreplaceable material as a generic recovery strategy.
- Retry only errors known to be transient. Do not catch a broad exception class and retry persistent authentication-tag, integrity, decryption, or key-invalidated failures through the same broken storage path.
- Scope reset/recovery to the smallest regenerable namespace after tracing every consumer. A device-auth identity failure must not clear wallet secrets, password storage, or unrelated preferences.
- Describe a recovery fix by the observed paths it covers. Do not imply that one exception mapping or retry handles every platform keystore failure.
- Handle keystore and keyring errors explicitly. Never interpret unreadable encrypted records as an empty wallet. Preserve directory locking and [password change recovery](../session/src/rekey.rs).

## Optional External Security Skills

[Trail of Bits](https://github.com/trailofbits/skills) offers audit workflows and [SkillSpector](https://github.com/NVIDIA/SkillSpector) checks agent skills. Keep reviews in scope and retain repository verification. Never install or run tools that upload secrets, private code, wallet data, signing payloads or credentials without explicit approval.

## Review Checklist

Before finishing a security-sensitive change, check:

1. No secret material is exposed in logs, errors, analytics, snapshots, tests, or local storage
2. A secret phrase or private key crosses into Gemstone only at the import, export or signing call that needs it, not per keystroke or inside a session record
3. Transaction inputs and outputs remain explicit, validated, and correctly typed
4. Existing auth and confirmation gates still execute on every required path
5. New external-input handling is validated against malformed or hostile input
6. Cross-platform verification follows [Cross-Platform Awareness](cross-platform-awareness.md)
7. Approval spenders, routers, transaction targets, and multi-call destinations are independently authorized rather than cross-checked only against values from the same response
