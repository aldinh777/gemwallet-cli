# Onboarding

Getting a wallet into the app: create a new one, or import one with a Secret Phrase, a private key or an address.

New and imported wallets default to `#1`, `#2`, and so on. Numbering starts at the current wallet count plus one and skips names already in use.

## CLI setup navigation

The menu lists **Create Wallet**, **Import Recovery Phrase**, **Import Singlechain Private Key** and **Watch Public Address** in that order. Derive from appears last when available.

Escape goes back one screen. From a chain picker it returns to the form without changing the selection. From the password screen it returns to the preceding backup, passphrase, address review or private-key screen. Leaving address review restores the same editing field. Leaving a creation or import form clears its draft and returns to the menu with the same option highlighted. From the menu, Escape returns to Wallets if a wallet exists. On first run the menu stays open. After saving, Escape dismisses the scan screen and keeps the saved wallet.

## Create wallet

```mermaid
flowchart LR
    A[Accept Terms] --> B[Security reminder] --> C[Secret Phrase] --> D[Secret Phrase verification] --> E[Wallet created] --> F[Wallet screen]
```

1. The user accepts the terms and reads the security reminder.
2. The user sees a new 12-word Secret Phrase in two numbered columns and can copy it.
3. The user verifies it on the "Confirm" screen by tapping the words back in order, shuffled inside groups of four.
4. The app creates the wallet, selects it, and opens the wallet screen.

