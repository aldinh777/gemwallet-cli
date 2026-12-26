# Fork and attribution

<!-- nav:start -->

[Home](../README.md) · [CLI Guide](CLI.md) · [Chains](CHAINS.md) · [FAQ](FAQ.md) · **About** · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md)
<!-- nav:end -->

**Gem Wallet CLI is an independent fork.** Gem Wallet has no affiliation with this fork and provides no endorsement, support or security assurances for it.

## What changed

Credit for the original wallet and Rust Core goes to the Gem Wallet team and `gemwalletcom/wallet` contributors. Shared commit `135cd10da6` predates [terminal development](https://github.com/aldinh777/gemwallet-cli/commit/34240ee529) on 2 December 2026. Comparison through 18 December 2026.

| Area              | Upstream                       | This fork                                                                                                                                                           |
| ----------------- | ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Interface         | iOS and Android apps           | [Rust terminal client](../tui/) with [keyboard navigation](CLI.md#navigation-and-shortcuts)                                                                         |
| Wallet management | Mobile device workflows        | [Local data directories and encrypted archives](CLI.md#protect-and-restore-your-wallets), [optional remembered access on Linux and Windows](CLI.md#unlock-and-lock) |
| Network code      | Upstream registry at `6852456` | [Modified Core registry](../core/crates/primitives/src/chain.rs) and [CLI feature coverage](CHAINS.md#feature-coverage)                                             |

### Network differences

- **Only in this fork’s registry** — Axelar, Bitcoin BLAKE2b, Bittensor, Internet Computer, Kaspa, Kusama, Monero and Starknet.
- **Only in the upstream registry** — Abstract, Blast, Fantom, Mayachain, Noble, Sei and World. The CLI includes [Sei EVM](CHAINS.md#evm).

Mobile releases may differ from these registries.

## Licenses and branding

Preserve applicable notices, including “Copyright (c) 2023 Gem Wallet” in [Core’s MIT license](../core/LICENSE). Check [GPL v3](../LICENSE) obligations for modified versions and corresponding source before distribution. No warranty to the extent permitted by law.

Under Gem Wallet’s terms (`gemwallet.com/terms/`), branding or promoting a fork with its names, logos or trademarks requires prior written consent unless a legal exception applies. This notice grants no trademark rights.

## Maintenance

I maintain this fork for personal use. [Network support](CHAINS.md) may change. No guarantees on reviews, fixes or releases.
