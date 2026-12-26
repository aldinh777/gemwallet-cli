# Wallet setup

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

**Setup** · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

## CLI setup navigation

Enter or `l` opens Create Wallet, Import Recovery Phrase, Import Singlechain Private Key, Watch Public Address or Derive from (when available).

Esc goes back. Pickers preserve selection, password returns to the preceding step and address review restores focus. Leaving a form clears its draft but keeps the menu selection. Esc leaves setup only with a saved wallet. Dismissing a scan keeps the wallet.

### CLI wallet creation

Choose **Create Wallet** at first run or press `a` in Wallets. Mode defaults to Multichain. Use ↑ for Wallet Name, ↑/↓ for fields and ←/→ for options. Singlechain adds network search (`/`), network phrase types and default derivation and account settings.

| Network      | Phrase options                                                      |
| ------------ | ------------------------------------------------------------------- |
| All networks | BIP-39 with 12, 15, 18, 21 or 24 words, selected on **Phrase Size** |
| Algorand     | Also Algorand Native with 25 words                                  |
| TON          | Also TON Native with 24 words                                       |
| Monero       | Also Polyseed with 16 words or Monero Legacy with 25 words          |

Record words in order, network and phrase type. BIP-39 offers an optional passphrase after backup. Record Monero’s restore height at or before the first payment. Default 0 scans from the beginning.

Enter on any field generates a fresh phrase. Esc from backup discards it and keeps settings. Confirm three random distinct words. Esc during confirmation returns to the same phrase. Complete password setup to save and select the wallet. The global password protects the phrase.

### Watch a public address

Enter a valid network address to watch balances without keys. Networks requiring scanning keys are excluded. No signing, activation, key export or derivation. The first signing wallet still needs a lock password.

## Import wallet

For [Multichain import](../CLI.md#import-a-wallet), use the original BIP-39 phrase and any passphrase. For [Singlechain recovery](../CLI.md#single-chain-recovery), match the original network, scheme, path and address type. For individual keys, check the [network-specific formats](../CHAINS.md#import-formats).

After single-chain phrase setup, background discovery keeps the chosen address and custom path, adds funded alternatives and retains active TON contracts. Lookup failures warn of incomplete scans. Checks cover four default Bitcoin and Bitcoin Blake2b formats, standard Polkadot and Kusama schemes and supported TON and Starknet contracts for the key. Custom contracts skip discovery.

For keys and watch addresses, cycle Chain with ←/→ or search by name or ticker with `/`. Arrows highlight, Enter selects and Esc cancels. Enter on Chain advances to input or submits a valid form. Include any required second key and restore height.

Phrase previews run locally after checksum and derivation validation. Edits invalidate them. Multichain shows Ethereum first. Once the preview and required height are valid, leave Chain and press Enter to review Bitcoin Native SegWit and Solana too. Enter continues, Esc edits. Preview never saves or scans.

For Singlechain use ←/→ on Phrase Type or Contract. Verify the address before saving. BIP-39 supports the sizes above, optional passphrase and editable path. Native formats hide size and passphrase and disable path editing.

### Monero single-chain phrase import

Select Monero (XMR). Choose BIP-39 (default), Polyseed (16 English words, first four letters accepted, full words exported) or Monero Legacy (25 English words including checksum). Switching clears the grid. No encrypted Polyseeds, custom features or legacy offsets.

The default BIP-39 path is `m/44'/128'/0'/0/0`, matching the first multichain Monero account. Polyseed and Monero Legacy derive directly.

A late restore height can miss payments. Verify the address. After password verification, Export Seed Phrase shows words and settings. Export Private Key shows spend and view keys.

### Starknet single-chain phrase import

Choose OpenZeppelin (default), Argent, Braavos, OKX or Custom. Switching preserves the path. Verify the selected address.

Custom requires a nonzero class hash and JSON constructor array such as `[0, "$pubkey", "0x1"]` or `[]`. Quote hex and integers over 64 bits. The derived public key supplies the salt and replaces each `"$pubkey"`. Save hash, constructor and path. Unknown contracts show addresses and balances. Signing and activation require a preset match for the derived key.

### Algorand single-chain phrase import

BIP-39 is default. Algorand Native restores one address from 25 English words encrypted for later export.

### TON single-chain phrase import

Match the original type. Both can use 24 words. Adjust BIP-39 size with ←/→. TON Native checks seed version and derives directly from 24 words without a separate mnemonic password.

Choose V4R2 (default), W5 or Custom. Switching preserves the path. Verify the address. Fetch Addresses can add the other standard version later.

Mainnet Wallet ID defaults to `698983191` (V4R2) or `2147483409` (W5). Clear with `Ctrl+U`. Enter the full unsigned 32-bit ID in decimal or `0x` hex, including W5 network context. Changing ID changes the address. Save version, ID, phrase type and BIP-39 path.

Custom uses separate single-root base64 BOCs for code and initial data. Workchain 0 derivation inserts no public key. The phrase alone cannot reconstruct the address or prove control. Keep both BOCs, phrase type and BIP-39 path. Signing requires a V4R2 or W5 match for the derived key.

## Derive a wallet from an existing wallet

Select a Secret Phrase wallet, press `a` and choose **Derive from**. Edit the suggested name if needed. Esc cancels. Enter creates and selects the sibling while unlocked.

Multichain siblings scan all eligible networks and add funded accounts. Singlechain siblings scan only their network.

## TON address discovery

Multichain setup and TON key import check V4R2 and W5 independently on mainnet. Keep funded or active addresses. Key imports retain both on Receive if neither qualifies. Non-bounceable addresses accept funds before deployment. First send deploys the contract.

## Recovery material

Derivation happens locally. Never include recovery words or private keys in logs. When using SSH, the terminal session connects to the machine running `gw`. Use a trusted host and avoid recording the session. Review [export and clipboard limits](../CLI.md#export-keys-and-recovery-phrases) before revealing secrets.
