# Transaction history testing in the TUI

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

**55 of 58 networks tested** · 3 untested

Check a network after testing [transaction history](TRANSACTIONS.md#receive) directly in the wallet. A check records test coverage only. It does not certify every provider, address type, or manual hash lookup.

## Tested in the wallet

- [x] Bitcoin (BTC) · `bitcoin`
- [x] Bitcoin BLAKE2b (XBT) · `bitcoinblake2b`
- [x] Zcash (ZEC) · `zcash`
- [x] Monero (XMR) · `monero`
- [x] Ethereum (ETH) · `ethereum`
- [x] Solana (SOL) · `solana`
- [x] Near (NEAR) · `near`
- [x] Sui (SUI) · `sui`
- [x] HyperCore (HYPE) · `hypercore`
- [x] HyperEVM (HYPE) · `hyperliquid`
- [x] Avalanche (AVAX) · `avalanchec`
- [x] Monad (MON) · `monad`
- [x] Polygon (POL) · `polygon`
- [x] BNB Chain (BNB) · `smartchain`
- [x] Arbitrum (ETH) · `arbitrum`
- [x] Optimism (ETH) · `optimism`
- [x] Robinhood (ETH) · `robinhood`
- [x] Base (ETH) · `base`
- [x] Starknet (STRK) · `starknet`
- [x] XRP (XRP) · `xrp`
- [x] Stellar (XLM) · `stellar`
- [x] Kaspa (KAS) · `kaspa`
- [x] TON (GRAM) · `ton`
- [x] Internet Computer (ICP) · `internetcomputer`
- [x] Bittensor (TAO) · `bittensor`
- [x] Cardano (ADA) · `cardano`
- [x] Polkadot (DOT) · `polkadot`
- [x] Injective (INJ) · `injective`
- [x] Dogecoin (DOGE) · `doge`
- [x] X Layer (OKB) · `xlayer`
- [x] TRON (TRX) · `tron`
- [x] Bitcoin Cash (BCH) · `bitcoincash`
- [x] Litecoin (LTC) · `litecoin`
- [x] Berachain (BERA) · `berachain`
- [x] Linea (ETH) · `linea`
- [x] zkSync (ETH) · `zksync`
- [x] Ink (ETH) · `ink`
- [x] Unichain (ETH) · `unichain`
- [x] Manta (ETH) · `manta`
- [x] Mantle (MNT) · `mantle`
- [x] Celestia (TIA) · `celestia`
- [x] Cosmos (ATOM) · `cosmos`
- [x] Sonic (S) · `sonic`
- [x] Sei EVM (SEI) · `seievm`
- [x] Aptos (APT) · `aptos`
- [x] Kusama (KSM) · `kusama`
- [x] Plasma (XPL) · `plasma`
- [x] Axelar (AXL) · `axelar`
- [x] Dash (DASH) · `dash`
- [x] Arc (USDC) · `arc`
- [x] Celo (CELO) · `celo`
- [x] Osmosis (OSMO) · `osmosis`
- [x] Gnosis Chain (xDai) · `gnosis`
- [x] opBNB (BNB) · `opbnb`
- [x] Stable (USDT0) · `stable`

Monero history comes from the local scan. Ethereum coverage applies to Ethereum mainnet only. HyperEVM, X Layer, TRON and Plasma passed both native and token history checks, including SPYx on X Layer and USDT on TRON and Plasma. Arc passed with native USDC and EURC tokens. Celo and Gnosis passed with their native coins and USDT tokens.

## Untested

### EVM

Tempo supports native coin history by hash only. Token Fetch can query recent transfer logs when the selected RPC supports them. The checklist tracks native coverage.

- [ ] Tempo (USD) · `tempo`

### Cosmos family

- [ ] THORChain (RUNE) · `thorchain`

### Other networks

- [ ] Algorand (ALGO) · `algorand`
