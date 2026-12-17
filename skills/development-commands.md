# Development commands

Run these recipes from the repository root.

| Command | Purpose |
|---|---|
| `just install` | Install the Rust toolchain |
| `just deploy` | Build and install the release binary at `~/.local/bin/gw` |
| `just run` | Run the terminal wallet |
| `just build` | Build the terminal wallet |
| `just check` | Check the terminal wallet |
| `just test` | Run terminal wallet tests |
| `just test-core` | Run Core unit tests |
| `just lint` | Lint the terminal wallet |
| `just lint-core` | Lint Core |
| `just format` | Format both Rust workspaces |
| `just sync-docs` | Refresh [public](../docs/_nav.md) and [developer](../docs/development/_nav.md) navigation |
| `just check-docs` | Check shared navigation and documentation links |
| `python3 scripts/check-boundaries.py` | Validate dependency and source boundaries |

See [Core development commands](../core/skills/development-commands.md) for targeted tests and integration features.
