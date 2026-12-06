# Localization

The [shared wallet catalogs](../localization/app) retain translated labels, actions, and wallet terminology for future clients. Keep Fluent IDs and placeholders consistent across languages. The terminal wallet currently renders its copy directly in Rust.

Core's [localizer](../core/crates/localizer) formats notifications, rewards, and errors using the [Fluent parser](../core/crates/gem_fluent). See the [Core localization guide](../core/skills/localization.md) for the catalog and typed-accessor workflow.
