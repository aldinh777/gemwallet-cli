# Core

Follow the [repository guide](../AGENTS.md) and these Core rules.

## Skills

Default for most Core work: [Project Structure](skills/project-structure.md), [Development Commands](skills/development-commands.md), [Code Style](skills/code-style.md), [Tests](skills/tests.md) and [Defensive Programming](skills/defensive-programming.md). Read Tests before any test edits.

Load by task.

- [Setup](skills/setup.md) · [Common Issues](skills/common-issues.md)
- [Errors and JSON access](skills/error-handling.md) · [Providers, repositories and RPC](skills/architecture.md) · [Localization](skills/localization.md)
- [Swap integrations](skills/swapper-checklist.md) · [New or restructured chains](skills/new-chain-checklist.md)

## Design Docs

Before changing a subsystem, read its contract.

- [Keystore v4, migration, signing and account keys](../docs/development/KEYSTORE.md)
- [Device services, authentication and WebSockets](../docs/development/INTEGRATIONS.md#device-services-in-core)
- [Core features and providers](../docs/development/FEATURES.md)

## Before Coding

- State assumptions about trait bounds, lifetimes, provider contracts and JSON shapes. Compare sibling fiat, price or chain providers before editing multiple providers. Follow [Provider and Mapper](skills/architecture.md#provider-and-mapper).
- Fuzz only external parsers where misdecoding could cost funds or keys (transactions to sign, payment links, WalletConnect payloads, sign messages, addresses, keystores and private keys). Add a `fuzz/` target for each new critical parser. Assert round trips when re-encoding. Run `just fuzz` before merging parser changes. Unit-test forwarding to covered parsers or type-guaranteed checks instead.
- Use single-word settings fields and YAML keys. Environment variables reserve `_` for hierarchy.
- Update `FEATURES.md` only for changed chains, providers or public capabilities. Verify callers and update the [network directory](../docs/CHAINS.md) for visible coverage changes. Keep entries brief. Omit implementation and deployment details. Internal flags, minor config, fixes and refactors alone need no documentation unless requested.

## Task Completion

Use the Core rows in [Quality Checks](../skills/quality-checks.md) and [feature and CI lint guidance](skills/development-commands.md#code-quality).
