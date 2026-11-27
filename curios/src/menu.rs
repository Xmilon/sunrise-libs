//! The Curios screen's server side: a mod menu type (`curios:curios`, `data/curios/sunrise/menu/curios.json`) whose
//! container slots are menu-owned (`owned_slots`), so the game's own click engine does every click, shift-click and
//! drag atomically with the cursor and the inventory. The worn stacks stay in the `curios:inventory` attachment:
//! the menu is filled from it when it opens and each change to a slot is written back in the same click
//! (`menu_slot_changed`), so closing, a refused click or a disconnect never loses an item.
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mod_api::{
    Flow, Host, HostTransaction, ItemPlace, ItemResource, ItemStack, MenuButtonEvent, MenuButtonValidEvent, MenuContainer, MenuKey,
    MenuPart, MenuRemovedEvent, MenuSlotChangedEvent, MenuSlotRulesEvent, ModMenuOpen, ServerHost, Text,
};

use crate::data::SlotType;
use crate::{SlotContext, behaviour, decode_slot, encode_slot, enchanted, fits_slot, get_slot, give, load, lock, save, write_slot};

/// The menu type's id; its declaration holds `SLOTS` owned slots and `DATA` data slots.
pub(crate) const MENU: &str = "curios:curios";
/// Menu slots: the most slots the screen shows (the data file declares as many).
pub(crate) const SLOTS: usize = 64;
/// Data slots: 0 is the cosmetic view, `1 + i` is slot `i`'s render toggle.
pub(crate) const DATA: usize = 1 + SLOTS;
/// Menu button of the cosmetic view; button `i` below `SLOTS` is slot `i`'s render toggle.
pub(crate) const BUTTON_COSMETIC: i32 = 1000;

/// One shown slot: the `index`th of slot type `slot`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Entry {
    pub slot: String,
    pub index: usize,
}

/// What the client is told when the menu opens (`MenuScreenOpen::extra`): the slot types (for their icons and
/// validators) and the menu's slots in order.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Opening {
    pub types: Vec<SlotType>,
    pub entries: Vec<Entry>,
}

impl Opening {
    pub fn slot_type(&self, e: &Entry) -> Option<&SlotType> {
        self.types.iter().find(|t| t.id == e.slot)
    }
}

/// The menu's slots: every slot of every slot type the GUI shows, in order, as many as the menu has.
pub(crate) fn entries(types: &[SlotType], size: impl Fn(&str) -> usize) -> Vec<Entry> {
    let mut out = Vec::new();
    for t in types.iter().filter(|t| t.use_native_gui) {
        out.extend((0..size(&t.id)).map(|index| Entry { slot: t.id.clone(), index }));
    }
    out.truncate(SLOTS);
    out
}

/// Whether slot `e` is in use in the normal or the cosmetic view (types without cosmetic slots have none).
pub(crate) fn active(op: &Opening, e: &Entry, cosmetic: bool) -> bool {
    op.slot_type(e).is_some_and(|t| !cosmetic || t.add_cosmetic)
}

/// One open Curios menu of a player.
struct Session {
    window: i32,
    op: Arc<Opening>,
    cosmetic: bool,
}

static SESSIONS: Mutex<Option<HashMap<u128, Session>>> = Mutex::new(None);

fn with_sessions<R>(f: impl FnOnce(&mut HashMap<u128, Session>) -> R) -> R {
    f(lock(&SESSIONS).get_or_insert_with(HashMap::new))
}

fn session(uuid: u128) -> Option<(Arc<Opening>, bool)> {
    with_sessions(|s| s.get(&uuid).map(|s| (s.op.clone(), s.cosmetic)))
}

thread_local! {
    /// Set while the server writes the menu's slots itself (filling it, switching the view): the rules let it.
    static WRITING: Cell<bool> = const { Cell::new(false) };
}

struct Writing(bool);

impl Writing {
    fn enter() -> Self {
        Self(WRITING.replace(true))
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        WRITING.set(self.0);
    }
}

fn menu_key(host: &dyn Host) -> Option<MenuKey> {
    host.menu_keys().into_iter().find(|k| k.id(host).is_some_and(|n| n.as_str() == MENU))
}

fn live_menu(host: &dyn ServerHost, uuid: u128, window: i32) -> Option<mod_api::MenuRef> {
    let menu = host.player(uuid)?.container_menu(host)?;
    (menu.container_id(host) == Some(window)).then_some(menu)
}

