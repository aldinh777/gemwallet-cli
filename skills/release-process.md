# Release Process

Use when versioning, tagging, or publishing releases, and when removing or disabling support. Commit, push and PR rules live in [Commits and Pull Requests](commits-and-pull-requests.md).

## Branching

- `main` is the only long-lived branch: a change reaches it directly or through a short-lived PR branch, whichever it needs

## Versioning

- Core workspace packages and release tags use `Major.Minor.Patch`, for example `3.0.0`
- Bump versions with:
  ```bash
  just bump patch
  just bump minor
  just bump major
  just bump 3.1.2
  ```
- `just bump` updates the Core manifest and lockfile, commits the version, creates a signed tag, and pushes both atomically. Keep those version files clean before the bump.

## Removing or Disabling Support

Use when deleting or hiding a chain, asset, provider, endpoint, serialized field, generated enum case, or persisted identifier.

- Inventory persisted and serialized values first. Existing wallets, accounts, transactions, preferences, and old app versions may still need to decode or migrate the value.
- Inspect actual callers in the currently supported shipped release tags; current-source compilation is not compatibility proof. State which current and legacy clients remain supported: expected failure in an intentionally unsupported client is a release decision, not automatically a blocker, but its user-visible behavior must be understood and documented.
- Keep the Core enum and wire value when historical data must stay decodable.
- Add an explicit one-time migration on every platform that persists the affected data, and run that platform's migration tests. A fresh install or permanent runtime filtering on every launch is not evidence that upgrades are safe.
- Keep similarly named but still-supported chains and assets distinct: check raw identifiers, filenames, token metadata, and migration predicates so cleanup cannot cross the boundary.
