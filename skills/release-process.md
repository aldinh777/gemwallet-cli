# Release Process

Use when versioning, tagging, or publishing releases, and when removing or disabling support. Commit, push and PR rules live in [Commits and Pull Requests](commits-and-pull-requests.md).

## Branching

- `main` is the only long-lived branch: a change reaches it directly or through a short-lived PR branch, whichever it needs

## Local CLI installation

`just deploy` builds `gw` from [tui/Cargo.toml](../tui/Cargo.toml) and installs it under `~/.local/bin/`. It does not publish a release. The CLI package version is independent of the Core workspace.

## Versioning

- Core workspace packages and release tags use `Major.Minor.Patch`, for example `3.0.0`
- The [Core bump script](../scripts/bump.sh) publishes a commit and tag. Use it only when publication is authorized. Accepted arguments include
  ```bash
  just bump patch
  just bump minor
  just bump major
  just bump 3.1.2
  ```
- `just bump` updates the Core manifest and lockfile, commits the version, creates a signed tag, and pushes both atomically. Keep those version files clean before the bump. The [tag workflow](../.github/workflows/release_on_tag.yml) creates a GitHub prerelease with generated notes. It has no step to build or attach `gw`.

## Removing or Disabling Support

Use when deleting or hiding a chain, asset, provider, endpoint, serialized field, generated enum case, or persisted identifier.

- Inventory persisted and serialized values first. Existing wallets, accounts, transactions, preferences, and older CLI data directories and archives may still need to decode or migrate the value.
- Check old state and archive fixtures against the current reader. Document the visible effect on existing accounts and identifiers.
- Keep the Core enum and wire value when historical data must stay decodable.
- Add an explicit one-time migration where the affected data is persisted, and run the migration tests. A fresh install or permanent runtime filtering on every launch is not evidence that upgrades are safe.
- Keep similarly named but still-supported chains and assets distinct: check raw identifiers, filenames, token metadata, and migration predicates so cleanup cannot cross the boundary.
