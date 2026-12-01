mod core 'core/justfile'

default:
    @just --list

install:
    @just core install-rust

build:
    @echo "==> Building Gem Wallet TUI"
    @cd core && cargo build -p gemwallet-tui

run:
    @cd core && cargo run -p gemwallet-tui

clean:
    @echo "==> Cleaning Rust build folders"
    @just core clean

test:
    @echo "==> Testing Gem Wallet TUI"
    @just core test gemwallet-tui

test-core:
    @echo "==> Testing Core workspace"
    @just core test

lint:
    @just core lint

format:
    @just core format

check-docs:
    @python3 ./scripts/check-docs-links.py

bump TARGET="patch":
    @bash ./scripts/bump.sh {{TARGET}}
