# Fork and attribution

<!-- nav:start -->

[Home](../README.md) · [CLI Guide](CLI.md) · [Chains](CHAINS.md) · **About** · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

**Gem Wallet CLI is an independent, modified fork of Gem Wallet.** It is maintained separately and is neither affiliated with nor endorsed by the Gem Wallet team. Upstream support and security assurances do not extend to this fork.

## What changed

Credit for the original wallet and shared Rust Core belongs to the Gem Wallet team and contributors to `gemwalletcom/wallet`. The projects share commit `135cd10da6`. [Terminal development began on 2 December 2026](https://github.com/aldinh777/gemwallet-cli/commit/34240ee529). The comparison below covers changes through 18 December 2026.

| Area              | Upstream                       | This fork                                                                                                                                         |
| ----------------- | ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| Interface         | iOS and Android apps           | [Rust terminal client](../tui/) with [keyboard navigation](CLI.md#navigation-and-shortcuts)                                                       |
| Wallet management | Mobile device workflows        | [Local data directories and encrypted archives](CLI.md#protect-and-restore-your-wallets), [optional Linux keyring access](CLI.md#unlock-and-lock) |
| Network code      | Upstream registry at `6852456` | [Modified Core registry](../core/crates/primitives/src/chain.rs) and [CLI feature coverage](CHAINS.md#feature-coverage)                           |

### Network differences

- **Only in this fork’s registry** — Axelar, Bitcoin BLAKE2b, Bittensor, Internet Computer, Kaspa, Kusama, Monero and Starknet.
- **Only in the upstream registry** — Abstract, Blast, Fantom, Mayachain, Noble, Sei and World. The CLI includes [Sei EVM](CHAINS.md#evm).

This comparison covers source definitions. Mobile releases may enable a different set of networks.

## Licenses and branding

The repository includes the [GNU GPL v3](../LICENSE). The [Core MIT license](../core/LICENSE) carries the notice “Copyright (c) 2023 Gem Wallet”. Preserve applicable notices and review the license terms for the components you distribute, including GPL requirements for modified versions and corresponding source. The software comes without warranty to the extent permitted by applicable law.

Gem Wallet’s terms (`gemwallet.com/terms/`) address names, logos and trademarks separately from code licenses. They require prior written consent for branding or promoting a fork with those marks unless an applicable legal exception permits the use. This notice explains the project’s origin and grants no trademark permission.

## Maintenance

I work on this wallet for my own use. The [network list](CHAINS.md) describes what the current code supports. I make no commitment to maintain a specific integration, review submissions, fix bugs or publish releases on a schedule.

[Contribution notes](../CONTRIBUTING.md) · [Security notes](../SECURITY.md)

[Back to README](../README.md) · [Protect and restore wallets](CLI.md#protect-and-restore-your-wallets)
