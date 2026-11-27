# Curios for Sunrise: spec

A native library mod that recreates the public behaviour of Curios API (TheIllusiveC4/C4,
LGPL-3.0-or-later) on the Sunrise mod API only (no `[[native.mixin]]`, no game module,
`#![deny(unsafe_code)]`). Written from Curios' public docs (docs.illusivesoulworks.com/curios),
its data files and observed in-game behaviour. Its Java source is never read, copied or
paraphrased.

Mod id `curios`, licence `LGPL-3.0-or-later` (the port is a derivative; LICENSE = LGPL text +
COPYING (GPL-3.0) as the original ships; NOTICE credits C4). Authors `["C4", "Xmilon"]`.

## Original assets and data (copied unchanged, LGPL)

Fetch from GitHub TheIllusiveC4/Curios, branch `26.x`, only these paths (never `src/main/java`):
- `src/main/resources/assets/curios/**` (textures: slot icons, gui sprites, `inventory.png`,
  buttons, cosmetic toggles, entity textures; all lang files) → `assets/curios/`
- `src/main/resources/assets/minecraft/atlases/gui.json` → `assets/minecraft/atlases/gui.json`
  if the Sunrise content loader accepts it (it adds Curios' sprites to the gui atlas); otherwise
  blit the textures directly.
- `src/main/resources/data/curios/**` (slot presets `curios/slots/*.json`, entity tag
  `player_like`) → `data/curios/`.
Use `gh api repos/TheIllusiveC4/Curios/contents/<path>?ref=26.x` (base64) or the raw URL.

## Data-driven slots (as Curios' docs describe)

- `data/<ns>/curios/slots/<id>.json`: `size`, `operation` (SET/ADD/REMOVE), `order`, `icon`,
  `add_cosmetic`, `use_native_gui`, `render_toggle`, `drop_rule` (DEFAULT, ALWAYS_DROP,
  ALWAYS_KEEP, DESTROY), `replace`, `validators`. Merge across namespaces the way the docs say.
- `data/<ns>/curios/entities/<file>.json`: `entities` (ids/tags), `slots` (ids), `replace`. Players
  get the `player_like` defaults; without any entity file, players get no slots (as Curios ≥ 9).
- Item → slot: item tags `curios:<slot id>` (`#curios:ring`...), `curios:curio` = any slot.
- Reload with data packs.

## Storage and rules

- Per-entity inventory: a synced player attachment `curios:inventory` (compound: slot id →
  `{stacks: [...], cosmetics: [...], renders: [bool...]}`), saved, synced to the owner and to
  watchers (for rendering).
- Size changes (attribute `curios:<slot>` modifiers, data reloads) keep items; overflow drops at
  the player like Curios.
- Death: honour `drop_rule`, `keepInventory`, Curse of Vanishing / Binding.
- Equip from right-click with an item that fits (first empty valid slot).

## Public Rust API (crate root), for dependents

- `CuriosApi::inventory(host, entity) -> Option<CuriosInventory>`: `slots()`, `stacks(id)`,
  `find_first(predicate)`, `find_all`, `is_equipped(item)`, `set_stack(id, index, stack)`,
  `slot_count(id)`.
- `register_curio_item(item_key, CurioBehaviour)`; `CurioBehaviour` trait with defaults:
  `curio_tick`, `on_equip`, `on_unequip`, `can_equip`, `can_unequip`, `attribute_modifiers`,
  `can_equip_from_use`, `drop_rule`, `fortune_level`, `looting_level`, `make_piglins_neutral`,
  `can_walk_on_powdered_snow`, `is_ender_mask`.
- `register_renderer(item_key, CurioRenderer)` for worn-item rendering on the player model
  (entity layer API).
- Typed mod events (`#[derive(mod_api::Event)]`): `CurioChange { entity, slot, index, from, to }`,
  `CurioCanEquip`, `CurioDrops`, `SlotModifiers`.
- **Slot backends (for compat mods):** `register_slot_backend(slot_id, Box<dyn SlotBackend>)`: a
  backend owns the stacks of one slot type instead of `curios:inventory` (`len`, `get`, `set`).
  The UI, rules and events treat backend slots like any other. Free when none is registered.

## UI (like the original's current inventory)

- A small Curios button on the player inventory screen (and creative inventory tab), next to the
  player preview, using Curios' `button`/`button_highlighted` sprites, plus a key mapping
  `key.curios.open_desc` (default G, like the original) to open it.
- The Curios screen: the player inventory with the curio slots in a panel to the LEFT of the
  inventory (`inventory.png` background), grouped by slot type in `order`, each empty slot showing
  its icon, scrollable when many, cosmetic column when `add_cosmetic`, render toggle buttons when
  `render_toggle`. Shift-click moves items into a valid curio slot. Tooltips name the slot type.
- Item tooltips list the slots an item fits ("Curio: Ring") and its slot attribute modifiers.

## Tests (plain `cargo test`)

- Slot JSON merge (SET/ADD/REMOVE, order, replace), entity file resolution, tag → slot matching.
- Size changes keep/drop stacks; drop rules on death.
- Slot backend: a fake backend's stacks appear through `CuriosInventory`.

## In-game test (required before done)

`cargo sunrise-mod run` in a scratch dir, a small dev-only test datapack/item in the scratch dir
(e.g. tag `minecraft:diamond` as `#curios:ring`), open inventory, click the Curios button, put the
item in a ring slot, close/reopen, relog. Screenshots with toasts dismissed.

## Out of scope (README)

Curios' Java API/IMC, Trinkets compat (separate mod), cosmetic rendering beyond toggles if the
entity layer API lacks it.
