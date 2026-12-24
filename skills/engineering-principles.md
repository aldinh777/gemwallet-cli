# Engineering Principles

Apply to every change. Follow [guidance precedence](../AGENTS.md#using-the-guidance).

## Fix Causes, Not Symptoms

- Verify the defect at producer and consumer. Restore the invariant at its owner, changing types or Core contracts if necessary. Remove redundant downstream guards. Check other entry points, chains, providers and timing.
- When scope, another repository, a provider or shipped clients block the owner fix, describe it and the downstream work it would remove. Label any safe, minimal workaround temporary.
- Diagnose failures against intent. Correct violating code or stale expectations. Never weaken assertions to pass.

## Clean Code Principles

- Keep unrelated improvements separate. Add only license headers and compiler- or tooling-required comments.
- Use full domain terms except external protocol fields, database columns and URLs. Name actions and results (`parse_destination_tag`). Reserve generic verbs like `process` or `handle` for framework or protocol signatures.
- Extend existing components, mappers and fixtures. Preserve loading, error, navigation and cancellation behavior.
- Model states with exhaustive enums or sealed types. Avoid paired flags, optional-plus-flag combinations and strings that conceal missing cases.
- Keep decisions and sequencing visible. Extract cohesive details into named helpers on the owner, even for one caller. Keep types and functions single-purpose. Expose only what callers require.
- Prefer immutable bindings. Limit mutation to the narrowest scope ownership requires. Explain conflicting examples and flag unrelated drift.

## Abstractions Must Earn Their Place

- Before adding types, helpers, services, modules or dependencies, identify why existing owners and family contracts cannot suffice. Abstract only shared domain rules with current consumers or task-required boundaries.
- Keep intrinsic behavior on its type and pure rules in existing mapper or rules modules. Avoid empty companion files, forwarding-only wrappers and layout-only objects.
- Preserve independent concurrency and transaction ordering. Fetch shared values once in the orchestrator. Require a demonstrated race, lifetime or consistency issue for mutable coordination.

## No Over-Defensive Code

Validate external payloads, RPC responses, user input and deserialized values once at the trust boundary. Trust established internal invariants. Avoid catch-all handlers and defaults that hide failures. Name the state justifying each null check, swallowed error, retry, timeout increase or sleep. Fail fast when unsafe. Fail closed on missing, invalid or unsupported security state.

## Tests

- Protect independent business rules, failure boundaries and wire/signing contracts. Temporarily invert changed domain rules, confirm targeted tests fail, then restore. Never mock the defect's owner.
- For deterministic high-impact bugs, write the smallest useful regression test first. Skip trivial, framework, formatting and visual coverage unless requested or already cheap.
- Use focused database checks for simple schema, operator flags and unchanged persistence. Test behavior beyond repeating SQL or mappings.
- Use testkit fixtures, pure rules or injected clients for unit tests. Never start ad hoc HTTP/TCP servers. Gate live compatibility tests.
