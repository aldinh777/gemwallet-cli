# Core and TUI contracts

- Keep chain capabilities, protocol encoding, provider decisions, and shared models in Core.
- Keep terminal input in the TUI and browser actions in web. The shared wallet session owns local persistence and workflow transitions. Use existing Core traits for transport and storage.
- Carry typed values through the Rust API and match domain enum variants exhaustively.
- Preserve serialized identifiers and fields consumed by external services or persisted by the CLI. Update the Rust caller and verify it when a Core API changes.
