mod core 'core/justfile'

default:
    @just --list

install:
    @just core install-rust

# Build and install the release binary in ~/.local/bin
deploy:
    @cd tui && cargo build --release --bin gw --target-dir target
    @mkdir -p "$HOME/.local/bin"
    @install -m 755 tui/target/release/gw "$HOME/.local/bin/gw"

build:
    @echo "==> Building Gem Wallet TUI"
    @cd tui && cargo build

check:
    @echo "==> Checking Gem Wallet TUI"
    @cd tui && cargo check

run *ARGS:
    @cargo run --manifest-path tui/Cargo.toml -- {{ARGS}}

clean:
    @echo "==> Cleaning Rust build folders"
    @rm -rf tui/target
    @just core clean

test FILTER="":
    @echo "==> Testing Gem Wallet TUI"
    @cd tui && cargo test {{FILTER}}

test-core:
    @echo "==> Testing Core workspace"
    @just core test

lint:
    @echo "==> Linting Gem Wallet TUI"
    @cd tui && cargo clippy -- -D warnings -W clippy::redundant_clone -W clippy::implicit_clone -W clippy::redundant_closure_for_method_calls

lint-core:
    @just core lint

format:
    @cd tui && cargo fmt -q
    @just core format

# Refresh shared navigation in the public Markdown pages
sync-docs:
    @python3 ./scripts/sync-docs-nav.py

check-docs:
    @python3 ./scripts/sync-docs-nav.py --check
    @python3 ./scripts/check-docs-links.py

bump TARGET="patch":
    @bash ./scripts/bump.sh {{TARGET}}
