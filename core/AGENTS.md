# AGENTS.md

Guidance for AI assistants (Claude Code, Gemini, Codex, etc.) collaborating on this repository.

## Skills

Read this file first, then load the relevant skills for your current task. `project-structure.md`, `development-commands.md`, `code-style.md`, `tests.md`, and `defensive-programming.md` are the default set for most Core work. Load `setup.md` for environment or bootstrap work, `error-handling.md` when touching error surfaces or JSON access, `architecture.md` when changing provider and repository patterns, `common-issues.md` when debugging tricky failures, `swapper-checklist.md` only for swapper integrations, `new-chain-checklist.md` when adding or restructuring a chain.

- [Project Structure](skills/project-structure.md) — Repo layout, crates, and tech stack
- [Setup](skills/setup.md) — Toolchain and optional local build cache
- [Development Commands](skills/development-commands.md) — Build, test, lint, and format
- [Code Style](skills/code-style.md) — Formatting, naming, imports, code organization
- [Error Handling](skills/error-handling.md) — Error types, propagation, JSON access
- [Architecture](skills/architecture.md) — Provider, mapper, and RPC patterns
- [Tests](skills/tests.md) — Test conventions, mocks, integration tests
- [Defensive Programming](skills/defensive-programming.md) — Safety rules and exhaustive patterns
- [Common Issues](skills/common-issues.md) — Known anti-patterns and their fixes
- [Swapper Checklist](skills/swapper-checklist.md) — Integration checklist for swapper providers
- [Localization](skills/localization.md) — Core Fluent messages and typed accessors
- [New Chain Checklist](skills/new-chain-checklist.md) — Boundary rule, factory dispatch, and steps for adding a chain

## Design Docs

Subsystem references live in [docs/](../docs). Read the relevant one before changing that area:

- [Gem Keystore v4](../docs/development/KEYSTORE.md) — keystore file format, v3 migration, account public keys, and the keystore-internal signing / device-auth contract (keystore-backed signing keeps key handling local)
- [Device](../docs/development/INTEGRATIONS.md#device-services-in-core) — Ed25519 request signing, device registration and subscriptions, the WebSocket stream, and wallet authentication
- [Core Features and Providers](../docs/development/FEATURES.md) — provider usage and the boundary between Core services and terminal actions

## Before Coding

- Follow [Code Style § Imports](skills/code-style.md#imports)
- State assumptions explicitly. Trait bounds, lifetimes, provider trait contracts, and JSON shape assumptions are invisible — call them out so a reviewer can spot the wrong one
- Ground changes in the owner, callers, and relevant example using [Task Workflow](../skills/task-workflow.md#2-ground-the-change-before-editing)
- When working with multiple providers, follow [Provider and Mapper](skills/architecture.md#provider-and-mapper) and compare sibling implementations before editing. Use fiat providers, price providers, and chain providers as the structural references.
- Resolve conflicting patterns with the shared [Engineering Principles](../skills/engineering-principles.md#clean-code-principles)
- Fuzz only the critical parsers, where a wrong decode of outside input can lose funds or keys: transactions to sign, payment links, WalletConnect payloads, sign messages, addresses, keystore files and private keys. A new parser of that kind gets a target in `fuzz/`, and a change to one runs `just fuzz` before merge. Code that only passes input to a parser that already has a target, or checks something its types already guarantee, gets unit tests instead. A target that decodes and re-encodes asserts the round trip, so a wrong decode fails as loudly as a panic
- Use single-word names for Core settings fields and YAML keys; `_` is reserved for separating the settings hierarchy in environment variables
- Keep `docs/development/FEATURES.md` (repo root) focused on supported chains, providers, and public capabilities. Update it only when that coverage changes. Small config changes, internal flags, bug fixes, and refactors do not need documentation unless the user asks. Keep required updates brief; do not add implementation or deployment walkthroughs. Verify changed capabilities against their current callers and update [the network directory](../docs/CHAINS.md) when user-visible coverage changes

## Task Completion

Follow [Task Workflow](../skills/task-workflow.md#4-verify-the-actual-result) and the Core rows in [Quality Checks](../skills/quality-checks.md); Cargo feature and CI lint details live in [Development Commands](skills/development-commands.md#code-quality). Apply [Cross-Platform Awareness](../skills/cross-platform-awareness.md) for changes consumed by the TUI. Read [Tests](skills/tests.md) before writing or changing any test.
