# Contributing to Gem Wallet CLI

I maintain this [personal fork](docs/FORK.md#maintenance) for the chains I use. GitHub Issues is disabled. If you choose to submit a change, I can’t promise a response, review or merge.

Keep vulnerabilities and wallet data out of public submissions. See the [security notes](SECURITY.md).

## Pull requests

1. Create a branch from this fork’s `main`. The [terminal interface](tui/) and [shared Rust code](core/) have separate responsibilities. See the [architecture guide](docs/ARCHITECTURE.md).
2. Keep changes focused. For a new network, include the evidence listed in the [blockchain requirements](docs/BLOCKCHAIN_REQUIREMENTS.md).
3. Run the relevant [quality checks](skills/quality-checks.md) and summarize the results. See [development commands](skills/development-commands.md) for local setup.
4. Open a pull request against **aldinh777/gemwallet-cli → main**. Check the base repository before submitting, since GitHub may default to the original project.

[README](README.md) · [CLI guide](docs/CLI.md) · [Security notes](SECURITY.md)
