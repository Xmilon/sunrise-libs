//! The Curios screen's server side: a blockless mod menu type (`curios:curios`, `data/curios/sunrise/menu/curios.json`)
//! shaped like the vanilla player inventory: its slots are the player's own items (inventory, armour, off hand), then
//! the curio slots, all backed by one `ENTITY_ITEMS` handler of the player ([`Worn`], answered only while the player
//! has the screen open), then the crafting result and a 2x2 grid, which the handler also serves: the grid's four
//! stacks live in the screen's session (back in the player's hands when it closes) and the result is what the engine's
//! recipe matcher (`minecraft:crafting`) makes of them, taking it uses up one of each ingredient as the inventory's
//! grid does. The game's own click engine does every click and drag; the worn stacks stay in the
//! `curios:inventory` attachment (or a slot backend) and every write goes there in the click that makes it, so
//! closing, a refused click or a disconnect never loses an item.
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mod_api::{
    Capability, ENTITY_ITEMS, EntityRef, Flow, Host, HostTransaction, ItemPlace, ItemResource,
    ItemStack, MenuButtonEvent, MenuButtonValidEvent, MenuClickedEvent, MenuContainer, MenuKey,
    MenuPart, MenuRemovedEvent, MenuSlotPlace, MenuSlotRulesEvent, ModMenuOpen, Overanswered,
    RecipeInput, RecipeMatch, ResourceHandler, ServerHost, Tag, Text, TransactionContext,
    TransactionError,
};

use crate::data::SlotType;
use crate::{
    SlotContext, behaviour, decode_slot, enchanted, encode_slot, fits_slot, get_slot, load, lock,
    save, write_slot,
};

/// The menu type's id; its declaration holds `TOTAL` container slots and `DATA` data slots.
pub(crate) const MENU: &str = "curios:curios";
/// The player's own items, numbered as `ENTITY_ITEMS` numbers them: 0..36 inventory (0..9 the hotbar), 36..40
/// armour (feet to head), 40 the off hand. They are the menu's first slots.
pub(crate) const PLAYER: usize = 41;
/// Menu slots the screen gives the curios: after the player's items.
pub(crate) const SLOTS: usize = 64;
/// The crafting result, then the 2x2 grid (four slots), after the curios.
pub(crate) const RESULT: usize = PLAYER + SLOTS;
pub(crate) const GRID: usize = RESULT + 1;
/// Menu slots in all.
pub(crate) const TOTAL: usize = GRID + 4;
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
/// validators) and the curio slots in order.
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