/// Rewrites the menu's slots to what the attachment holds in the current view (a stack the slot refuses goes back
/// to the player, whose stored stack then stays as written).
fn fill(host: &mut dyn ServerHost, uuid: u128, menu: mod_api::MenuRef, op: &Opening, cosmetic: bool) {
    let raw = load(host, uuid);
    let want: Vec<Option<ItemStack>> = op
        .entries
        .iter()
        .map(|e| if active(op, e, cosmetic) { get_slot(host, uuid, &raw, &e.slot, e.index, cosmetic).ok().flatten() } else { None })
        .collect();
    let mut spare = Vec::new();
    let _writing = Writing::enter();
    let _ = host.transaction(|host, tx| {
        for (slot, target) in want.iter().enumerate() {
            let place = ItemPlace::MenuSlot { menu, slot };
            if let Some(cur) = place.resource(host) {
                let n = place.amount(host);
                if n > 0 {
                    let _ = place.extract(host, tx, &cur, n);
                }
            }
            if let Some(stack) = target {
                let moved = place.insert(host, tx, &ItemResource::of(stack), stack.count()).unwrap_or(0);
                if moved < stack.count() {
                    let mut rest = stack.clone();
                    if rest.set_count(stack.count() - moved).is_ok() {
                        spare.push(rest);
                    }
                }
            }
        }
        Ok::<(), ()>(())
    });
    if let Some(player) = host.player(uuid) {
        for s in spare {
            give(host, player, s);
        }
    }
}

/// Opens the Curios menu for a player (the button's and the key's request).
pub(crate) fn open(host: &mut dyn ServerHost, uuid: u128) {
    let Some(player) = host.player(uuid) else {
        return;
    };
    let Some(key) = menu_key(&*host) else {
        log::warn!("[curios] menu type {MENU} is not declared");
        return;
    };
    let types = crate::player_types(&*host);
    let raw = load(host, uuid);
    let sizes: HashMap<String, usize> = types
        .iter()
        .map(|t| (t.id.clone(), match crate::backend(&t.id) {
            Some(b) => b.len(host_ro(host), uuid),
            None => decode_slot(&raw, &t.id).stacks.len(),
        }))
        .collect();
    let op = Arc::new(Opening { entries: entries(&types, |id| sizes.get(id).copied().unwrap_or(0)), types });
    let mut data = vec![0; DATA];
    for (i, e) in op.entries.iter().enumerate() {
        data[1 + i] = decode_slot(&raw, &e.slot).renders.get(e.index).copied().unwrap_or(true) as i32;
    }
    let mut request = ModMenuOpen::new(key, Text::translate("curios.name", vec![]));
    request.extra = serde_json::to_vec(&*op).unwrap_or_default();
    request.data = data;
    match player.open_mod_menu(host, request) {
        Ok(Some(_)) => {}
        Ok(None) => return,
        Err(e) => {
            log::warn!("[curios] could not open the menu: {e:?}");
            return;
        }
    }
    let Some(menu) = player.container_menu(&*host) else {
        return;
    };
    let Some(window) = menu.container_id(&*host) else {
        return;
    };
    with_sessions(|s| s.insert(uuid, Session { window, op: op.clone(), cosmetic: false }));
    fill(host, uuid, menu, &op, false);
}

fn host_ro(host: &mut dyn ServerHost) -> &mut dyn Host {
    host
}

/// Closes the player's open Curios menu, if one is open: its slots may no longer match what they wear.
pub(crate) fn close_for(host: &mut dyn ServerHost, uuid: u128) {
    let Some(window) = with_sessions(|s| s.remove(&uuid).map(|s| s.window)) else {
        return;
    };
    if let Some(menu) = live_menu(&*host, uuid, window) {
        menu.close_container(host);
    }
}

/// The slot rules, as the server and the predicting client both ask them: what a slot takes and gives.
pub(crate) fn rules(host: &dyn Host, op: &Opening, cosmetic: bool, uuid: u128, event: &mut MenuSlotRulesEvent<'_>) {
    let Some(e) = op.entries.get(event.slot).filter(|e| active(op, e, cosmetic)) else {
        event.may_place = false;
        event.may_pickup = false;
        return;
    };
    let Some(t) = op.slot_type(e) else {
        return;
    };
    let ctx = SlotContext { slot: e.slot.clone(), index: e.index as u32, entity: uuid, cosmetic };
    let b = behaviour(event.stack);
    let owner = crate::backend(&e.slot).filter(|_| !cosmetic);
    if event.may_place {
        event.may_place = owner.as_ref().is_none_or(|o| o.accepts(host, uuid, e.index, event.stack)) && fits_slot(host, &op.types, t, event.stack) && (cosmetic || b.as_ref().is_none_or(|b| b.can_equip(&ctx, event.stack)));
    }
    if event.may_pickup && !cosmetic {
        event.may_pickup = owner.as_ref().is_none_or(|o| o.can_take(host, uuid, e.index, event.stack)) && !(enchanted(event.stack, "minecraft:binding_curse") || b.is_some_and(|b| !b.can_unequip(&ctx, event.stack)));
    }
}

pub(crate) struct CuriosMenu;

#[mod_api::sunrise_part]
impl MenuPart for CuriosMenu {
    fn menu_slot_rules(&self, host: &dyn Host, event: &mut MenuSlotRulesEvent<'_>) {
        if event.container != MenuContainer::Main || WRITING.get() {
            return;
        }
        let Some(uuid) = event.context.player else {
            return;
        };
        // The server's session when this process has one for the player, else the client's own screen.
        match session(uuid).or_else(|| crate::ui::view()) {
            Some((op, cosmetic)) => rules(host, &op, cosmetic, uuid, event),
            None => {
                event.may_place = false;
                event.may_pickup = false;
            }
        }
    }

