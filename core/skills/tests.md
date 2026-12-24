# Tests

Use for Core tests, fixtures and integration gates.

## Conventions

- Put integration tests in `tests/` with `test = false` and `required-features`. Use `#[tokio::test]` for async and `Result<(), Box<dyn std::error::Error + Send + Sync>>` for test errors.
- Group assertions by behavior in one `test_<function_name>`. Use `.unwrap()` instead of `.expect(...)`.
- Compare whole constructed values with `assert_eq!` and derive `PartialEq` as needed. Avoid `let ... else { panic!() }` and `assert!(x.contains(...))`.

## What a Test Must Protect

Follow [shared test intent](../../skills/engineering-principles.md#tests). Pin exact signing bytes, request encodings and compatibility fixtures. For static tables, catalogs, enum wiring and literal configuration, test consuming behavior, shared invariants or validation boundaries. Skip assertions that merely copy entries.

Test exact numbers deterministically. Live tests verify stable invariants. Avoid tolerances against live values or comparisons across separate RPC/API calls.

## Test Data

- Store all response bodies and any other JSON over about 20 lines in the owning crate's `testdata/` beside `src/` and `tests/`. Only one-line stubs and bodies built with `format!` from test values may stay inline.
- Use `include_str!` at a single call site or a shared `const` for multiple uses. Never embed request, response or transaction JSON with `serde_json::json!`.
- Keep real values for required and consumed fields. Drop unread fields from live fixtures and rerun tests to confirm identical decoding and mapping.

## Testkit Mocks

- Search the defining crate or gemstone folder's testkit first. Extend `impl Type { pub fn mock() -> Self }` with `mock_<shape>()` or `mock_with_<field>(..)` only for current variation. For foreign types use a free `mock_<type>()` in the consuming testkit. Merge duplicate mocks and delete unused ones.
- Keep fixture builders out of test modules, including single-use helpers and closures. Tests can contain literals, payloads, real constructors, assertion or decoding helpers, one-off overrides (`Type { field, ..Type::mock() }`) and behavior probes such as write counters or delayed reads.
- Store and port doubles must record every accepted write and serve reads from recorded state.
- Libraries declare `#[cfg(any(test, debug_assertions))] pub mod testkit;`. Use `src/testkit.rs` for a few mocks or `src/testkit/mod.rs` with one `<type>_mock.rs` per type. Binary apps use `#[cfg(test)] mod testkit;`.
- Gemstone folders use `testkit.rs` with `#[cfg(test)] pub(crate) mod testkit;`. Name doubles after traits (`MemoryPreferencesStore`). Put cross-cutting doubles in `gemstone/src/testkit.rs`.
- Only tests call mocks. Use existing dependencies or add missing ones under `[dev-dependencies]`. Never add a testkit feature or copy another crate's mock. Release lint catches production calls to debug-only mocks.
- Respect consumer boundaries. For example, `api` uses clients, never `storage::testkit`. Move or delete tests that fake another layer's rows.
- Share fixtures by domain meaning, never literal equality alone. Keep provider wallets and identities local to their provider's testkit. Prefix constants with `TEST_` and gate live-only fixtures like their consumers.

Examples: [asset](../crates/primitives/src/testkit/asset_mock.rs), [asset list](../crates/search_index/src/testkit/asset_list_mock.rs), [Hypercore](../crates/gem_hypercore/src/testkit.rs).

## Contract Return Data and Signer Vectors

Use generated `<Contract>::<method>Call::abi_encode_returns(...)` for mocked `eth_call` returns as in `gem_tempo` fee tests. Assert byte-exact signed transaction hex as in [the EVM signer](../crates/gem_evm/src/signer/chain_signer.rs). Avoid redundant decoder helpers.

## Integration Testing

- Verify RPC compatibility with gated live tests. Cover success and error propagation. Prefer recent blocks for batches and realistic contract addresses for `eth_call`.
- Name live modules after their feature, e.g. `#[cfg(all(test, feature = "chain_integration_tests"))] mod chain_integration_tests`. Use `swap_integration_tests` for swaps. Never gate individual tests or `mod tests` instead. Crate unit and CI recipes skip by `integration_tests` substring and live recipes select by feature name.
- Confirm the selected tests ran. `--no-run` proves compilation only.
