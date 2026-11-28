# Curios ⇄ Trinkets compat for Sunrise: spec

A small native mod that merges Trinkets' slots into Curios' slots, so a player with both mods sees
one set of accessory slots and every accessory item fits either way. Sunrise mod API only,
`#![deny(unsafe_code)]`. Mod id `curios_trinkets_compat`, MIT, authors `["Xmilon"]`.

Depends on `curios` (~/Projects/sunrise-libs/curios) and `trinkets` (>= 0.6.0,
~/Projects/sunrise-ports/trinkets, Ari's port). Build and run with `--with` for both paths.

## Behaviour

1. **One storage.** For each Trinkets slot that has a Curios equivalent, register a Curios slot
   backend (`curios::register_slot_backend`) that reads and writes Trinkets' `trinkets:worn`
   attachment (slot id → item NBT). Items worn in Trinkets show in the Curios slot and the reverse;
   nothing is duplicated or lost. Mapping:
   - `head/face`, `head/hat` → `head`
   - `chest/necklace` → `necklace`; `chest/back`, `chest/cape` → `back`; `chest/charm`,
     `charm/charm` → `charm`
   - `hand/glove` → `hands`; `hand/ring`, `offhand/ring` → `ring` (2 slots)
   - `legs/belt` → `belt`; `legs/lantern`, `legs/key`, `legs/quiver` → `belt`
     (or a new Curios slot `trinkets_<name>` if mapping would hide one: prefer adding Curios slots
     named after the trinket slot so no slot is lost)
   - `feet/shoes` → `feet`
   Unmapped slots become Curios slots of their own (`data/curios_trinkets_compat/curios/slots/`).
2. **Item tags both ways (data only):** every item in a Trinkets slot tag also gets the matching
   `#curios:<slot>` tag, and every `#curios:<slot>` item the matching Trinkets slot tag, generated
   as data files in this mod (`data/curios/tags/item/*.json` and Trinkets' tag paths — read the
   Trinkets port's data folder for its tag names).
3. **Death and drops:** handled once, by Trinkets for its storage; Curios' backend slots skip
   their own drop so nothing drops twice.
4. **UI:** both UIs stay: Trinkets' hover groups on the inventory and Curios' panel show the same
   items. Clicking in either writes the same storage, synced to the client.
5. Free when one of the two mods is missing (declare both as required; nothing else runs).

## Tests

- Mapping table round-trip (every Trinkets slot id lands in exactly one Curios slot).
- Backend read/write against a fake `trinkets:worn` compound.

## In-game test (required)

Run with both libs `--with`: wear a ring via Trinkets' hover slot, open Curios' panel and see it
in the ring slot, take it out via Curios, check Trinkets' slot is empty; relog; die without
keepInventory (dropped once). Screenshots of both UIs.

If Trinkets exposes no way for another package to WRITE `trinkets:worn` through the API, report
it instead of hacking around it; the fix then goes into the Trinkets port as a small public API.