/// The curio slots: every slot of every slot type the GUI shows, in order, as many as the menu has.
pub(crate) fn entries(types: &[SlotType], size: impl Fn(&str) -> usize) -> Vec<Entry> {
    let mut out = Vec::new();
    for t in types.iter().filter(|t| t.use_native_gui) {
        out.extend((0..size(&t.id)).map(|index| Entry {
            slot: t.id.clone(),
            index,
        }));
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
    /// The crafting grid, row by row.
    grid: [Option<ItemStack>; 4],
}

static SESSIONS: Mutex<Option<HashMap<u128, Session>>> = Mutex::new(None);

fn with_sessions<R>(f: impl FnOnce(&mut HashMap<u128, Session>) -> R) -> R {
    f(lock(&SESSIONS).get_or_insert_with(HashMap::new))
}

fn session(uuid: u128) -> Option<(Arc<Opening>, bool)> {
    with_sessions(|s| s.get(&uuid).map(|s| (s.op.clone(), s.cosmetic)))
}

fn menu_key(host: &dyn Host) -> Option<MenuKey> {
    host.menu_keys()
        .into_iter()
        .find(|k| k.id(host).is_some_and(|n| n.as_str() == MENU))
}

fn live_menu(host: &dyn ServerHost, uuid: u128, window: i32) -> Option<mod_api::MenuRef> {
    let menu = host.player(uuid)?.container_menu(host)?;
    (menu.container_id(host) == Some(window)).then_some(menu)
}

/// Backs the menu's first slots with the player's `ENTITY_ITEMS`: their own items, then the curios ([`Worn`]). Backing
/// again after a view change shows the other stacks.
fn back(host: &mut dyn ServerHost, uuid: u128, menu: mod_api::MenuRef, op: &Opening) -> bool {
    let Some(player) = host.player(uuid) else {
        return false;
    };
    let entity = player.entity();
    let places = (0..TOTAL)
        .map(|slot| MenuSlotPlace::EntityItems { entity, slot })
        .collect();
    match menu.back_slots(host, places) {
        Ok(()) => true,
        Err(e) => {
            log::warn!("[curios] could not back the menu's slots: {e:?}");
            false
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
        .map(|t| {
            (
                t.id.clone(),
                match crate::backend(&t.id) {
                    Some(b) => b.len(host_ro(host), uuid),
                    None => decode_slot(&raw, &t.id).stacks.len(),
                },
            )
        })
        .collect();
    let op = Arc::new(Opening {
        entries: entries(&types, |id| sizes.get(id).copied().unwrap_or(0)),
        types,
    });
    let mut data = vec![0; DATA];
    for (i, e) in op.entries.iter().enumerate() {
        data[1 + i] = decode_slot(&raw, &e.slot)
            .renders
            .get(e.index)
            .copied()
            .unwrap_or(true) as i32;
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
    // The session first: backing the slots asks the player's handler, which answers only while there is one.
    with_sessions(|s| {
        s.insert(
            uuid,
            Session {
                window,
                op: op.clone(),
                cosmetic: false,
                grid: Default::default(),
            },
        )
    });
    if !back(host, uuid, menu, &op) {
        with_sessions(|s| s.remove(&uuid));
        menu.close_container(host);
    }
}

fn host_ro(host: &mut dyn ServerHost) -> &mut dyn Host {
    host
}

/// What the crafting grid held goes back to the player (the game does the same for its own grids).
fn give_back(host: &mut dyn ServerHost, uuid: u128, grid: [Option<ItemStack>; 4]) {
    if let Some(player) = host.player(uuid) {
        for stack in grid.into_iter().flatten() {
            crate::give(host, player, stack);
        }
    }
}

/// Closes the player's open Curios menu, if one is open: its slots may no longer match what they wear.
pub(crate) fn close_for(host: &mut dyn ServerHost, uuid: u128) {
    let Some((window, grid)) = with_sessions(|s| s.remove(&uuid).map(|s| (s.window, s.grid)))
    else {
        return;
    };
    give_back(host, uuid, grid);
    if let Some(menu) = live_menu(&*host, uuid, window) {
        menu.close_container(host);
    }
}

/// Whether `stack` may go in curio slot `e`, as the slot rules and the handler's capacity both say.
fn may_place(
    host: &dyn Host,
    op: &Opening,
    e: &Entry,
    cosmetic: bool,
    uuid: u128,
    stack: &ItemStack,
) -> bool {
    let Some(t) = op.slot_type(e) else {
        return false;
    };
    let ctx = SlotContext {
        slot: e.slot.clone(),
        index: e.index as u32,
        entity: uuid,
        cosmetic,
    };
    let owner = crate::backend(&e.slot).filter(|_| !cosmetic);
    owner
        .as_ref()
        .is_none_or(|o| o.accepts(host, uuid, e.index, stack))
        && fits_slot(host, &op.types, t, stack)
        && (cosmetic || behaviour(stack).is_none_or(|b| b.can_equip(&ctx, stack)))
}

/// Whether the stack in curio slot `e` may be taken out by hand.
fn may_pickup(host: &dyn Host, e: &Entry, cosmetic: bool, uuid: u128, stack: &ItemStack) -> bool {
    if cosmetic {
        return true;
    }
    let ctx = SlotContext {
        slot: e.slot.clone(),
        index: e.index as u32,
        entity: uuid,
        cosmetic,
    };
    crate::backend(&e.slot).is_none_or(|o| o.can_take(host, uuid, e.index, stack))
        && !(enchanted(stack, "minecraft:binding_curse")
            || behaviour(stack).is_some_and(|b| !b.can_unequip(&ctx, stack)))
}

/// The slot rules of the curio slots, as the server and the predicting client both ask them: what a slot takes and gives.
pub(crate) fn rules(
    host: &dyn Host,
    op: &Opening,
    cosmetic: bool,
    uuid: u128,
    event: &mut MenuSlotRulesEvent<'_>,
) {
    let Some(k) = event.slot.checked_sub(PLAYER).filter(|&k| k < SLOTS) else {
        return;
    };
    let Some(e) = op.entries.get(k).filter(|e| active(op, e, cosmetic)) else {
        event.may_place = false;
        event.may_pickup = false;
        return;
    };
    if event.may_place {
        event.may_place = may_place(host, op, e, cosmetic, uuid, event.stack);
    }
    if event.may_pickup {
        event.may_pickup = may_pickup(host, e, cosmetic, uuid, event.stack);
    }
}

// ---- the player's handler while the screen is open ----

thread_local! {
    /// Set while a click of ours takes the crafted stack: the game's own probes of the result take nothing.
    static TAKING: Cell<bool> = const { Cell::new(false) };
    /// Set while the provider asks for the game's own handler, so that its own ask finds no answer from itself.
    static ASKING: Cell<bool> = const { Cell::new(false) };
}

/// The player's items as the game answers them, and after them the curio slots of their open Curios screen
/// (`PLAYER + k` is the screen's `k`th curio slot, in its current view).
struct Worn {
    game: Capability<dyn ResourceHandler<ItemResource>>,
    uuid: u128,
    op: Arc<Opening>,
    cosmetic: bool,
}

pub(crate) fn provide(
    host: &mut dyn ServerHost,
    entity: EntityRef,
) -> Option<Box<dyn ResourceHandler<ItemResource>>> {
    let uuid = entity.uuid(host)?;
    let (op, cosmetic) = session(uuid)?;
    if ASKING.replace(true) {
        return None;
    }
    let game = entity.capability(host, &ENTITY_ITEMS, ());
    ASKING.set(false);
    Some(Box::new(Worn {
        game: game?,
        uuid,
        op,
        cosmetic,
    }))
}

fn max_stack(host: &dyn Host, resource: &ItemResource) -> u32 {
    let id = mod_api::ComponentId::new("minecraft:max_stack_size").expect("a component id");
    match resource.value(host, &id) {
        Some(Tag::Int(n)) => u32::try_from(n).unwrap_or(0),
        _ => 0,
    }
}

impl Worn {
    /// The curio slot behind handler index `index` while it is in use in this view.
    fn entry(&self, index: usize) -> Option<&Entry> {
        self.op
            .entries
            .get(index.checked_sub(PLAYER)?)
            .filter(|e| active(&self.op, e, self.cosmetic))
    }

    fn grid(&self) -> [Option<ItemStack>; 4] {
        with_sessions(|s| s.get(&self.uuid).map(|s| s.grid.clone())).unwrap_or_default()
    }

    fn set_grid(&self, cell: usize, stack: Option<ItemStack>) {
        with_sessions(|s| {
            if let Some(s) = s.get_mut(&self.uuid) {
                s.grid[cell] = stack;
            }
        });
    }

    /// What the grid makes now, by the engine's `minecraft:crafting` matcher.
    fn crafted(&self, host: &mut dyn ServerHost) -> Option<RecipeMatch> {
        let level = host.player(self.uuid)?.entity().level(&*host)?;
        let input = RecipeInput::Crafting {
            width: 2,
            height: 2,
            slots: self.grid().to_vec(),
        };
        level
            .recipe_for(
                &*host,
                &mod_api::Identifier::parse("minecraft:crafting").ok()?,
                &input,
            )
            .ok()
            .flatten()
    }

    /// Takes the crafted stack: one of each ingredient is used up and what a recipe leaves behind (a bucket) stays in
    /// its cell, or goes to the player when the cell holds something else.
    fn take_crafted(&self, host: &mut dyn ServerHost, made: &RecipeMatch) {
        let grid = self.grid();
        for (i, cell) in grid.into_iter().enumerate() {
            let Some(cell) = cell else {
                continue;
            };
            let mut now = cell.shrink(1);
            if let Some(left) = made.remainders.get(i).cloned().flatten() {
                match now {
                    None => now = Some(left),
                    Some(ref mut n) if n.same_item(&left) => {
                        let _ = n.set_count(n.count() + left.count());
                    }
                    Some(_) => {
                        if let Some(player) = host.player(self.uuid) {
                            crate::give(host, player, left);
                        }
                    }
                }
            }
            self.set_grid(i, now);
        }
    }

    fn stack(&self, host: &mut dyn ServerHost, e: &Entry) -> Option<ItemStack> {
        let raw = load(host, self.uuid);
        get_slot(host, self.uuid, &raw, &e.slot, e.index, self.cosmetic)
            .ok()
            .flatten()
    }
}

impl ResourceHandler<ItemResource> for Worn {
    fn size(&self, _: &mut dyn ServerHost) -> usize {
        TOTAL
    }

    fn resource(&self, host: &mut dyn ServerHost, index: usize) -> Option<ItemResource> {
        if index < PLAYER {
            return self.game.resource(host, index);
        }
        if index >= RESULT {
            let stack = if index == RESULT {
                self.crafted(host)?.output
            } else {
                self.grid().get(index - GRID)?.clone()?
            };
            return Some(ItemResource::of(&stack));
        }
        let e = self.entry(index)?;
        self.stack(host, e).map(|s| ItemResource::of(&s))
    }

    fn amount(&self, host: &mut dyn ServerHost, index: usize) -> u32 {
        if index < PLAYER {
            return self.game.amount(host, index);
        }
        if index == RESULT {
            return self.crafted(host).map_or(0, |m| m.output.count());
        }
        if index >= GRID {
            return self
                .grid()
                .get(index - GRID)
                .cloned()
                .flatten()
                .map_or(0, |s| s.count());
        }
        let Some(e) = self.entry(index) else {
            return 0;
        };
        self.stack(host, e).map_or(0, |s| s.count())
    }

    fn capacity(
        &self,
        host: &mut dyn ServerHost,
        index: usize,
        resource: Option<&ItemResource>,
    ) -> u32 {
        if index < PLAYER {
            return self.game.capacity(host, index, resource);
        }
        if index >= RESULT {
            return if index == RESULT || index >= TOTAL {
                0
            } else {
                resource.map_or(u32::MAX, |r| max_stack(&*host, r))
            };
        }
        let Some(e) = self.entry(index) else {
            return 0;
        };
        match resource {
            None => u32::MAX,
            Some(r) => match r.to_stack(1) {
                Some(s) if may_place(&*host, &self.op, e, self.cosmetic, self.uuid, &s) => {
                    max_stack(&*host, r)
                }
                _ => 0,
            },
        }
    }

    fn insert_at(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        if index < PLAYER {
            return self.game.insert_at(host, tx, index, resource, amount);
        }
        if !host.transaction_matches(Some(tx)) {
            return Err(TransactionError::InvalidContext);
        }
        if index >= GRID {
            let cell = index - GRID;
            let held = match self.grid().get(cell).cloned() {
                None => return Ok(0),
                Some(None) => 0,
                Some(Some(h)) if resource.matches(&h) => h.count(),
                Some(Some(_)) => return Ok(0),
            };
            let room = amount.min(max_stack(&*host, resource).saturating_sub(held));
            if let Some(stack) = (room > 0).then(|| resource.to_stack(held + room)).flatten() {
                self.set_grid(cell, Some(stack));
                return Ok(room);
            }
            return Ok(0);
        }
        let Some(e) = self.entry(index) else {
            return Ok(0);
        };
        let held = match self.stack(host, e) {
            None => 0,
            Some(h) if resource.matches(&h) => h.count(),
            Some(_) => return Ok(0),
        };
        let room = amount.min(
            self.capacity(host, index, Some(resource))
                .saturating_sub(held),
        );
        let Some(stack) = (room > 0).then(|| resource.to_stack(held + room)).flatten() else {
            return Ok(0);
        };
        // shortcut: the write is not journaled, so a transaction that aborts after it keeps the stack; the click
        // engine asks the slot rules first, so only an unforeseen refusal could.
        Ok(
            if write_slot(
                host,
                self.uuid,
                &e.slot,
                e.index,
                self.cosmetic,
                Some(stack),
                true,
            ) {
                room
            } else {
                0
            },
        )
    }

    fn extract_at(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        index: usize,
        resource: &ItemResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        if index < PLAYER {
            return self.game.extract_at(host, tx, index, resource, amount);
        }
        if !host.transaction_matches(Some(tx)) {
            return Err(TransactionError::InvalidContext);
        }
        if index == RESULT {
            // The result comes whole or not at all, and only to a click of ours (see `take_result`).
            let Some(made) = self
                .crafted(host)
                .filter(|_| TAKING.get())
                .filter(|m| resource.matches(&m.output) && amount >= m.output.count())
            else {
                return Ok(0);
            };
            self.take_crafted(host, &made);
            return Ok(made.output.count());
        }
        if index >= GRID {
            let cell = index - GRID;
            let Some(held) = self
                .grid()
                .get(cell)
                .cloned()
                .flatten()
                .filter(|h| resource.matches(h))
            else {
                return Ok(0);
            };
            let took = amount.min(held.count());
            self.set_grid(cell, held.shrink(took));
            return Ok(took);
        }
        let Some(e) = self.entry(index) else {
            return Ok(0);
        };
        let Some(held) = self.stack(host, e).filter(|h| resource.matches(h)) else {
            return Ok(0);
        };
        let took = amount.min(held.count());
        let rest = held.shrink(took);
        Ok(
            if write_slot(host, self.uuid, &e.slot, e.index, self.cosmetic, rest, true) {
                took
            } else {
                0
            },
        )
    }

    fn insert(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        resource: &ItemResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        self.game.insert(host, tx, resource, amount)
    }

    fn extract(
        &self,
        host: &mut dyn ServerHost,
        tx: &TransactionContext,
        resource: &ItemResource,
        amount: u32,
    ) -> Result<u32, TransactionError<Overanswered>> {
        self.game.extract(host, tx, resource, amount)
    }
}

// ---- shift-click ----

/// Where a shift-clicked stack goes, in the order tried (the vanilla inventory's rules, with the curio slots after the
/// armour and off hand): from the player's own slots and the curios into armour, off hand, the curios, then the
/// inventory and hotbar the other way round; from the armour, off hand, curios and crafting grid into the inventory.
/// The crafting result is the game's own.
fn quick_targets(
    host: &dyn Host,
    op: &Opening,
    cosmetic: bool,
    from: usize,
    stack: &ItemStack,
) -> Vec<usize> {
    let main = 9..36;
    let hotbar = 0..9;
    let inventory = || main.clone().chain(hotbar.clone());
    let curios = || {
        (PLAYER..PLAYER + op.entries.len())
            .filter(|&i| active(op, &op.entries[i - PLAYER], cosmetic))
    };
    if from < 36 {
        let equip = ItemResource::of(stack).equippable_slot(host);
        let armour = match equip.as_deref() {
            Some("feet") => Some(36),
            Some("legs") => Some(37),
            Some("chest") => Some(38),
            Some("head") => Some(39),
            _ => None,
        };
        let mut out: Vec<usize> = armour.into_iter().collect();
        if equip.as_deref() == Some("offhand") {
            out.push(40);
        }
        out.extend(curios());
        out.extend(if from < 9 {
            main.collect::<Vec<_>>()
        } else {
            hotbar.collect()
        });
        out
    } else if (36..=RESULT).contains(&from) || (GRID..TOTAL).contains(&from) {
        inventory().collect()
    } else {
        Vec::new()
    }
}

/// Moves what slot `from` holds into `targets` as `AbstractContainerMenu.moveItemStackTo` does: onto the same item first,
/// then into empty slots, each under its own rules, atomically.
fn move_to(host: &mut dyn ServerHost, menu: mod_api::MenuRef, from: usize, targets: &[usize]) {
    let src = ItemPlace::MenuSlot { menu, slot: from };
    let Some(resource) = src.resource(host) else {
        return;
    };
    let mut left = src.amount(host);
    let _ = host.transaction(|host, tx| {
        for into_empty in [false, true] {
            for &t in targets.iter().filter(|&&t| t != from) {
                if left == 0 {
                    break;
                }
                let place = ItemPlace::MenuSlot { menu, slot: t };
                if place.resource(host).is_none() != into_empty {
                    continue;
                }
                let moved = place.insert(host, tx, &resource, left).map_err(|_| ())?;
                if moved > 0 {
                    if src.extract(host, tx, &resource, moved).map_err(|_| ())? != moved {
                        return Err(());
                    }
                    left -= moved;
                }
            }
        }
        Ok(())
    });
}

/// A click on the result: the whole crafted stack to the cursor when it is empty or holds the same item with room.
fn take_result(host: &mut dyn ServerHost, menu: mod_api::MenuRef) {
    let place = ItemPlace::MenuSlot { menu, slot: RESULT };
    let (Some(resource), amount) = (place.resource(host), place.amount(host)) else {
        return;
    };
    let cursor = menu.cursor();
    let room = match cursor.with_stack(host, |s| s.project()).flatten() {
        None => true,
        Some(c) => resource.matches(&c) && c.count() + amount <= max_stack(&*host, &resource),
    };
    if !room {
        return;
    }
    TAKING.set(true);
    let _ = host.transaction(|host, tx| {
        let got = place.extract(host, tx, &resource, amount).map_err(|_| ())?;
        cursor
            .insert(host, tx, &resource, got)
            .map(|_| ())
            .map_err(|_| ())
    });
    TAKING.set(false);
}

pub(crate) struct CuriosMenu;

#[mod_api::sunrise_part]
impl MenuPart for CuriosMenu {
    fn menu_slot_rules(&self, host: &dyn Host, event: &mut MenuSlotRulesEvent<'_>) {
        if event.container != MenuContainer::Main {
            return;
        }
        let Some(uuid) = event.context.player else {
            return;
        };
        // The server's session when this process has one for the player, else the client's own screen.
        match session(uuid).or_else(|| crate::ui::view()) {
            Some((op, cosmetic)) => rules(host, &op, cosmetic, uuid, event),
            None if event.slot >= PLAYER && event.slot < RESULT => {
                event.may_place = false;
                event.may_pickup = false;
            }
            None => {}
        }
    }

    /// Shift-click: the game routes nothing in a menu whose slots are all backed, so the vanilla inventory's rules are here.
    fn menu_clicked(&self, host: &mut dyn ServerHost, event: &mut MenuClickedEvent<'_>) -> Flow {
        if event.mode == 0 && event.slot == RESULT as i32 {
            if let Some(menu) = live_menu(&*host, event.uuid, event.window)
                .filter(|_| session(event.uuid).is_some())
            {
                take_result(host, menu);
                if let Some((op, _)) = session(event.uuid) {
                    // The grid changed behind the game's back: backing again shows it.
                    back(host, event.uuid, menu, &op);
                }
            }
            return Flow::Cancel;
        }
        if event.mode != 1 {
            return Flow::Continue;
        }
        let Some((op, cosmetic)) = session(event.uuid) else {
            return Flow::Continue;
        };
        let Some(menu) = live_menu(&*host, event.uuid, event.window) else {
            return Flow::Continue;
        };
        let Ok(from) = usize::try_from(event.slot) else {
            return Flow::Continue;
        };
        if from >= TOTAL {
            return Flow::Continue;
        }
        let place = ItemPlace::MenuSlot { menu, slot: from };
        let Some(stack) = place.with_stack(host, |s| s.project()).flatten() else {
            return Flow::Cancel;
        };
        let targets = quick_targets(&*host, &op, cosmetic, from, &stack);
        // The result is crafted again for as long as it fits, as the game does.
        for _ in 0..if from == RESULT { 64 } else { 1 } {
            TAKING.set(true);
            move_to(host, menu, from, &targets);
            TAKING.set(false);
            if from != RESULT
                || place
                    .with_stack(host, |s| s.project())
                    .flatten()
                    .is_none_or(|s| !s.same_item(&stack))
            {
                break;
            }
        }
        if from == RESULT {
            back(host, event.uuid, menu, &op);
        }
        Flow::Cancel
    }

    fn menu_button_valid(&self, _host: &dyn Host, event: &mut MenuButtonValidEvent<'_>) -> Flow {
        if event.id == BUTTON_COSMETIC || (0..SLOTS as i32).contains(&event.id) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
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
            back(host, uuid, menu, &op);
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

    /// The worn stacks are already in the attachment; the crafting grid goes back to the player.
    fn menu_removed(&self, host: &mut dyn ServerHost, event: &mut MenuRemovedEvent<'_>) {
        let gone = with_sessions(|s| {
            if s.get(&event.uuid).is_some_and(|s| s.window == event.window) {
                s.remove(&event.uuid)
            } else {
                None
            }
        });
        if let Some(s) = gone {
            give_back(host, event.uuid, s.grid);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ty(id: &str, cosmetic: bool) -> SlotType {
        crate::data::merge_slots([(
            format!("curios:{id}").as_str(),
            if cosmetic {
                r#"{"add_cosmetic": true}"#
            } else {
                "{}"
            },
        )])
        .remove(id)
        .unwrap()
    }

    #[test]
    fn entries_follow_the_types_and_stop_at_the_menu_size() {
        let types = vec![ty("head", false), ty("ring", true)];
        let e = entries(&types, |id| if id == "ring" { 2 } else { 1 });
        assert_eq!(
            e.iter()
                .map(|e| (e.slot.as_str(), e.index))
                .collect::<Vec<_>>(),
            [("head", 0), ("ring", 0), ("ring", 1)]
        );
        assert_eq!(entries(&types, |_| 100).len(), SLOTS);
        assert!(entries(&types, |_| 0).is_empty());
    }

    #[test]
    fn the_cosmetic_view_has_only_the_cosmetic_types() {
        let types = vec![ty("head", false), ty("ring", true)];
        let op = Opening {
            entries: entries(&types, |_| 1),
            types,
        };
        assert!(active(&op, &op.entries[0], false) && !active(&op, &op.entries[0], true));
        assert!(active(&op, &op.entries[1], true));
        let gone = Entry {
            slot: "missing".into(),
            index: 0,
        };
        assert!(!active(&op, &gone, false));
    }

    #[test]
    fn the_opening_round_trips_as_json() {
        let types = vec![ty("ring", true)];
        let op = Opening {
            entries: entries(&types, |_| 2),
            types,
        };
        assert_eq!(
            serde_json::from_slice::<Opening>(&serde_json::to_vec(&op).unwrap()).unwrap(),
            op
        );
    }

    #[test]
    fn the_data_file_declares_the_menu_the_code_uses() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../data/curios/sunrise/menu/curios.json")).unwrap();
        assert_eq!(v["slots"], TOTAL);
        assert_eq!(v["data_slots"], DATA);
        assert!(v.get("crafting").is_none() && v.get("owned_slots").is_none());
        assert_eq!(v["player_inventory"], false);
    }
}
