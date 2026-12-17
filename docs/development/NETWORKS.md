# New blockchain requirements

<!-- nav:start -->

[Home](../../README.md) · [Development](README.md) · [Architecture](ARCHITECTURE.md) · [Features](FEATURES.md) · [Keystore](KEYSTORE.md) · [Performance](PERFORMANCE.md)

[Setup](SETUP.md) · [Portfolio](PORTFOLIO.md) · [Transactions](TRANSACTIONS.md) · [Settings](SETTINGS.md) · **Networks** · [Integrations](INTEGRATIONS.md) · [Dynode](DYNODE.md)
<!-- nav:end -->

I prioritize networks I use. These criteria guide integration work and carry no promise that a network will be added or maintained. See the [contribution notes](../../CONTRIBUTING.md).

## Hard requirements

- **Live mainnet:** A working production network with documented finality and no unresolved critical security issues.
- **Network security:** A documented consensus and trust model, with public evidence of how control is distributed and who can halt, censor, or reorganize the chain. Disclose dependencies on other networks.
- **Audited security:** Public independent audits covering deployed consensus and wallet-critical cryptography, with remediation records. Key generation, derivation, and signing must have documented specifications and test vectors; algorithm standardization alone is insufficient.
- **Self-custody:** Local signing and reproducible backup recovery without exposing secrets or depending on a proprietary service.
- **Open infrastructure:** Public node and SDK source under compatible licenses, documented RPCs, an explorer, and reliable balances, transaction history, and final status.
- **Integration support:** Compatibility with Core and the CLI, plus a maintained test environment and a responsive technical/security contact.

## Review factors

- **Adoption:** Consider the need for the chain in this wallet, sustained activity and available liquidity.
- **Decentralization:** Concentration of hash power, stake, or other consensus authority, as applicable; admin keys, upgrade authority, and sequencer control.
- **Reliability:** Mainnet operating history, outages, incident response, and independent RPC providers or practical self-hosting.
- **Maintenance cost:** Release quality, custom cryptography, runtime performance, dependencies, and long-term support commitments.

Include evidence for each requirement and review factor, plus requested capabilities and known gaps. See [Core Features and Providers](FEATURES.md#core-features-and-providers) for current coverage.