| When | Expected | Why |
|---|---|---|
| The terms were already accepted on this install | they are not asked again; the security reminder still shows on every create | |
| The user accepts the terms | the next screen opens once; whether the terms are asked is decided when create or import opens, not while it is open | accepting must not also replace the screen underneath |
| The user taps a word that is not the next one on "Confirm" | the word shakes, turns red for a moment and plays the error [haptic](../PRODUCT.md#haptics); nothing is filled in | a tap that did nothing read as slow or broken |
| The Secret Phrase holds the same word twice | either of its two buttons fills either place, and each button is used once | the two words are the same, so neither tap is wrong |

### CLI wallet creation

Choose **Create Wallet** at first run or from the Wallets menu opened with `a`. The form opens on **Mode** with **Multichain** selected. Use ↑ and ↓ to move between fields and ← and → to change options. **Singlechain** adds a chain selector with search on Enter or `/` and offers the phrase types supported by that network. Single-chain wallets use the network’s default derivation and account settings. Existing wallets keep their own phrases and settings.

| Network | Phrase options |
|---|---|
| All networks | BIP-39 with 12, 15, 18, 21 or 24 words, selected on **Phrase Size** |
| Algorand | Also Algorand Native with 25 words |
| TON | Also TON Native with 24 words |
| Monero | Also Polyseed with 16 words or Monero Legacy with 25 words |

Back up the words in order, the network and the phrase type. BIP-39 offers a separate optional passphrase after the backup step. For Monero, record the restore height. The default of 0 scans from the beginning. Use a height at or before the first payment to avoid missing funds.

Press Enter outside the chain selector to generate a fresh phrase. Escape from the backup screen discards the generated phrase and returns to the form with the settings intact. The CLI asks for three distinct, randomly selected word positions before it can save. Esc during this check returns to the same phrase. Completing the check and any required password steps creates and selects the new wallet. The global wallet password protects the phrase.

### Watch a public address

Choose a network and enter a valid public address. The CLI stores a watch-only wallet with no key. Networks requiring local scanning keys are excluded. Watch-only wallets can display balances and addresses. Signing, activation, key export and address derivation are unavailable. Creating the first signing wallet still requires a new lock password.

## Import wallet

```mermaid
flowchart LR
    A[Import Wallet] --> B[Multichain or a network] --> C[Secret Phrase, private key or address] --> D{Already in the app?}
    D -- yes --> E[Opens the existing wallet]
    D -- no --> F[Wallet imported] --> G[Wallet screen]
```

1. The user taps Import Wallet and picks Multichain or a network.
2. The user types, pastes or scans a Secret Phrase, a private key or an address, and taps Import.
3. The wallet is imported, named and selected in one step, and the wallet screen opens.

The Import screen, top to bottom:

| Part | Multichain | A single network |
|---|---|---|
| Title | Multichain | the network, such as Ethereum |
| Picker | none | Phrase, Private Key where the network supports one, and Address |
| Input | the Secret Phrase | the picked kind |
| Buttons under the input | Paste | Paste and Scan, side by side |
| Note under the input | none | with Address, the view-only warning |
| Main button | Import | Import |

| When | Expected | Why |
|---|---|---|
| The user picks Multichain | it takes a Secret Phrase | |
| The user picks a single network | it takes a Secret Phrase, a private key where the network supports one, or an address for a watch-only wallet | |
| The user taps Paste | the copied text fills the input; a pasted Secret Phrase or private key is then cleared from the clipboard | a secret must not stay on the clipboard |
| A private key is entered for Sui or Aptos | Sui takes `suiprivkey1…` (SIP-15) and Aptos `ed25519-priv-0x…` (AIP-80), and both still take bare hex | bare hex is what the app and older wallets exported before the standard formats |
| A private key is entered for Solana or NEAR | Solana takes the base58 64-byte keypair or hex, NEAR `ed25519:` with the base58 64-byte keypair; a Solana address, a NEAR public key and a NEAR implicit account are refused as an invalid private key | an address read as a key makes a wallet at another address whose key is public, and anyone can take funds sent there |
| The user taps Paste with nothing on the clipboard | the input stays as it is | there is nothing to paste over what was typed |
| The user taps Scan | the scanner opens for the picked kind, and the scanned code fills the input | |
| The user types a Secret Phrase | word suggestions complete the last word, and a tap replaces it | |
| The cursor is inside the phrase | no suggestions show | a tap never changes the wrong word |
| An address is typed as a name | the resolved name becomes the wallet name | |
| The wallet already exists | it is simply opened | |
| The wallet already exists and the app lock offer is due | the "already imported" sheet closes, then the offer opens | the offer must not open behind the sheet |
| An import fails | its error shows in an alert after every failed attempt | a retry with the same mistake must not look like nothing happened |
| A Secret Phrase has words outside the word list | those words turn red in the input until it changes | the user sees which word to fix without matching the list to the phrase |
| The system closes the app after the first wallet and the user returns | the screen the user left opens | |

Names follow the shared [Names](../PRODUCT.md#names) section.

In CLI private-key import, focus Chain and press Enter or `/` to search by network name or ticker. Use the arrow keys to highlight a match and press Enter to select it. Esc returns to the form with the previous selection.

The address box stays visible throughout phrase entry. The CLI previews the receiving address locally once the phrase passes its checksum and the derivation settings are valid. Editing the phrase, BIP-39 passphrase, network, path or contract clears the previous address. Multichain import previews the Ethereum address used to identify the wallet. Press Enter to review the address, then Enter to continue or Esc to edit. Previewing never saves the wallet or starts a network scan.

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

In the CLI, highlight a wallet backed by a Secret Phrase in Wallets and press `a`. Below **Watch Public Address**, the menu shows **Derive from** followed by the wallet’s name. With the wallet unlocked, selecting that option creates and selects a sibling wallet on the supported networks. First-run onboarding offers create and import.

The initial balance scan checks every network that supports sibling derivation for a multicoin sibling. It adds funded accounts to the sibling’s existing networks. A single-chain sibling scans its own network.

## App lock offer

```mermaid
flowchart LR
    A[Wallet created or imported] --> B{Offered before, already on, or unavailable?}
    B -- no --> C[Enable Face ID or Passcode, or Skip] --> D[Wallet screen]
    B -- yes --> D
```

| When | Expected | Why |
|---|---|---|
| A wallet is created or imported, the device has biometrics or a passcode, and app authentication is off | before the wallet screen, the app offers to turn it on with Enable and Skip | a new wallet should not stay open to anyone holding the unlocked phone |
| The offer opens | it is titled with the device's unlock method, Face ID, Touch ID, Optic ID or Passcode, with that method's symbol and Enable with its name | the user sees the exact unlock they are turning on |
| The user taps Enable | the device asks for authentication, then app authentication is on as if turned on in Settings → Security | |
| The authentication prompt is cancelled or fails | the offer stays open | |
| The user taps Skip or goes back | the wallet screen opens | Settings → Security still turns it on |
| The offer was shown once on this install | it is not shown again, whatever was chosen | |
| The phone rotates, or the theme or language changes, while the offer is open | the offer stays open over the wallet | the wallet is already created; going back to the welcome screen would offer to create it again |
| App authentication is already on, or the device has no biometrics or passcode | no offer | |

## After create and import

```mermaid
flowchart TD
    A[Wallet screen opens] --> B{Created here?}
    B -- yes --> C[Default assets at zero, live prices, welcome banner]
    B -- no --> D[Fetch balances]
    B -- no --> E[Discover tokens]
    B -- no --> F[Load transactions]
    B -- no --> G[Load NFTs]
    D --> H[List updates]
    E --> H
    F --> H
    G --> H
```

| When | Expected | Why |
|---|---|---|
| The wallet was created | its default assets, live prices and the welcome banner with Buy and Receive; nothing is fetched until its second refresh | a created wallet has no history |
| The wallet was imported | it fetches its balances, discovers its tokens, and loads its transactions and NFTs, four separate requests at the same time | |
| An imported wallet's token discovery has not completed | a "Loading" row stays above the list | |

When creating or importing a multichain wallet or importing a TON private key, the CLI checks the V4R2 and W5 addresses on TON mainnet independently and saves each address that holds TON or has an active wallet contract. A TON private-key wallet starts with both addresses and keeps both available on the Receive screen if the scan finds neither. Both are displayed in non-bounceable form so either can receive funds before deployment. The first outgoing transfer from an undeployed address deploys its wallet contract.

## Rules

- The Secret Phrase never leaves the device and is never written to a log.
- Showing and copying a Secret Phrase or private key follow the shared [Secrets](../PRODUCT.md#secrets) section.