    /// Every change of a slot is written to the attachment in the click that made it.
    fn menu_slot_changed(&self, host: &mut dyn ServerHost, event: &mut MenuSlotChangedEvent<'_>) {
        let Some(uuid) = event.context.player else {
            return;
        };
        let Some((op, cosmetic)) = session(uuid) else {
            return;
        };
        for c in event.changed.iter().filter(|c| c.container == MenuContainer::Main) {
            let Some(e) = op.entries.get(c.slot).filter(|e| active(&op, e, cosmetic)) else {
                continue;
            };
            let raw = load(host, uuid);
            let Ok(now) = get_slot(host, uuid, &raw, &e.slot, e.index, cosmetic) else {
                continue;
            };
            if now != c.after {
                write_slot(host, uuid, &e.slot, e.index, cosmetic, c.after.clone(), true);
            }
        }
    }

    fn menu_button_valid(&self, _host: &dyn Host, event: &mut MenuButtonValidEvent<'_>) -> Flow {
        if event.id == BUTTON_COSMETIC || (0..SLOTS as i32).contains(&event.id) { Flow::Cancel } else { Flow::Continue }
    }

    fn menu_button(&self, event: &mut MenuButtonEvent<'_>) {
        let uuid = event.context.player;
        let id = event.context.id;
        let host = event.subject.host();
        let Some((op, cosmetic)) = session(uuid) else {
            return;
        };
        let Some(window) = with_sessions(|s| s.get(&uuid).map(|s| s.window)) else {
            return;
        };
        let Some(menu) = live_menu(&*host, uuid, window) else {
            return;
        };
        if id == BUTTON_COSMETIC {
            if !op.types.iter().any(|t| t.add_cosmetic) {
                return;
            }
            let cosmetic = !cosmetic;
            with_sessions(|s| {
                if let Some(s) = s.get_mut(&uuid) {
                    s.cosmetic = cosmetic;
                }
            });
            fill(host, uuid, menu, &op, cosmetic);
            let _ = menu.set_data_slot(host, 0, cosmetic as i32);
        } else if let Some(e) = op.entries.get(id as usize)
            && !cosmetic
            && op.slot_type(e).is_some_and(|t| t.render_toggle)
        {
            let mut raw = load(host, uuid);
            let mut s = decode_slot(&raw, &e.slot);
            let Some(r) = s.renders.get_mut(e.index) else {
                return;
            };
            *r = !*r;
            let value = *r as i32;
            raw.insert(e.slot.as_str().into(), encode_slot(&s));
            if save(host, uuid, raw) {
                let _ = menu.set_data_slot(host, 1 + id as usize, value);
            }
        }
    }

    /// The stacks the menu held are already in the attachment: nothing to give back, only the session to forget.
    fn menu_removed(&self, _host: &mut dyn ServerHost, event: &mut MenuRemovedEvent<'_>) {
        with_sessions(|s| {
            if s.get(&event.uuid).is_some_and(|s| s.window == event.window) {
                s.remove(&event.uuid);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(id: &str, cosmetic: bool) -> SlotType {
        crate::data::merge_slots([(format!("curios:{id}").as_str(), if cosmetic { r#"{"add_cosmetic": true}"# } else { "{}" })])
            .remove(id)
            .unwrap()
    }

    #[test]
    fn entries_follow_the_types_and_stop_at_the_menu_size() {
        let types = vec![ty("head", false), ty("ring", true)];
        let e = entries(&types, |id| if id == "ring" { 2 } else { 1 });
        assert_eq!(e.iter().map(|e| (e.slot.as_str(), e.index)).collect::<Vec<_>>(), [("head", 0), ("ring", 0), ("ring", 1)]);
        assert_eq!(entries(&types, |_| 100).len(), SLOTS);
        assert!(entries(&types, |_| 0).is_empty());
    }

    #[test]
    fn the_cosmetic_view_has_only_the_cosmetic_types() {
        let types = vec![ty("head", false), ty("ring", true)];
        let op = Opening { entries: entries(&types, |_| 1), types };
        assert!(active(&op, &op.entries[0], false) && !active(&op, &op.entries[0], true));
        assert!(active(&op, &op.entries[1], true));
        let gone = Entry { slot: "missing".into(), index: 0 };
        assert!(!active(&op, &gone, false));
    }

    #[test]
    fn the_opening_round_trips_as_json() {
        let types = vec![ty("ring", true)];
        let op = Opening { entries: entries(&types, |_| 2), types };
        assert_eq!(serde_json::from_slice::<Opening>(&serde_json::to_vec(&op).unwrap()).unwrap(), op);
    }

    #[test]
    fn the_data_file_declares_the_menu_the_code_uses() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../data/curios/sunrise/menu/curios.json")).unwrap();
        assert_eq!(v["slots"], SLOTS);
        assert_eq!(v["data_slots"], DATA);
        assert_eq!(v["owned_slots"].as_array().map(Vec::len), Some(SLOTS));
    }
}
