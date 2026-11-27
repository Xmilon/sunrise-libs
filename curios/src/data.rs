//! Curios' data files, read as its docs describe them (docs.illusivesoulworks.com/curios): slot types from
//! `data/<ns>/curios/slots/<id>.json` and entity slot types from `data/<ns>/curios/entities/*.json`.
//! Pure functions over the files' text, so `cargo test` runs them without the game.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// What happens to a slot's items when its wearer dies (`drop_rule`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum DropRule {
    /// Follow the `keepInventory` game rule.
    #[default]
    Default,
    AlwaysDrop,
    AlwaysKeep,
    Destroy,
}

impl DropRule {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "DEFAULT" => Self::Default,
            "ALWAYS_DROP" => Self::AlwaysDrop,
            "ALWAYS_KEEP" => Self::AlwaysKeep,
            "DESTROY" => Self::Destroy,
            _ => return None,
        })
    }
}

/// One slot type after every file for its id was merged.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SlotType {
    pub id: String,
    pub size: u32,
    pub order: i32,
    pub icon: String,
    pub add_cosmetic: bool,
    pub use_native_gui: bool,
    pub render_toggle: bool,
    pub drop_rule: DropRule,
    pub validators: Vec<String>,
}

/// The merge so far of one slot id's files.
#[derive(Default)]
struct Acc {
    set: Option<i64>,
    delta: i64,
    order: Option<i32>,
    icon: Option<String>,
    add_cosmetic: bool,
    use_native_gui: bool,
    render_toggle: bool,
    drop_rule: Option<DropRule>,
    validators: Vec<String>,
}

impl Acc {
    fn new() -> Self {
        Self {
            use_native_gui: true,
            render_toggle: true,
            ..Self::default()
        }
    }

    /// Folds one file in, as the docs' table says: the highest SET size (ADD and REMOVE change the total), the
    /// lowest order, the last icon and drop rule, cosmetic if any file asks, native GUI and render toggle unless
    /// any file refuses, validators added up. `replace` drops what came before.
    fn fold(&mut self, v: &Value) {
        if v.get("replace").and_then(Value::as_bool) == Some(true) {
            *self = Self::new();
        }
        let size = v.get("size").and_then(Value::as_i64).unwrap_or(1);
        match v.get("operation").and_then(Value::as_str).unwrap_or("SET") {
            "ADD" => self.delta += size,
            "REMOVE" => self.delta -= size,
            _ => self.set = Some(self.set.map_or(size, |s| s.max(size))),
        }
        if let Some(o) = v.get("order").and_then(Value::as_i64) {
            let o = o as i32;
            self.order = Some(self.order.map_or(o, |p| p.min(o)));
        }
        if let Some(i) = v.get("icon").and_then(Value::as_str) {
            self.icon = Some(i.to_owned());
        }
        if v.get("add_cosmetic").and_then(Value::as_bool) == Some(true) {
            self.add_cosmetic = true;
        }
        if v.get("use_native_gui").and_then(Value::as_bool) == Some(false) {
            self.use_native_gui = false;
        }
        if v.get("render_toggle").and_then(Value::as_bool) == Some(false) {
            self.render_toggle = false;
        }
        if let Some(r) = v.get("drop_rule").and_then(Value::as_str).and_then(DropRule::parse) {
            self.drop_rule = Some(r);
        }
        for s in v.get("validators").and_then(Value::as_array).into_iter().flatten() {
            if let Some(s) = s.as_str()
                && !self.validators.iter().any(|x| x == s)
            {
                self.validators.push(s.to_owned());
            }
        }
    }

    fn finish(self, id: &str) -> SlotType {
        SlotType {
            id: id.to_owned(),
            size: (self.set.unwrap_or(0) + self.delta).clamp(0, 1 << 16) as u32,
            order: self.order.unwrap_or(1000),
            icon: self.icon.unwrap_or_else(|| "curios:slot/empty_curio_slot".into()),
            add_cosmetic: self.add_cosmetic,
            use_native_gui: self.use_native_gui,
            render_toggle: self.render_toggle,
            drop_rule: self.drop_rule.unwrap_or_default(),
            validators: if self.validators.is_empty() {
                vec!["curios:tag".into()]
            } else {
                self.validators
            },
        }
    }
}

/// The path of a resource id (`curios:ring` -> `ring`): files of every namespace with the same name are one slot type.
fn path(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, p)| p)
}

