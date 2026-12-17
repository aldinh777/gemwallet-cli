# Supported networks

<!-- nav:start -->

[Home](../README.md) · [CLI Guide](CLI.md) · **Chains** · [About](FORK.md) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

The CLI lists **58 networks**. Use the network name or ticker in the picker. The ID column gives the internal identifier used in wallet data. A ticker or address alone can match several networks.

[Import formats](#import-formats) · [Bitcoin family](#bitcoin-family) · [Kaspa](#kaspa) · [EVM](#evm) · [Cosmos family](#cosmos-family) · [Substrate](#substrate) · [Other networks](#other-networks) · [Feature coverage](#feature-coverage)

## Import formats

| What you have                               | Choose                                                            | Coverage                                                                                                                                                                                                                       |
| ------------------------------------------- | ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| BIP-39 phrase                               | [Multichain](CLI.md#import-a-wallet)                              | One phrase, multiple networks using the wallet’s defaults                                                                                                                                                                      |
| BIP-39 phrase and specific account settings | [Singlechain](CLI.md#single-chain-recovery)                       | All 58 networks, with the defaults below                                                                                                                                                                                       |
| Network-specific phrase                     | Singlechain → Phrase Type                                         | [Algorand Native](product/onboarding.md#algorand-single-chain-phrase-import) (25 words), [TON Native](product/onboarding.md#ton-single-chain-phrase-import) (24), [Monero](CLI.md#monero-preview) Polyseed (16) or Legacy (25) |
| Private key or key pair                     | [Import Singlechain Private Key](CLI.md#private-key-import)       | All 58, using the network’s key format                                                                                                                                                                                         |
| Public address                              | [Watch Public Address](CLI.md#watch-a-public-address)             | 57 networks. Monero needs local scanning keys.                                                                                                                                                                                 |
| Encrypted `.gwb` archive                    | [Restore from the shell](CLI.md#protect-and-restore-your-wallets) | Restores saved accounts and settings together                                                                                                                                                                                  |

[Create Wallet](CLI.md#create-a-wallet) offers the same phrase choices. BIP-39 accepts 12, 15, 18, 21 or 24 words. Match the original phrase type, optional BIP-39 passphrase and derivation settings. Native phrases use their own rules. In particular, a 24-word TON phrase can belong to either format.

**Reading the tables.** Paths are Singlechain BIP-39 defaults. An apostrophe marks a hardened step. Key formats apply to direct private-key import. **Hex** means 32 bytes encoded as 64 hexadecimal digits. Address examples show the usual derived format, with shortened prefixes where useful. Compare the full preview with a known receiving address before saving.

## Bitcoin family

All seven use compressed mainnet WIF for [private-key import](product/wallet.md#cli-private-key-import). Several networks share a WIF prefix. Select the original network first.

| Network               | ID               | Address                 | Default path        |
| --------------------- | ---------------- | ----------------------- | ------------------- |
| Bitcoin (BTC)         | `bitcoin`        | Four types below        | `m/84'/0'/0'/0/0`   |
| Bitcoin BLAKE2b (XBT) | `bitcoinblake2b` | Four types below        | `m/84'/0'/0'/0/0`   |
| Bitcoin Cash (BCH)    | `bitcoincash`    | CashAddr `q…`           | `m/44'/145'/0'/0/0` |
| Dash (DASH)           | `dash`           | P2PKH `X…`              | `m/44'/5'/0'/0/0`   |
| Dogecoin (DOGE)       | `doge`           | P2PKH `D…`              | `m/44'/3'/0'/0/0`   |
| Litecoin (LTC)        | `litecoin`       | Native SegWit `ltc1q…`  | `m/84'/2'/0'/0/0`   |
| Zcash (ZEC)           | `zcash`          | Transparent P2PKH `t1…` | `m/44'/133'/0'/0/0` |

### Bitcoin and Bitcoin BLAKE2b

| Address type            | Script      | Prefix  | First receiving path |
| ----------------------- | ----------- | ------- | -------------------- |
| Native SegWit (default) | P2WPKH      | `bc1q…` | `m/84'/0'/0'/0/0`    |
| Legacy                  | P2PKH       | `1…`    | `m/44'/0'/0'/0/0`    |
| Legacy-SegWit (nested)  | P2SH-P2WPKH | `3…`    | `m/49'/0'/0'/0/0`    |
| Taproot                 | P2TR        | `bc1p…` | `m/86'/0'/0'/0/0`    |

[Phrase recovery](CLI.md#single-chain-recovery) lets you select the address type and edit the path. WIF restores all four address forms for **one key**. Other accounts or indices derived from a seed require their own keys or the original phrase.

## Kaspa

| Network     | ID      | Address                       | Key | Default path           |
| ----------- | ------- | ----------------------------- | --- | ---------------------- |
| Kaspa (KAS) | `kaspa` | `kaspa:q…`, x-only public key | Hex | `m/44'/111111'/0'/0/0` |

## EVM

These 27 networks share 20-byte `0x…` addresses, secp256k1 hex keys and the default path `m/44'/60'/0'/0/0`. Confirm the numeric chain ID when choosing a node or sending funds. The same key gives the same address on each network, with separate balances.

| Network             | ID            | Chain ID | Decimals | Token type |
| ------------------- | ------------- | -------- | -------- | ---------- |
| Arbitrum (ETH)      | `arbitrum`    | 42161    | 18       | ERC20      |
| Arc (USDC)          | `arc`         | 5042     | 18       | ERC20      |
| Avalanche (AVAX)    | `avalanchec`  | 43114    | 18       | ERC20      |
| Base (ETH)          | `base`        | 8453     | 18       | ERC20      |
| Berachain (BERA)    | `berachain`   | 80094    | 18       | ERC20      |
| BNB Chain (BNB)     | `smartchain`  | 56       | 18       | BEP20      |
| Celo (CELO)         | `celo`        | 42220    | 18       | ERC20      |
| Ethereum (ETH)      | `ethereum`    | 1        | 18       | ERC20      |
| Gnosis Chain (xDai) | `gnosis`      | 100      | 18       | ERC20      |
| HyperEVM (HYPE)     | `hyperliquid` | 999      | 18       | ERC20      |
| Ink (ETH)           | `ink`         | 57073    | 18       | ERC20      |
| Linea (ETH)         | `linea`       | 59144    | 18       | ERC20      |
| Manta (ETH)         | `manta`       | 169      | 18       | ERC20      |
| Mantle (MNT)        | `mantle`      | 5000     | 18       | ERC20      |
| Monad (MON)         | `monad`       | 143      | 18       | ERC20      |
| opBNB (BNB)         | `opbnb`       | 204      | 18       | BEP20      |
| Optimism (ETH)      | `optimism`    | 10       | 18       | ERC20      |
| Plasma (XPL)        | `plasma`      | 9745     | 18       | ERC20      |
| Polygon (POL)       | `polygon`     | 137      | 18       | ERC20      |
| Robinhood (ETH)     | `robinhood`   | 4663     | 18       | ERC20      |
| Sei EVM (SEI)       | `seievm`      | 1329     | 18       | ERC20      |
| Sonic (S)           | `sonic`       | 146      | 18       | ERC20      |
| Stable (USDT0)      | `stable`      | 988      | 18       | ERC20      |
| Tempo (USD)         | `tempo`       | 4217     | 6        | TIP20      |
| Unichain (ETH)      | `unichain`    | 130      | 18       | ERC20      |
| X Layer (OKB)       | `xlayer`      | 196      | 18       | ERC20      |
| zkSync (ETH)        | `zksync`      | 324      | 18       | ERC20      |

Tempo uses USD as a display placeholder and has no native asset. **HyperEVM** (`hyperliquid`, chain ID 999) and the **Hyperliquid** trading account (`hypercore`, [below](#other-networks)) both use HYPE and `0x…` addresses. Choose the account that holds your funds.

## Cosmos family

All six use Bech32 addresses and secp256k1 hex keys.

| Network          | ID          | Address      | Default path        |
| ---------------- | ----------- | ------------ | ------------------- |
| Axelar (AXL)     | `axelar`    | `axelar1…`   | `m/44'/118'/0'/0/0` |
| Celestia (TIA)   | `celestia`  | `celestia1…` | `m/44'/118'/0'/0/0` |
| Cosmos (ATOM)    | `cosmos`    | `cosmos1…`   | `m/44'/118'/0'/0/0` |
| Injective (INJ)  | `injective` | `inj1…`      | `m/44'/60'/0'/0/0`  |
| Osmosis (OSMO)   | `osmosis`   | `osmo1…`     | `m/44'/118'/0'/0/0` |
| THORChain (RUNE) | `thorchain` | `thor1…`     | `m/44'/931'/0'/0/0` |

## Substrate

| Network         | ID          | Address   | Singlechain default           |
| --------------- | ----------- | --------- | ----------------------------- |
| Bittensor (TAO) | `bittensor` | SS58 (42) | Sr25519 root                  |
| Kusama (KSM)    | `kusama`    | SS58 (2)  | Sr25519 root                  |
| Polkadot (DOT)  | `polkadot`  | SS58 (0)  | Ed25519 `m/44'/354'/0'/0'/0'` |

Multichain uses the Sr25519 root for all three. For [Singlechain recovery](CLI.md#single-chain-recovery), leave the Sr25519 path empty for the root. Polkadot and Kusama also let you switch schemes. Kusama’s Ed25519 default is `m/44'/434'/0'/0'/0'`. Direct hex key import uses Ed25519. Use phrase recovery for Sr25519 accounts.

## Other networks

| Network                 | ID                 | Address                          | Private key                                              | Default path           |
| ----------------------- | ------------------ | -------------------------------- | -------------------------------------------------------- | ---------------------- |
| Algorand (ALGO)         | `algorand`         | Base32, 58 characters            | Hex                                                      | `m/44'/283'/0'/0'/0'`  |
| Aptos (APT)             | `aptos`            | 32-byte `0x…`                    | `ed25519-priv-` hex or hex                               | `m/44'/637'/0'/0'/0'`  |
| Cardano (ADA)           | `cardano`          | Base address `addr1…`            | Payment and stake keys                                   | `m/1852'/1815'/0'/0/0` |
| Hyperliquid (HYPE)      | `hypercore`        | 20-byte `0x…`                    | Hex                                                      | `m/44'/60'/0'/0/0`     |
| Internet Computer (ICP) | `internetcomputer` | Ledger account ID, 64 hex digits | Hex                                                      | `m/44'/223'/0'/0/0`    |
| Monero (XMR)            | `monero`           | Mainnet `4…`                     | [Spend and view keys](CLI.md#restore-from-keys) + height | `m/44'/128'/0'/0/0`    |
| Near (NEAR)             | `near`             | Implicit, 64 hex digits          | `ed25519:` + Base58 keypair                              | `m/44'/397'/0'`        |
| Solana (SOL)            | `solana`           | Base58 public key                | Base58 keypair (64 bytes) or hex                         | `m/44'/501'/0'/0'`     |
| Starknet (STRK)         | `starknet`         | Contract `0x…`                   | Stark key, hex                                           | `m/44'/9004'/0'/0/0`   |
| Stellar (XLM)           | `stellar`          | StrKey `G…`                      | StrKey `S…` or hex                                       | `m/44'/148'/0'`        |
| Sui (SUI)               | `sui`              | 32-byte `0x…`                    | `suiprivkey1…` or hex                                    | `m/44'/784'/0'/0'/0'`  |
| TON (GRAM)              | `ton`              | Non-bounceable `UQ…`             | Hex                                                      | `m/44'/607'/0'`        |
| TRON (TRX)              | `tron`             | Base58Check `T…`                 | Hex                                                      | `m/44'/195'/0'/0/0`    |
| XRP (XRP)               | `xrp`              | Classic `r…`                     | Hex                                                      | `m/44'/144'/0'/0/0`    |

- **Cardano** requires both `addr_xsk1…` (payment) and `stake_xsk1…` (stake). Phrase recovery derives the stake key at `2/0` under the same account.
- **NEAR** can also use named accounts. Use Fetch Addresses (`f`) on Receive to look for them.
- **[TON](product/onboarding.md#ton-single-chain-phrase-import)** supports V4R2 (default), W5 and Custom. Preserve the wallet ID and contract version. TON Native requires a phrase without a separate mnemonic password.
- **[Starknet](product/onboarding.md#starknet-single-chain-phrase-import)** offers OpenZeppelin (default), Argent, Braavos, OKX and Custom. For both TON and Starknet, a custom address can have limited signing support.
- **[Monero preview](CLI.md#monero-preview)** requires a restore height at or before the first payment. For direct import, both secret keys must be 64 hex digits and form a deterministic pair.

## Feature coverage

The tables describe account support. Providers, available routes and the selected wallet determine which actions work at a given time.

| Feature                                                             | Networks                                                                                                      |
| ------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------- |
| Add Token                                                           | [EVM networks](#evm), Algorand (ASA), Solana (SPL), Starknet (ERC20), TON (Jetton), TRON (TRC20)              |
| Add Token with generic token type                                   | Aptos, Hyperliquid, NEAR, Stellar, Sui, XRP                                                                   |
| Staking balance queries                                             | Aptos, BNB Chain, Celestia, Cosmos, Ethereum, Hyperliquid, Injective, Monad, NEAR, Osmosis, Solana, Sui, TRON |
| [Message signing and verification](CLI.md#sign-and-verify-messages) | [EVM networks](#evm), NEAR, Solana, Stellar, XRP                                                              |

**[Swaps](CLI.md#swaps)** exclude Axelar, Bitcoin BLAKE2b, Bittensor, Celestia, Injective, Internet Computer, Kaspa, Kusama and Monero. Other networks still require an eligible asset pair and a live quote.

### Source references

[Network registry](../core/crates/primitives/src/chain.rs) · [Derivation rules](../core/crates/gem_derivation/src/) · [Key formats](../core/crates/signer/src/private_key/) · [Setup options](../tui/src/app.rs) · [Balance queries](../tui/src/network.rs) · [Provider coverage](FEATURES.md)

[Back to networks](#supported-networks) · [CLI guide](CLI.md) · [README](../README.md)
