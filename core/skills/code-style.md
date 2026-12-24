# Code Style

Use for any Rust change; it is the crate-level style contract.
Apply the shared [Clean Code Principles](../../skills/engineering-principles.md#clean-code-principles) alongside these Rust-specific rules.

## Formatting

[`rustfmt.toml`](../rustfmt.toml) sets the line width and import order, with 4-space indentation. Format with `just format`.

## Naming

- Files and modules `snake_case`; functions and variables `snake_case`; types `PascalCase`; constants `SCREAMING_SNAKE_CASE`.
- Crate names: `gem_<chain>` for chain crates; `gem_<name>` for core libraries whose bare name is generic or collides with a crates.io crate (`gem_client`, `gem_hash`, `gem_tracing`); the vendor name for third-party API clients (`coingecko`, `alchemy`); the plain domain name for domain crates (`fiat`, `rewards`, `security`), matching its `services` module. The directory name equals the package name.
- Rely on scope instead of repeating the module or crate prefix inside it: `is_spot_swap` inside `gem_hypercore::core_signer`, not `is_hypercore_spot_swap`.
- Avoid generic `util`, `utils`, or `normalize` names; use the shared domain naming rule.
- No type suffixes (`_str`, `_int`, `_vec`); the type system already says it.
- Omit redundant local type annotations; keep those required for inference or a meaningful type boundary.
- Keep `value` for variables derived from `input.value`; use `amount` when the external protocol field requires that name.

## Imports

- Every `use` declaration at the top of the file, ordered standard library, external crates, local crate, then `pub use` re-exports.
- Never import inside a function and never write a fully qualified path inline, including in impl targets, bounds, fields, parameters, and return types. Import the type first.

## Code Organization

- Declare third-party dependency versions in the workspace manifest using `{ version = "major.minor.patch" }` tables; keep crate-specific features and optional flags at their consumers.
- Split long files by responsibility. Keep multi-file `mod.rs` and `lib.rs` focused on declarations and public re-exports.
- Use `Option<T>` for provider and RPC response fields unless documented as always present. Reserve `#[serde(default)]` for genuinely optional fields. Only paths requiring a missing value should fail. Never substitute a default there.
- **Enum accessors**: Reuse existing typed accessors for repeated extraction. Implement variant-dependent behavior with exhaustive matching; add an accessor only for a current domain operation
- **Parse JSON text with `serde_json::from_slice`**: in non-test code write `serde_json::from_slice(text.as_bytes())`, not `serde_json::from_str(text)`. The result and errors are identical, but each reader type compiles its own copy of every deserializer it touches, so mixing the two grows the Gemstone binary. Tests may keep `from_str`.
- Follow [domain rules](../../docs/development/ARCHITECTURE.md#domain-rules). Never create structs or generic `utils`, `normalizer` or `codec` modules solely to house helpers.
- **No unused fields**: Remove unused fields from structs/models; don't keep fields "for future use"
- **Constants for magic numbers**: Extract magic numbers into named constants with clear meaning