/// Merges slot files `(resource id, json)`, given in resource-id order. A file that doesn't parse is skipped.
pub fn merge_slots<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> BTreeMap<String, SlotType> {
    let mut acc: BTreeMap<String, Acc> = BTreeMap::new();
    for (id, text) in files {
        match serde_json::from_str::<Value>(text) {
            Ok(v) if v.is_object() => acc.entry(path(id).to_owned()).or_insert_with(Acc::new).fold(&v),
            _ => log::warn!("[curios] slot file {id} is not a JSON object: skipped"),
        }
    }
    acc.into_iter().map(|(id, a)| { let t = a.finish(&id); (id, t) }).collect()
}

/// Entity files merged: entity id or `#tag` -> slot ids.
pub type Entities = BTreeMap<String, BTreeSet<String>>;

/// An entity id as the files write it, namespaced (`player` -> `minecraft:player`; tags keep their `#`).
fn entity_key(e: &str) -> String {
    let (hash, rest) = e.strip_prefix('#').map_or(("", e), |r| ("#", r));
    if rest.contains(':') { e.to_owned() } else { format!("{hash}minecraft:{rest}") }
}

/// Merges entity files in resource-id order: each file's slots go to each of its entities; `replace` clears
/// what those entities had before.
pub fn merge_entities<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Entities {
    let mut out = Entities::new();
    for (id, text) in files {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            log::warn!("[curios] entity file {id} is not JSON: skipped");
            continue;
        };
        let list = |k: &str| -> Vec<String> {
            v.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect()
        };
        let replace = v.get("replace").and_then(Value::as_bool) == Some(true);
        let slots = list("slots");
        for e in list("entities") {
            let set = out.entry(entity_key(&e)).or_default();
            if replace {
                set.clear();
            }
            set.extend(slots.iter().cloned());
        }
    }
    out
}

/// The slot types an entity of type `kind` gets, in GUI order (`order`, then id). `in_tag(tag)` says whether the
/// type is in an entity type tag; slot ids no slot file defines are left out.
pub fn slots_for<'a>(
    entities: &Entities,
    types: &'a BTreeMap<String, SlotType>,
    kind: &str,
    in_tag: impl Fn(&str) -> bool,
) -> Vec<&'a SlotType> {
    let mut ids = BTreeSet::new();
    for (key, slots) in entities {
        let hit = match key.strip_prefix('#') {
            Some(tag) => in_tag(tag),
            None => key == kind,
        };
        if hit {
            ids.extend(slots.iter().map(String::as_str));
        }
    }
    let mut out: Vec<&SlotType> = ids.into_iter().filter_map(|i| types.get(i)).collect();
    out.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    out
}

