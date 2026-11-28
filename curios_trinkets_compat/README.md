# Curios ⇄ Trinkets compat

One storage for both accessory mods: Curios' head, necklace, back, charm, hands, ring, belt and feet
slots read and write Trinkets' `trinkets:worn` attachment (mapping in `src/lib.rs`). Lantern, key and
quiver get Curios slots of their own (`trinkets_lantern`, `trinkets_key`, `trinkets_quiver`).
Death drops are Trinkets' alone.

Needs `curios` and `trinkets` (>= 0.6.0). Mods cannot add to the `curios` item-tag namespace, so
`datapack/` is a ready data pack (item tags `#curios:<slot>` for every item Trinkets accepts): put it in a
world's `datapacks/`. Trinkets takes its accepted items from a code table, so the reverse tags are not needed.

Build: `cargo sunrise-mod build --with ../curios --with ../../sunrise-ports/trinkets`; unit tests: `cargo test --lib`.
MIT.
