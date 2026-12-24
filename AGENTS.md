# AGENTS.md

## Using the Guidance

The user defines scope and authorization. Platform guides specialize shared rules. Current contracts govern design. Check examples, memory and external skills against contracts and source. Resolve conflicts there and flag stale rules. Ask only about unresolved product or security decisions.

Always read [Task Workflow](skills/task-workflow.md), [Cross-Platform Awareness](skills/cross-platform-awareness.md) and [Engineering Principles](skills/engineering-principles.md).

## Token Efficiency

- Work solo unless the user requests delegation. Assign independent, narrow tasks with concise results.
- Search selectively. Read relevant sections once. After compaction recover scope, decisions, changes and checks from the checkpoint and diff.
- Script predictable edits and inspect exceptions. Filter output to failures and summaries. Log only non-sensitive data, even temporarily.
- Run focused checks during edits and all applicable [Quality Checks](skills/quality-checks.md) once at completion. Repeat affected checks after fixes. Keep updates brief.

## Skills

Load as needed.

- [Project layout](skills/project-overview.md) · [Development commands](skills/development-commands.md) · [Core guide](core/AGENTS.md) (required before Core edits)
- [Localization](skills/localization.md) · [Translation review](.agents/skills/translation-review/SKILL.md)
- [Code review](skills/code-review.md) · [Commits and pull requests](skills/commits-and-pull-requests.md) · [Release process](skills/release-process.md)
- [Chain lifecycle and RPC changes](.agents/skills/chain-lifecycle/SKILL.md) · [Guidance refresh](.agents/skills/guidance-refresh/SKILL.md)

## Design Docs

Read the relevant contract before editing. Start with the [architecture index](docs/development/ARCHITECTURE.md#find-the-relevant-contract-and-example) or [product pages](docs/development/README.md).

- [CLI](docs/CLI.md) · [Network coverage](docs/CHAINS.md) · [Performance](docs/development/PERFORMANCE.md)
- [Deep links](docs/development/INTEGRATIONS.md#recipient-input-and-deep-links) · [Device](docs/development/INTEGRATIONS.md#device-services-in-core) · [WalletConnect Pay](docs/development/INTEGRATIONS.md#walletconnect-pay-in-core) · [Dynode](docs/development/DYNODE.md)

## Security

Treat wallet-critical work as high risk. Read [Security](skills/security.md) before changing keys, import/export, signing, transactions, addresses, chain selection, asset IDs, amount conversion, external payloads, authentication, secure storage or cryptography. Include Core encoding and generated models. Apply the [review checklist](skills/security.md#review-checklist) before finishing.

Never log, print, persist, snapshot or expose secrets outside explicitly required, approved secure flows. Use existing secure storage and authentication. Keep amounts, addresses, chain IDs, signatures, simulation data and confirmation flows explicit and verifiable.
