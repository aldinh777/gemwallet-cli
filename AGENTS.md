# AGENTS.md

Guidance for Coding Agents (Claude Code, Codex, etc.) collaborating in this TUI-first Rust project. This file is the routing layer plus the non-negotiable rules. Everything else lives in a skill or a design doc; load only what the task needs.

## Using the Guidance

The user's task defines scope and authorization. Shared rules apply to both agents; platform guides specialize them, not silently contradict them. Current subsystem contracts govern design; nearby code provides examples, not permission to copy a known violation. Agent memory and external skills are advisory and must be checked against these sources. When guidance disagrees, resolve it from the current contract and source, fix the stale rule, and ask only if a product or security decision remains unresolved.

## Token Efficiency

- Work solo unless the user explicitly requests delegation.
- Use targeted searches and read relevant sections once. Reuse existing context while it remains current.
- Script repetitive edits when the transformation is predictable. Inspect the result for exceptions.
- Filter verbose output to failures and summaries. Use temporary logs only for non-sensitive output.
- Run focused checks while editing and the full required checks once at completion. Repeat affected checks after fixes. Keep all wallet security and correctness checks.
- Keep updates and handoffs concise. Include material risks and verification gaps.

## Skills

`task-workflow.md`, `cross-platform-awareness.md`, and `engineering-principles.md` apply to every task. The rest are load-on-demand; the one-line description tells you when.

- [Task Workflow](skills/task-workflow.md) — Scope, investigation, implementation order, verification, cleanup and handoff
- [Cross-Platform Awareness](skills/cross-platform-awareness.md) — Contracts between Core, the wallet session and both interfaces
- [Engineering Principles](skills/engineering-principles.md) — Ownership, reuse, minimal abstractions, and test intent
- [Project Overview](skills/project-overview.md) — Repo layout, layer architecture, and ownership boundaries
- [Development Commands](skills/development-commands.md) — Terminal builds, tests, local installation and documentation commands
- [Quality Checks](skills/quality-checks.md) — Iteration and closing check matrices per change type
- [Localization](skills/localization.md) — Shared Fluent catalogs and Core message formatting
- [Translation Review](.agents/skills/translation-review/SKILL.md) — Translation accuracy, regional usage and UI fit
- [Code Review](skills/code-review.md) — Review checklist for correctness, conventions, parity, and adversarial security hardening
- [Security](skills/security.md) — Wallet-critical security rules for key material, signing, auth, and transaction handling
- [Commits and Pull Requests](skills/commits-and-pull-requests.md) — Commit messages, PR titles and bodies, and which publish actions a request covers
- [Release Process](skills/release-process.md) — Core version tags, local CLI installation and compatibility
- [Chain Lifecycle](.agents/skills/chain-lifecycle/SKILL.md) — Preflight, Core/TUI touchpoints, RPC updates, and verification order for adding, updating, or removing chains
- [Guidance Refresh](.agents/skills/guidance-refresh/SKILL.md) — How lessons become shared guidance, budgets, skill format, and the local sweep each teammate runs

## Platform Guides

Read the relevant guide before editing code in that area:

- [Core](core/AGENTS.md) — Rust crates, service contracts, clippy, and defensive programming

## Design Docs

Subsystem references live in [docs/](docs). Read the relevant one before changing that area:

- [CLI guide](docs/CLI.md) and [network directory](docs/CHAINS.md) — terminal usage, account formats and feature coverage
- [Developer guide](docs/development/README.md) — CLI screens, actions and failure handling
- [Architecture](docs/development/ARCHITECTURE.md) — Core, wallet session, terminal and browser ownership
- [Performance](docs/development/PERFORMANCE.md) — terminal responsiveness and measurement
- [Deep links](docs/development/INTEGRATIONS.md#recipient-input-and-deep-links) — recipient input in Contacts and Core URL routing
- [Dynode](docs/development/DYNODE.md) — optional RPC proxy usage and configuration
- [Device](docs/development/INTEGRATIONS.md#device-services-in-core) — optional Core device service and WebSocket protocol
- [WalletConnect Pay](docs/development/INTEGRATIONS.md#walletconnect-pay-in-core) — Core merchant payment protocol, separate from CLI transfers

Core-owned subsystems (keystore, device and wallet authentication, WebSockets, provider coverage) are listed in [core/AGENTS.md](core/AGENTS.md).

## Security

This is a crypto wallet. Treat security-sensitive changes as high risk by default.

- Read [skills/security.md](skills/security.md) before changing key management, wallet import/export, seed phrases, signing, transaction construction, auth, secure storage, or cryptographic flows
- Never log, print, persist, snapshot, or expose secret material unless the feature explicitly requires secure handling and existing patterns already support it
- Preserve transaction integrity: amounts, addresses, chain IDs, signatures, simulation data, and confirmation flows must stay explicit and verifiable
- Prefer existing secure-storage and auth layers over inventing new persistence or authentication paths

## Task Completion

Follow [Task Workflow](skills/task-workflow.md#3-run-a-tight-implementation-loop) for cleanup, verification and handoff. [Quality Checks](skills/quality-checks.md) defines the required commands. Review wallet-critical changes with [Security](skills/security.md#review-checklist).