/// Whether an item fits slot type `slot` by its validators: `curios:tag` (the item is in `#curios:<slot>`, or in
/// `#curios:curio`; the `curio` slot takes what fits any slot), `curios:all` and `curios:none`. `tagged(slot)` says
/// whether the item is in `#curios:<slot>`; `others` are the other slot types, for the `curio` slot.
pub fn fits<'a>(slot: &SlotType, others: impl IntoIterator<Item = &'a SlotType>, tagged: &dyn Fn(&str) -> bool) -> bool {
    let by_tag = |s: &SlotType| s.validators.iter().any(|v| v == "curios:all") || (s.validators.iter().any(|v| v == "curios:tag") && (tagged(&s.id) || tagged("curio")));
    if slot.validators.iter().any(|v| v == "curios:none") {
        return false;
    }
    by_tag(slot) || (slot.id == "curio" && slot.validators.iter().any(|v| v == "curios:tag") && others.into_iter().any(|o| o.id != "curio" && by_tag(o)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RING: &str = r#"{"order": 160, "icon": "curios:slot/empty_ring_slot", "validators": ["curios:tag"]}"#;

    #[test]
    fn a_file_alone_uses_the_defaults() {
        let t = merge_slots([("curios:x", "{}")]);
        let x = &t["x"];
        assert_eq!((x.size, x.order, x.add_cosmetic, x.use_native_gui, x.render_toggle), (1, 1000, false, true, true));
        assert_eq!(x.validators, ["curios:tag"]);
        assert_eq!(x.drop_rule, DropRule::Default);
        assert_eq!(x.icon, "curios:slot/empty_curio_slot");
    }

    #[test]
    fn files_of_one_id_merge_across_namespaces() {
        let t = merge_slots([
            ("curios:ring", RING),
            ("mymod:ring", r#"{"size": 2, "order": 300, "icon": "mymod:slot/r", "add_cosmetic": true, "render_toggle": false, "validators": ["mymod:p"]}"#),
            ("other:ring", r#"{"size": 1, "drop_rule": "ALWAYS_KEEP"}"#),
        ]);
        let r = &t["ring"];
        assert_eq!(r.size, 2, "highest SET size");
        assert_eq!(r.order, 160, "lowest order");
        assert_eq!(r.icon, "mymod:slot/r", "last icon");
        assert!(r.add_cosmetic && !r.render_toggle && r.use_native_gui);
        assert_eq!(r.drop_rule, DropRule::AlwaysKeep);
        assert_eq!(r.validators, ["curios:tag", "mymod:p"]);
    }

    #[test]
    fn add_and_remove_change_the_set_total() {
        let t = merge_slots([
            ("a:ring", r#"{"size": 2}"#),
            ("b:ring", r#"{"size": 3, "operation": "ADD"}"#),
            ("c:ring", r#"{"size": 1, "operation": "REMOVE"}"#),
            ("d:ring", r#"{"size": 1}"#),
        ]);
        assert_eq!(t["ring"].size, 4);
        let gone = merge_slots([("a:x", r#"{"size": 1}"#), ("b:x", r#"{"size": 5, "operation": "REMOVE"}"#)]);
        assert_eq!(gone["x"].size, 0);
    }

    #[test]
    fn replace_drops_what_came_before() {
        let t = merge_slots([
            ("a:ring", r#"{"size": 4, "order": 1, "add_cosmetic": true}"#),
            ("b:ring", r#"{"replace": true, "size": 2}"#),
        ]);
        assert_eq!((t["ring"].size, t["ring"].order, t["ring"].add_cosmetic), (2, 1000, false));
    }

    #[test]
    fn a_broken_file_is_skipped() {
        let t = merge_slots([("a:ring", "{nope"), ("b:belt", "{}")]);
        assert!(!t.contains_key("ring") && t.contains_key("belt"));
    }

    #[test]
    fn entity_files_resolve_ids_and_tags() {
        let types = merge_slots([("curios:ring", RING), ("curios:head", r#"{"order": 40}"#), ("curios:back", r#"{"order": 80}"#)]);
        let e = merge_entities([
            ("a:e", r#"{"entities": ["player", "minecraft:zombie"], "slots": ["ring", "missing"]}"#),
            ("b:e", r##"{"entities": ["#curios:player_like"], "slots": ["head", "ring"]}"##),
        ]);
        let ids = |kind: &str, tagged: bool| -> Vec<String> {
            slots_for(&e, &types, kind, |t| tagged && t == "curios:player_like").iter().map(|s| s.id.clone()).collect()
        };
        assert_eq!(ids("minecraft:player", true), ["head", "ring"], "by order, unknown slot dropped");
        assert_eq!(ids("minecraft:zombie", false), ["ring"]);
        assert!(ids("minecraft:cow", false).is_empty());
        assert!(slots_for(&Entities::new(), &types, "minecraft:player", |_| true).is_empty(), "no entity file, no slots");
    }

    #[test]
    fn entity_replace_clears_the_entity() {
        let e = merge_entities([
            ("a:e", r#"{"entities": ["player"], "slots": ["ring", "head"]}"#),
            ("b:e", r#"{"replace": true, "entities": ["player"], "slots": ["back"]}"#),
        ]);
        assert_eq!(e["minecraft:player"].iter().collect::<Vec<_>>(), ["back"]);
    }

    #[test]
    fn tags_decide_what_fits() {
        let t = merge_slots([("c:ring", RING), ("c:curio", r#"{"order": 20}"#), ("c:all", r#"{"validators": ["curios:all"]}"#), ("c:none", r#"{"validators": ["curios:none"]}"#)]);
        let all: Vec<&SlotType> = t.values().collect();
        let diamond = |s: &str| s == "ring";
        let stick = |_: &str| false;
        let anything = |s: &str| s == "curio";
        assert!(fits(&t["ring"], all.clone(), &diamond));
        assert!(!fits(&t["ring"], all.clone(), &stick));
        assert!(fits(&t["curio"], all.clone(), &diamond), "curio takes what fits any slot");
        assert!(fits(&t["ring"], all.clone(), &anything), "#curios:curio fits every slot");
        assert!(fits(&t["all"], all.clone(), &stick));
        assert!(!fits(&t["none"], all.clone(), &anything));
    }
}
