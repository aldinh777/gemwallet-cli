# Supported networks

<!-- nav:start -->

[Home](../README.md) · [CLI Guide](CLI.md) · **Chains** · [FAQ](FAQ.md) · [About](FORK.md) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

**58 networks.** Search by name or ticker. Verify the network and full address before saving or sending.

[Imports](#import-formats) · [Bitcoin](#bitcoin-family) · [EVM](#evm) · [Cosmos](#cosmos-family) · [Substrate](#substrate) · [Other](#other-networks) · [Features](#feature-coverage)

## Import formats

| Input                               | Import                                                                                                                                                                                                                                 |
| ----------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| BIP-39 (12, 15, 18, 21 or 24 words) | [Multichain](CLI.md#import-a-wallet) for defaults or [Singlechain](CLI.md#single-chain-recovery) for custom paths                                                                                                                      |
| Native phrase                       | Singlechain · **Phrase Type** · [Algorand](development/SETUP.md#algorand-single-chain-phrase-import) 25 words, [TON](development/SETUP.md#ton-single-chain-phrase-import) 24, [Monero](CLI.md#monero-preview) Polyseed 16 or Legacy 25 |
| Key or pair                         | [Import Singlechain Private Key](CLI.md#private-key-import) on all 58 networks                                                                                                                                                         |
| Public address                      | [Watch](CLI.md#watch-a-public-address) except Monero, which requires scanning keys                                                                                                                                                     |
| `.gwb`                              | [Restore wallets and settings](CLI.md#protect-and-restore-your-wallets)                                                                                                                                                                |

Match the original phrase type, passphrase and path. TON Native and BIP-39 can both have 24 words. [Create Wallet](CLI.md#create-a-wallet) supports the same formats.

**ID** is the wallet’s network identifier. Paths show Singlechain BIP-39 defaults. `'` marks hardened steps. **Hex** means 32 bytes (64 digits).

## Bitcoin family

Select the network before importing [compressed mainnet WIF](development/PORTFOLIO.md#cli-private-key-import). Prefixes overlap.

| Network               | ID               | Address                 | Default path        |
| --------------------- | ---------------- | ----------------------- | ------------------- |
| Bitcoin (BTC)         | `bitcoin`        | `bc1q…` by default      | `m/84'/0'/0'/0/0`   |
| Bitcoin BLAKE2b (XBT) | `bitcoinblake2b` | `bc1q…` by default      | `m/84'/0'/0'/0/0`   |
| Bitcoin Cash (BCH)    | `bitcoincash`    | CashAddr `q…`           | `m/44'/145'/0'/0/0` |
| Dash (DASH)           | `dash`           | P2PKH `X…`              | `m/44'/5'/0'/0/0`   |
| Dogecoin (DOGE)       | `doge`           | P2PKH `D…`              | `m/44'/3'/0'/0/0`   |
| Litecoin (LTC)        | `litecoin`       | Native SegWit `ltc1q…`  | `m/84'/2'/0'/0/0`   |
| Zcash (ZEC)           | `zcash`          | Transparent P2PKH `t1…` | `m/44'/133'/0'/0/0` |

### Bitcoin and Bitcoin BLAKE2b

| Address type            | Script      | Prefix  | First receive path |
| ----------------------- | ----------- | ------- | ------------------ |
| Native SegWit (default) | P2WPKH      | `bc1q…` | `m/84'/0'/0'/0/0`  |
| Legacy                  | P2PKH       | `1…`    | `m/44'/0'/0'/0/0`  |
| Legacy-SegWit (nested)  | P2SH-P2WPKH | `3…`    | `m/49'/0'/0'/0/0`  |
| Taproot                 | P2TR        | `bc1p…` | `m/86'/0'/0'/0/0`  |

WIF restores all four forms for **one key**. Other indices require their keys or [phrase recovery](CLI.md#single-chain-recovery).

## EVM

All 27 use `m/44'/60'/0'/0/0`, secp256k1 hex keys and 20-byte `0x…` addresses. Same key, same address, separate balances. Verify the numeric chain ID.

Native coins use 18 decimals. Token standard is ERC20 except on BNB Chain and opBNB (BEP20) and Tempo (TIP20). **Tempo has no native coin.** The default token is USDT0 (6 decimals).

| Network             | ID            | Chain ID |
| ------------------- | ------------- | -------: |
| Arbitrum (ETH)      | `arbitrum`    |    42161 |
| Arc (USDC)          | `arc`         |     5042 |
| Avalanche (AVAX)    | `avalanchec`  |    43114 |
| Base (ETH)          | `base`        |     8453 |
| Berachain (BERA)    | `berachain`   |    80094 |
| BNB Chain (BNB)     | `smartchain`  |       56 |
| Celo (CELO)         | `celo`        |    42220 |
| Ethereum (ETH)      | `ethereum`    |        1 |
| Gnosis Chain (xDai) | `gnosis`      |      100 |
| HyperEVM (HYPE)     | `hyperliquid` |      999 |
| Ink (ETH)           | `ink`         |    57073 |
| Linea (ETH)         | `linea`       |    59144 |
| Manta (ETH)         | `manta`       |      169 |
| Mantle (MNT)        | `mantle`      |     5000 |
| Monad (MON)         | `monad`       |      143 |
| opBNB (BNB)         | `opbnb`       |      204 |
| Optimism (ETH)      | `optimism`    |       10 |
| Plasma (XPL)        | `plasma`      |     9745 |
| Polygon (POL)       | `polygon`     |      137 |
| Robinhood (ETH)     | `robinhood`   |     4663 |
| Sei EVM (SEI)       | `seievm`      |     1329 |
| Sonic (S)           | `sonic`       |      146 |
| Stable (USDT0)      | `stable`      |      988 |
| Tempo (USDT0)       | `tempo`       |     4217 |
| Unichain (ETH)      | `unichain`    |      130 |
| X Layer (OKB)       | `xlayer`      |      196 |
| zkSync (ETH)        | `zksync`      |      324 |

HyperEVM and [Hyperliquid trading](#other-networks) both use HYPE. Select the funded account.

## Cosmos family

Bech32 addresses · secp256k1 hex keys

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

Multichain uses Sr25519 root (empty path). [Singlechain](CLI.md#single-chain-recovery) supports both schemes on Polkadot and Kusama. Kusama Ed25519 defaults to `m/44'/434'/0'/0'/0'`. Import Ed25519 by hex key. Sr25519 requires a phrase.

## Other networks

| Network                 | ID                 | Address                   | Private key                                              | Default path           |
| ----------------------- | ------------------ | ------------------------- | -------------------------------------------------------- | ---------------------- |
| Algorand (ALGO)         | `algorand`         | 58-char Base32            | Hex                                                      | `m/44'/283'/0'/0'/0'`  |
| Aptos (APT)             | `aptos`            | 32-byte `0x…`             | Hex, optional `ed25519-priv-` prefix                     | `m/44'/637'/0'/0'/0'`  |
| Cardano (ADA)           | `cardano`          | Base address `addr1…`     | Payment + stake                                          | `m/1852'/1815'/0'/0/0` |
| Hyperliquid (HYPE)      | `hypercore`        | 20-byte `0x…`             | Hex                                                      | `m/44'/60'/0'/0/0`     |
| Internet Computer (ICP) | `internetcomputer` | Ledger ID (64 hex digits) | Hex                                                      | `m/44'/223'/0'/0/0`    |
| Kaspa (KAS)             | `kaspa`            | `kaspa:q…` (x-only key)   | Hex                                                      | `m/44'/111111'/0'/0/0` |
| Monero (XMR)            | `monero`           | Mainnet `4…`              | [Spend and view keys](CLI.md#restore-from-keys) + height | `m/44'/128'/0'/0/0`    |
| NEAR (NEAR)             | `near`             | Implicit (64 hex digits)  | `ed25519:` + Base58 keypair                              | `m/44'/397'/0'`        |
| Solana (SOL)            | `solana`           | Base58 public key         | Base58 keypair (64 bytes) or hex                         | `m/44'/501'/0'/0'`     |
| Starknet (STRK)         | `starknet`         | Contract `0x…`            | Stark key, hex                                           | `m/44'/9004'/0'/0/0`   |
| Stellar (XLM)           | `stellar`          | StrKey `G…`               | StrKey `S…` or hex                                       | `m/44'/148'/0'`        |
| Sui (SUI)               | `sui`              | 32-byte `0x…`             | `suiprivkey1…` or hex                                    | `m/44'/784'/0'/0'/0'`  |
| TON (GRAM)              | `ton`              | Non-bounceable `UQ…`      | Hex                                                      | `m/44'/607'/0'`        |
| TRON (TRX)              | `tron`             | Base58Check `T…`          | Hex                                                      | `m/44'/195'/0'/0/0`    |
| XRP (XRP)               | `xrp`              | Classic `r…`              | Hex                                                      | `m/44'/144'/0'/0/0`    |

- **Cardano** — import both `addr_xsk1…` (payment) and `stake_xsk1…` (stake). Phrases derive stake at `2/0` in the same account.
- **Monero** — restore at or before first payment. Key import requires a deterministic pair, 64 hex digits each.
- **NEAR** — press `f` on Receive to find named accounts.
- **[TON](development/SETUP.md#ton-single-chain-phrase-import)** — preserve wallet ID and contract version. V4R2 (default) and W5 deploy on [Receive](development/TRANSACTIONS.md#receive) or first send. Use TON Native only for phrases without a separate mnemonic password.
- **[Starknet](development/SETUP.md#starknet-single-chain-phrase-import)** — OpenZeppelin (default), Argent, Braavos or OKX. Custom addresses on TON and Starknet may limit signing.

## Feature coverage

| Feature                                                            | Networks                                                                                                                                                                                        |
| ------------------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Execute Contract](development/TRANSACTIONS.md#execute-contract)   | [EVM networks](#evm), TRON, NEAR, Starknet, Cosmos Hub, Osmosis, Injective, Axelar, Aptos, Sui, TON, Solana, Algorand, Internet Computer, Stellar (Soroban), Cardano (restricted Plutus spends) |
| [Execute](development/TRANSACTIONS.md#execution-on-other-networks) | XRP and Stellar trustlines, Polkadot and Kusama Asset Hub runtime calls including Revive, Bittensor runtime calls                                                                               |
| Add Token                                                          | [EVM networks](#evm), Algorand (ASA), Solana (SPL), Starknet (ERC20), TON (Jetton), TRON (TRC20)                                                                                                |
| Add Token (generic)                                                | Aptos, Hyperliquid, NEAR, Stellar, Sui, XRP                                                                                                                                                     |
| Staking balances                                                   | Aptos, BNB Chain, Celestia, Cosmos, Ethereum, Hyperliquid, Injective, Monad, NEAR, Osmosis, Solana, Sui, TRON                                                                                   |
| [Sign and verify](CLI.md#sign-and-verify-messages)                 | [EVM networks](#evm), NEAR, Solana, Stellar, XRP                                                                                                                                                |

[Swaps](CLI.md#swaps) require an eligible pair and live quote. Unavailable on Axelar, Bitcoin BLAKE2b, Bittensor, Celestia, Injective, Internet Computer, Kaspa, Kusama and Monero.

[Provider coverage](development/FEATURES.md) · [Back to top](#supported-networks)
