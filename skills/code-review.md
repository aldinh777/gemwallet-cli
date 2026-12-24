# Code Review

Use the native review format and [Task Workflow](task-workflow.md). Review only unless fixes are requested.

## Setup and Scope

1. Identify the PR explicitly in detached checkouts. Refresh evidence when the head moves or mark it stale. Claim only completed coverage.
2. Inspect the diff, changed files, callers, exports, configuration and documented examples.
3. Preserve the original feature contract across rounds. Recheck the complete patch for omissions and regressions. For authorized fixes, restore invariants at all affected sites and rerun required checks before closing.

## Correctness and Consistency

- Derive expected behavior from the task, current contracts, and callers. For non-trivial changes, challenge assumptions with reachable counterexamples: empty or malformed inputs, unsupported assets, repeated operations, partial failure, a wallet switch during an async request, a superseded quote, or cancellation before persistence.
- Trace decoding, transaction construction, signing, app consumption and runtime loading. Verify producer fixes and explicitly temporary workarounds.
- Apply [Cross-Platform Awareness](cross-platform-awareness.md) for Core APIs, terminal callers and persisted formats. Generated outputs must trace to source inputs. Check stale callers, missing migrations or localization keys, and feature-flag behavior.
- Check numeric input and output under comma-decimal locales and non-Latin digits such as `٥٠`, following the [number-parsing contract](../docs/development/ARCHITECTURE.md#number-parsing-human-input-vs-machine-strings).
- Tests may share the implementation's assumptions. Reproduce useful checks and probe missed scenarios; confirm tests fail when the protected rule is inverted. Preserve error context and fail closed when safe continuation is impossible.
- Verify compatibility against Rust APIs, saved state, backups and configuration, separately from upstream compatibility. Support changing protocol/provider/fee/release claims with authoritative sources and a revision, block, tag, or observation time. Limited live samples are indicative; corroborate transport/TLS/rate-limit failures before attributing them to product or protocol behavior.

## Design and Style

Check new abstractions and public symbols against [Engineering Principles](engineering-principles.md), platform conventions and current consumers.

## Security

Apply [Security](security.md) to the changed paths:

- Challenge external values from RPCs, dapps, deep links, files, URLs, and clipboard content at trust boundaries.
- Check isolation between chains, wallets, accounts, dapps, sessions, and cached responses.
- Ensure fallback, retry, cache, and recovery paths reject stale, attacker-controlled, or unverifiable security state.
- Trace injection risks where strings become commands, SQL, URLs, HTML/Markdown, JavaScript bridge messages, or protocol payloads.
- For signing, secure storage, transaction construction, or other wallet-critical boundaries, include a compact matrix of normal, boundary, and hostile scenarios, expected behavior, and covering tests. Record uncovered cases as verification gaps.

## Reporting

Report findings by severity with file and line references. Each correctness/security finding needs a reachable failing scenario, expected versus actual behavior, impact, and the smallest reasonable fix. Trace callers and guards, compare with the base revision, and distinguish reproduction from code inspection.

For explicit repository-contract violations, cite the rule and concrete mismatch; rate by demonstrated impact. Style preferences, speculation, duplication, or missing tests alone are not correctness findings. Optional cleanup belongs in the author's cleanup rounds.

Separate verification gaps (uncovered scenarios, missing regression coverage, skipped checks) from pre-existing bugs verified against the base. Report exact commands run, skipped, or blocked. If no findings remain, say so and disclose residual risks or gaps.

Use native severity labels when available; otherwise:

- Critical: security compromise, wallet-critical correctness, data loss, signing or transaction integrity failures
- High: likely user-facing regressions, parity breaks, broken builds, missing migrations, invalid bindings
- Medium: edge-case correctness bugs or incorrect error handling
- Low: minor correctness bugs with limited impact
