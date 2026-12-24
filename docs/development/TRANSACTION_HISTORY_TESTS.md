# Transaction history testing in the TUI

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · [Networks](NETWORKS.md) · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

**8 of 58 networks tested** · 50 untested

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

Monero history comes from the local scan. Ethereum coverage applies to Ethereum mainnet only.

## Untested

### Bitcoin family

- [ ] Bitcoin Cash (BCH) · `bitcoincash`
- [ ] Dash (DASH) · `dash`
- [ ] Dogecoin (DOGE) · `doge`
- [ ] Litecoin (LTC) · `litecoin`

### Kaspa

- [ ] Kaspa (KAS) · `kaspa`

### EVM

These networks currently support manual hash lookup only. Leave them unchecked until address fetching is available and tested.

- [ ] Arbitrum (ETH) · `arbitrum`
- [ ] Arc (USDC) · `arc`
- [ ] Avalanche (AVAX) · `avalanchec`
- [ ] Base (ETH) · `base`
- [ ] Berachain (BERA) · `berachain`
- [ ] BNB Chain (BNB) · `smartchain`
- [ ] Celo (CELO) · `celo`
- [ ] Gnosis Chain (xDai) · `gnosis`
- [ ] HyperEVM (HYPE) · `hyperliquid`
- [ ] Ink (ETH) · `ink`
- [ ] Linea (ETH) · `linea`
- [ ] Manta (ETH) · `manta`
- [ ] Mantle (MNT) · `mantle`
- [ ] Monad (MON) · `monad`
- [ ] opBNB (BNB) · `opbnb`
- [ ] Optimism (ETH) · `optimism`
- [ ] Plasma (XPL) · `plasma`
- [ ] Polygon (POL) · `polygon`
- [ ] Robinhood (ETH) · `robinhood`
- [ ] Sei EVM (SEI) · `seievm`
- [ ] Sonic (S) · `sonic`
- [ ] Stable (USDT0) · `stable`
- [ ] Tempo (USD) · `tempo`
- [ ] Unichain (ETH) · `unichain`
- [ ] X Layer (OKB) · `xlayer`
- [ ] zkSync (ETH) · `zksync`

### Cosmos family

- [ ] Axelar (AXL) · `axelar`
- [ ] Celestia (TIA) · `celestia`
- [ ] Cosmos (ATOM) · `cosmos`
- [ ] Injective (INJ) · `injective`
- [ ] Osmosis (OSMO) · `osmosis`
- [ ] THORChain (RUNE) · `thorchain`

### Substrate

- [ ] Bittensor (TAO) · `bittensor`
- [ ] Kusama (KSM) · `kusama`
- [ ] Polkadot (DOT) · `polkadot`

### Other networks

- [ ] Algorand (ALGO) · `algorand`
- [ ] Aptos (APT) · `aptos`
- [ ] Cardano (ADA) · `cardano`
- [ ] Hyperliquid (HYPE) · `hypercore`
- [ ] Internet Computer (ICP) · `internetcomputer`
- [ ] Starknet (STRK) · `starknet`
- [ ] Stellar (XLM) · `stellar`
- [ ] TON (GRAM) · `ton`
- [ ] TRON (TRX) · `tron`
- [ ] XRP (XRP) · `xrp`
