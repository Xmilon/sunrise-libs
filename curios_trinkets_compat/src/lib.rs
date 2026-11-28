//! Curios ⇄ Trinkets: each Curios slot type that has Trinkets equivalents reads and writes the Trinkets
//! attachment `trinkets:worn`, so both UIs show one set of worn stacks.
#![deny(unsafe_code)]

use mod_api::{Compound, Tag};
#[cfg(not(test))]
use mod_api::{Hooks, Registrar, RegistrationContext};

// `curios` is linked only by the game build, so `cargo test` covers the pure parts below.
#[cfg(not(test))]
mod backend;

/// Curios slot type -> the Trinkets slots behind it, in index order. `trinkets_*` are Curios slots of this mod's
/// own, so no Trinkets slot is hidden behind a shared one.
pub const MAP: &[(&str, &[&str])] = &[
    ("head", &["head/face", "head/hat"]),
    ("necklace", &["chest/necklace"]),
    ("back", &["chest/back", "chest/cape"]),
    ("charm", &["chest/charm", "charm/charm"]),
    ("hands", &["hand/glove"]),
    ("ring", &["hand/ring", "offhand/ring"]),
    ("belt", &["legs/belt"]),
    ("feet", &["feet/shoes"]),
    ("trinkets_lantern", &["legs/lantern"]),
    ("trinkets_key", &["legs/key"]),
    ("trinkets_quiver", &["legs/quiver"]),
];

/// The item NBT stored under `id`, if any.
pub(crate) fn entry<'a>(worn: &'a Compound, id: &str) -> Option<&'a Compound> {
    match worn.get(&id.into()) {
        Some(Tag::Compound(t)) => Some(t),
        _ => None,
    }
}

/// `worn` with slot `id` set to `item` (None or a count of 0 empties it).
pub(crate) fn with_entry(mut worn: Compound, id: &str, item: Option<Compound>) -> Compound {
    match item {
        Some(t) => worn.insert(id.into(), Tag::Compound(t)),
        None => worn.remove(&id.into()),
    };
    worn
}

#[cfg(not(test))]
#[derive(Default)]
struct Mod;

#[cfg(not(test))]
#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        backend::register(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRINKETS: [&str; 15] = [
        "head/face",
        "head/hat",
        "chest/necklace",
        "chest/back",
        "chest/cape",
        "chest/charm",
        "hand/glove",
        "hand/ring",
        "offhand/ring",
        "legs/belt",
        "legs/lantern",
        "legs/key",
        "legs/quiver",
        "feet/shoes",
        "charm/charm",
    ];

    #[test]
    fn every_trinkets_slot_lands_in_exactly_one_curios_slot() {
        for t in TRINKETS {
            let n = MAP
                .iter()
                .flat_map(|(_, ids)| ids.iter())
                .filter(|i| **i == t)
                .count();
            assert_eq!(n, 1, "{t}");
        }
        assert_eq!(
            MAP.iter().map(|(_, ids)| ids.len()).sum::<usize>(),
            TRINKETS.len()
        );
    }

    #[test]
    fn writes_and_reads_the_worn_compound() {
        let mut item = Compound::new();
        item.insert("id".into(), Tag::String("minecraft:stick".into()));
        let w = with_entry(Compound::new(), "hand/ring", Some(item.clone()));
        assert_eq!(entry(&w, "hand/ring"), Some(&item));
        assert_eq!(entry(&w, "offhand/ring"), None);
        let w = with_entry(w, "hand/ring", None);
        assert_eq!(entry(&w, "hand/ring"), None);
    }
}
