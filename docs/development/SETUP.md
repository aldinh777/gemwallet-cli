# Wallet setup

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

**Setup** · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

Setup covers new wallets, recovery, watch-only accounts and derivation from an existing wallet.

<details>
<summary>On this page</summary>

- [CLI setup navigation](#cli-setup-navigation)
- [Import wallet](#import-wallet)
- [Derive a wallet from an existing wallet](#derive-a-wallet-from-an-existing-wallet)
- [TON address discovery](#ton-address-discovery)
- [Recovery material](#recovery-material)

</details>

## CLI setup navigation

Press Enter or `l` to open a menu item. The menu lists **Create Wallet**, **Import Recovery Phrase**, **Import Singlechain Private Key** and **Watch Public Address** in that order. Derive from appears last when available.

Escape goes back one screen. From a chain picker it returns to the form without changing the selection. From the password screen it returns to the preceding backup, passphrase, address review or private-key screen. Leaving address review restores the same editing field. Leaving a creation or import form clears its draft and returns to the menu with the same option highlighted. From the menu, Escape returns to Wallets if a wallet exists. On first run the menu stays open. After saving, Escape dismisses the scan screen and keeps the saved wallet.

### CLI wallet creation

Choose **Create Wallet** at first run or from the Wallets menu opened with `a`. The form opens on **Mode** with **Multichain** selected. Press ↑ to edit **Wallet Name**. Use ↑ and ↓ to move between fields and ← and → to change options. **Singlechain** adds a chain selector with search on `/` and offers the phrase types supported by that network. Single-chain wallets use the network’s default derivation and account settings. Existing wallets keep their own phrases and settings.

| Network | Phrase options |
| --- | --- |
| All networks | BIP-39 with 12, 15, 18, 21 or 24 words, selected on **Phrase Size** |
| Algorand | Also Algorand Native with 25 words |
| TON | Also TON Native with 24 words |
| Monero | Also Polyseed with 16 words or Monero Legacy with 25 words |

Back up the words in order, the network and the phrase type. BIP-39 offers a separate optional passphrase after the backup step. For Monero, record the restore height. The default of 0 scans from the beginning. Use a height at or before the first payment to avoid missing funds.

Press Enter on any field, including Chain, to generate a fresh phrase. Escape from the backup screen discards the generated phrase and returns to the form with the settings intact. The CLI asks for three distinct, randomly selected word positions before it can save. Esc during this check returns to the same phrase. Completing the check and any required password steps creates and selects the new wallet. The global wallet password protects the phrase.

### Watch a public address

Choose a network and enter a valid public address. The CLI stores a watch-only wallet with no key. Networks requiring local scanning keys are excluded. Watch-only wallets can display balances and addresses. Signing, activation, key export and address derivation are unavailable. Creating the first signing wallet still requires a new lock password.

## Import wallet

For [Multichain import](../CLI.md#import-a-wallet), use the original BIP-39 phrase and any passphrase. For [Singlechain recovery](../CLI.md#single-chain-recovery), match the original network, scheme, path and address type. For individual keys, check the [network-specific formats](../CHAINS.md#import-formats).

After single-chain phrase creation or recovery, the wallet checks additional address types in the background. Bitcoin and Bitcoin Blake2b check the four standard address types at their default paths. Polkadot and Kusama check their standard schemes. TON and Starknet check supported contract versions for the selected key, except when importing a custom contract. The wallet keeps the selected address, including a custom path, and adds funded alternatives. TON also keeps active contracts. A failed lookup leaves the selected account intact and shows an incomplete scan warning.

In private-key import and Watch Public Address, use ← and → on Chain to cycle networks or press `/` to search by network name or ticker. Use the arrow keys to highlight a match and press Enter to select it. Esc returns to the form with the previous selection.

In both forms, Enter on Chain moves to the address or private-key field. If the form is already valid, Enter starts the import. Private-key import requires a valid key and any required second key and restore height.

The address box stays visible throughout phrase entry. The CLI previews the receiving address locally once the phrase passes its checksum and the derivation settings are valid. Editing the phrase, BIP-39 passphrase, network, path or contract clears the preview. Multichain import shows the Ethereum address used to identify the wallet during entry. The Import hint is gray until the address preview is ready, any required restore height is valid and focus leaves Chain. Press Enter to review it alongside the Bitcoin Native SegWit and Solana addresses. Press Enter again to continue or Esc to edit. Previewing never saves the wallet or starts a network scan.

### Monero single-chain phrase import

Choose Singlechain and search for Monero or XMR. Use the left and right arrows on Phrase Type to choose BIP-39 (default), Polyseed (16 English words), or Monero Legacy (25 English words including the checksum). For Polyseed, enter each full word or at least its first four letters. Export shows the full words. Changing the Monero phrase type clears the word grid. Encrypted Polyseeds, custom Polyseed features and legacy seed offsets are unsupported.

BIP-39 supports 12, 15, 18, 21 or 24 words, an optional BIP-39 passphrase and an editable derivation path. The default is `m/44'/128'/0'/0/0`, matching the first Monero account in a multichain wallet. Polyseed and Monero Legacy derive directly. The path stays visible in gray and cannot be edited. Phrase Size and the BIP-39 passphrase are hidden. The wallet lock password protects the stored phrase for all three types.

Enter a restore block height at or before the first payment. A later height can miss earlier payments. Verify the receiving address before continuing. Export Seed Phrase shows the original words and recovery settings after password verification. Export Private Key shows the spend and view keys.

### Starknet single-chain phrase import

Use the left and right arrows on Contract to choose OpenZeppelin (default), Argent, Braavos, OKX, or Custom. Changing the contract preserves the derivation path. Verify the receiving address before continuing. Only the selected address is imported.

For Custom, enter a nonzero class hash and a JSON array of constructor values, such as `[0, "$pubkey", "0x1"]`. Quote hexadecimal values and integers larger than 64 bits. Use `[]` for an empty constructor. The CLI uses the derived public key as the salt and substitutes it for each `"$pubkey"`. Keep the class hash, constructor and path for recovery. The CLI can display an unknown contract’s address and balance, but signing and activation are disabled unless the address matches a supported preset for the derived key.

### Algorand single-chain phrase import

Use the left and right arrows on Phrase Type to switch between BIP-39 (default) and Algorand Native. Algorand Native takes 25 English words and restores one address. The path stays visible in gray and cannot be edited. Phrase Size and the BIP-39 passphrase are hidden. Verify the address before saving. The wallet encrypts the phrase so you can export it later.

### TON single-chain phrase import

Use the left and right arrows on Phrase Type to switch between BIP-39 and TON Native. For BIP-39, use the same arrows on Phrase Size to select 12, 15, 18, 21 or 24 words. TON Native always uses 24 words and hides Phrase Size. Choose the format used by the original wallet. Word count alone cannot identify it. TON Native checks the TON seed version and derives the key directly. The path stays visible in gray and cannot be edited. The BIP-39 passphrase is hidden. Only TON Native phrases without a separate mnemonic password are supported. The wallet lock password still protects the stored phrase.

Use the left and right arrows on Contract to choose V4R2 (default), W5, or Custom. Changing the contract keeps the derivation path. Verify the receiving address before continuing. Only this address is imported. For V4R2 and W5, Fetch Addresses can add the other version later.

For V4R2 and W5, Wallet ID starts at the mainnet default for the selected version (`698983191` for V4R2 and `2147483409` for W5). Press Ctrl+U to clear it and enter the full unsigned 32-bit ID in decimal or with a `0x` prefix. W5 expects the complete wallet ID, including the network context. Changing the ID changes the address. Keep the version, wallet ID, phrase type and any BIP-39 derivation path for recovery.

For Custom, paste the contract code and initial data as two separate single-root base64 BOCs. The CLI builds the workchain 0 address from those cells without inserting a public key. The phrase alone cannot recreate the address or prove control of the contract. Keep both BOCs, the phrase type and any BIP-39 derivation path for recovery. Signing is available only when the address matches V4R2 or W5 for the derived key.

## Derive a wallet from an existing wallet

In the CLI, highlight a wallet backed by a Secret Phrase in Wallets and press `a`. Below **Watch Public Address**, the menu shows **Derive from** followed by the wallet’s name. Select it to review the suggested wallet name (for example, `Main-1`). Keep the suggestion or edit it. Press Escape to cancel or, with the wallet unlocked, press Enter to create and select the sibling wallet on supported networks. First-run onboarding offers create and import.

The initial balance scan checks every network that supports sibling derivation for a multicoin sibling. It adds funded accounts to the sibling’s existing networks. A single-chain sibling scans its own network.

## TON address discovery

When creating or importing a multichain wallet or importing a TON private key, the CLI checks the V4R2 and W5 addresses on TON mainnet independently and saves each address that holds TON or has an active wallet contract. A TON private-key wallet starts with both addresses and keeps both available on the Receive screen if the scan finds neither. Both are displayed in non-bounceable form so either can receive funds before deployment. The first outgoing transfer from an undeployed address deploys its wallet contract.

## Recovery material

Derivation happens locally. Never include recovery words or private keys in logs. When using SSH, the terminal session connects to the machine running `gw`. Use a trusted host and avoid recording the session. Review [export and clipboard limits](../CLI.md#export-keys-and-recovery-phrases) before revealing secrets.

[Back to top](#wallet-setup)
