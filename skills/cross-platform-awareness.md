# Core and TUI contracts

- Keep chain capabilities, protocol encoding, provider decisions, and shared models in Core.
- Keep terminal input, screen navigation, and local persistence in the TUI. Use existing Core traits when the TUI supplies a transport or store.
- Carry typed values through the Rust API and match domain enum variants exhaustively.
- Preserve serialized identifiers and fields consumed by external services or persisted by the CLI. Update the Rust caller and verify it when a Core API changes.
