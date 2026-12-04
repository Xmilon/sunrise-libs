#![deny(unsafe_code)]
//! Curios API (TheIllusiveC4, LGPL-3.0-or-later) for Sunrise: data-driven accessory slots for players, written from
//! Curios' public docs and data files on Sunrise's typed mod API (no `[[native.mixin]]`, no game module).
//!
//! - Slot types come from `data/<ns>/curios/slots/<id>.json`, the slots an entity gets from
//!   `data/<ns>/curios/entities/*.json` ([`data`]); an item fits a slot by the item tag `#curios:<id>`
//!   (`#curios:curio`: any slot). Both are read again with the data packs (`/reload`).
//! - The worn stacks are the synced player attachment `curios:inventory`: a compound of slot id ->
//!   `{stacks: [...], cosmetics: [...], renders: [...]}` (an empty slot is an empty compound), saved with the player,
//!   kept through death (the death rules take out what drops) and synced to the player and to who sees them.
//! - The UI: Curios' button on the player's inventory screen (or G) asks the server to open the Curios screen, a mod
//!   menu ([`menu`], [`ui`]) laid out as the vanilla inventory (armour, player, off hand, 2x2 crafting) with the curio
//!   slots in a panel left of it; its slots are backed by the player's items handler, the game's own click engine
//!   does every click and shift-click, and each change is written to the attachment in the same click.
//! - Mods depending on `curios` use [`CuriosApi`], [`register_curio_item`], [`register_renderer`],
//!   [`register_slot_backend`] and the events [`CurioChange`], [`CurioCanEquip`], [`CurioDrops`] and [`SlotModifiers`].
pub mod data;
pub mod inventory;
mod menu;
mod ui;

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, RwLock};

pub use data::{DropRule, SlotType};
use inventory::{Fate, Stored};
use mod_api::Event as _;
use mod_api::{
    AddServerReloadListenersEvent, AttachmentCodec, AttachmentDescriptor, AttachmentSyncCodec, AttachmentKey,
    AttributeModifier, AttributeOperation, BlockEntityDrawContext, ClientHost, ClientTickPostEvent,
    Compound, EndermanAngerEvent, EntityRenderLayer, EntityRenderState, FileToIdConverter, Flow,
    FrameModel, Hand, Holder, Hooks, Host, HostSide, IPayloadContext, IPayloadHandler, Identifier,
    InputKeyEvent, InteractionResult, ItemKey, ItemResource, ItemStack, ItemTooltipEvent,
    KeyAction, KeyRegistration, LayerTarget, LivingDeathEvent, PayloadBytes, PayloadHandleError,
    PayloadId, PlayerLoggedInEvent, PlayerModel, PlayerRef, PlayerRespawnedEvent,
    RegisterEntityLayersEvent, Registrar, RegistrationContext, ReloadContext, ReloadResourceError,
    RenderPlayerPreEvent, RightClickItemEvent, ScreenInitPostEvent, ServerHost,
    ServerReloadContext, ServerReloadListener, ServerTickEvent, ServerTickPhase, StockLayerDraw,
    Tag, TagsUpdateCause, TagsUpdatedEvent,
};

/// The id of the worn-stacks attachment.
pub const INVENTORY_ID: &str = "curios:inventory";
const OPEN: &str = "curios:open";
const SLOTS: &str = "curios:slots";
const KEY: &str = "open_desc";

// ---- the public API ----

/// Where a curio is: its slot type, its index in that type, whose it is and whether it is the cosmetic slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotContext {
    pub slot: String,
    pub index: u32,
    /// The wearing player's UUID.
    pub entity: u128,
    pub cosmetic: bool,
}

/// What an item does as a curio (Curios' `ICurioItem`). Every method has the default of an item with no behaviour.
pub trait CurioBehaviour: Send + Sync {
    /// Each server tick while worn (not in a cosmetic slot).
    fn curio_tick(&self, _host: &mut dyn ServerHost, _slot: &SlotContext, _stack: &ItemStack) {}
    /// Put on: `previous` is what the slot held.
    fn on_equip(
        &self,
        _host: &mut dyn ServerHost,
        _slot: &SlotContext,
        _previous: Option<&ItemStack>,
        _stack: &ItemStack,
    ) {
    }
    /// Taken off: `next` is what the slot holds now.
    fn on_unequip(
        &self,
        _host: &mut dyn ServerHost,
        _slot: &SlotContext,
        _next: Option<&ItemStack>,
        _stack: &ItemStack,
    ) {
    }
    fn can_equip(&self, _slot: &SlotContext, _stack: &ItemStack) -> bool {
        true
    }
    fn can_unequip(&self, _slot: &SlotContext, _stack: &ItemStack) -> bool {
        true
    }
    /// Attribute modifiers while worn: `(attribute id, modifier)`. The attribute `curios:<slot id>` adds or removes
    /// slots of that type (the amount, rounded; Curios' slot modifiers); any other is put on the wearer.
    fn attribute_modifiers(
        &self,
        _slot: &SlotContext,
        _stack: &ItemStack,
    ) -> Vec<(String, AttributeModifier)> {
        Vec::new()
    }
    /// Whether a right click with the item wears it in the first empty slot that takes it.
    fn can_equip_from_use(&self, _slot: &SlotContext, _stack: &ItemStack) -> bool {
        true
    }
    /// The item's own death rule; DEFAULT leaves it to the slot type.
    fn drop_rule(&self, _slot: &SlotContext, _stack: &ItemStack) -> DropRule {
        DropRule::Default
    }
    fn fortune_level(&self, _slot: &SlotContext, _stack: &ItemStack) -> u32 {
        0
    }
    fn looting_level(&self, _slot: &SlotContext, _stack: &ItemStack) -> u32 {
        0
    }
    fn make_piglins_neutral(&self, _slot: &SlotContext, _stack: &ItemStack) -> bool {
        false
    }
    fn can_walk_on_powdered_snow(&self, _slot: &SlotContext, _stack: &ItemStack) -> bool {
        false
    }
    /// Whether endermen ignore the wearer's stare.
    fn is_ender_mask(&self, _slot: &SlotContext, _stack: &ItemStack) -> bool {
        false
    }
}

/// Draws a worn curio on the player model (Curios' `ICurioRenderer`), as an entity layer: `draw` starts in the
/// player's frame (at the feet, turned with the body), `model` is the posed player model.
pub trait CurioRenderer: Send + Sync {
    fn render(
        &self,
        stack: &ItemStack,
        slot: &SlotContext,
        entity: &EntityRenderState,
        model: Option<&dyn FrameModel>,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String>;
}

/// Owns the stacks of one slot type instead of `curios:inventory` (a compat mod keeping them in its own storage).
/// The UI, the rules and the events treat its slots as any other.
pub trait SlotBackend: Send + Sync {
    fn len(&self, host: &mut dyn Host, player: u128) -> usize;
    fn get(&self, host: &mut dyn Host, player: u128, index: usize) -> Option<ItemStack>;
    /// Writes a slot; false when refused.
    fn set(
        &self,
        host: &mut dyn ServerHost,
        player: u128,
        index: usize,
        stack: Option<ItemStack>,
    ) -> bool;
    /// Whether `stack` may be put in slot `index` by hand in the Curios screen, which asks before a click.
    fn accepts(&self, _host: &dyn Host, _player: u128, _index: usize, _stack: &ItemStack) -> bool {
        true
    }
    /// Whether the stack in slot `index` may be taken out by hand in the Curios screen.
    fn can_take(&self, _host: &dyn Host, _player: u128, _index: usize, _stack: &ItemStack) -> bool {
        true
    }
}

type Registry<K, V> = RwLock<Option<HashMap<K, V>>>;
static BEHAVIOURS: Registry<ItemKey, Arc<dyn CurioBehaviour>> = RwLock::new(None);
static RENDERERS: Registry<ItemKey, Arc<dyn CurioRenderer>> = RwLock::new(None);
static BACKENDS: Registry<String, Arc<dyn SlotBackend>> = RwLock::new(None);

fn read<K: std::hash::Hash + Eq, V: Clone>(r: &Registry<K, V>, k: &K) -> Option<V> {
    r.read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .get(k)
        .cloned()
}

fn any<K, V>(r: &Registry<K, V>) -> bool {
    r.read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|m| !m.is_empty())
}

fn insert<K: std::hash::Hash + Eq, V>(r: &Registry<K, V>, k: K, v: V) {
    r.write()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(k, v);
}

/// Gives `item` a curio behaviour (Curios' `CuriosApi.registerCurio`); the last registration wins.
pub fn register_curio_item(item: ItemKey, behaviour: impl CurioBehaviour + 'static) {
    insert(&BEHAVIOURS, item, Arc::new(behaviour));
}

/// Draws `item` on the player while worn with its render toggle on (Curios' `CuriosRendererRegistry.register`).
pub fn register_renderer(item: ItemKey, renderer: impl CurioRenderer + 'static) {
    insert(&RENDERERS, item, Arc::new(renderer));
}

/// Hands slot type `slot`'s stacks to `backend`.
pub fn register_slot_backend(slot: &str, backend: Box<dyn SlotBackend>) {
    insert(&BACKENDS, slot.to_owned(), Arc::from(backend));
}

pub(crate) fn backend(slot: &str) -> Option<Arc<dyn SlotBackend>> {
    read(&BACKENDS, &slot.to_owned())
}

fn behaviour(stack: &ItemStack) -> Option<Arc<dyn CurioBehaviour>> {
    read(&BEHAVIOURS, &stack.item())
}

/// A curio slot was written (Curios' `CurioChangeEvent`).
#[derive(mod_api::Event)]
#[event(id = "curios:change", side = server)]
#[non_exhaustive]
pub struct CurioChange {
    pub entity: u128,
    pub slot: String,
    pub index: u32,
    pub from: Option<ItemStack>,
    pub to: Option<ItemStack>,
}

/// Whether a stack may go in a slot, after its tags and behaviour said yes (Curios' `CurioCanEquipEvent`): set
/// `allowed` to change the answer.
#[derive(mod_api::Event)]
#[event(id = "curios:can_equip", side = server)]
#[non_exhaustive]
pub struct CurioCanEquip {
    pub entity: u128,
    pub slot: String,
    pub index: u32,
    pub stack: ItemStack,
    pub allowed: bool,
}

/// The curios a player drops on death (Curios' `DropRulesEvent`/`CurioDropsEvent`): edit `drops`, or cancel and
/// nothing is dropped (the stacks are still taken off).
#[derive(mod_api::Event)]
#[event(id = "curios:drops", side = server, cancellable)]
#[non_exhaustive]
pub struct CurioDrops {
    pub entity: u128,
    pub drops: Vec<ItemStack>,
    pub cancelled: bool,
}

/// How many slots of a type a player has: `base` from the data, `amount` added by worn items; change `amount`.
#[derive(mod_api::Event)]
#[event(id = "curios:slot_modifiers", side = server)]
#[non_exhaustive]
pub struct SlotModifiers {
    pub entity: u128,
    pub slot: String,
    pub base: u32,
    pub amount: i32,
}

/// A worn stack and where it is.
#[derive(Clone, Debug)]
pub struct SlotResult {
    pub slot: SlotContext,
    pub stack: ItemStack,
}

/// Reads a player's curios (Curios' `CuriosApi.getCuriosInventory`).
pub struct CuriosApi;

impl CuriosApi {
    /// The curios of the player `entity` (a UUID), or None when the player has no slots or isn't loaded here.
    pub fn inventory(host: &mut dyn Host, entity: u128) -> Option<CuriosInventory> {
        let key = inv_key()?;
        let raw = key
            .get_existing(host, Holder::Player(entity), |c| c.cloned())
            .ok()
            .flatten()?;
        let order: Vec<String> = slot_order(&raw);
        let ids: Vec<&str> = order.iter().map(String::as_str).collect();
        let reader: &mut dyn Host = host;
        let slots = inventory::gather(
            &ids,
            |id| {
                decode_slot(&raw, id)
                    .stacks
                    .iter()
                    .map(|c| c.as_ref().and_then(|c| ItemStack::from_nbt(&*reader, c)))
                    .collect()
            },
            |_| None,
        );
        // Backends are asked after, with the host free again.
        let slots = slots
            .into_iter()
            .map(|(id, stacks)| match read(&BACKENDS, &id) {
                Some(b) => {
                    let n = b.len(host, entity);
                    let s = (0..n).map(|i| b.get(host, entity, i)).collect();
                    (id, s)
                }
                None => (id, stacks),
            })
            .collect();
        Some(CuriosInventory { entity, slots })
    }
}

/// A player's curios as read: slot types in GUI order, each with its stacks.
#[derive(Clone, Debug)]
pub struct CuriosInventory {
    entity: u128,
    slots: Vec<(String, Vec<Option<ItemStack>>)>,
}

impl CuriosInventory {
    /// The slot type ids, in GUI order.
    pub fn slots(&self) -> impl Iterator<Item = &str> {
        self.slots.iter().map(|(id, _)| id.as_str())
    }

    pub fn stacks(&self, id: &str) -> &[Option<ItemStack>] {
        self.slots
            .iter()
            .find(|(s, _)| s == id)
            .map_or(&[], |(_, v)| v.as_slice())
    }

    pub fn slot_count(&self, id: &str) -> usize {
        self.stacks(id).len()
    }

    fn results(&self) -> impl Iterator<Item = SlotResult> + '_ {
        self.slots.iter().flat_map(move |(id, v)| {
            v.iter().enumerate().filter_map(move |(i, s)| {
                Some(SlotResult {
                    slot: SlotContext {
                        slot: id.clone(),
                        index: i as u32,
                        entity: self.entity,
                        cosmetic: false,
                    },
                    stack: s.clone()?,
                })
            })
        })
    }

    pub fn find_first(&self, mut predicate: impl FnMut(&ItemStack) -> bool) -> Option<SlotResult> {
        self.results().find(|r| predicate(&r.stack))
    }

    pub fn find_all(&self, mut predicate: impl FnMut(&ItemStack) -> bool) -> Vec<SlotResult> {
        self.results().filter(|r| predicate(&r.stack)).collect()
    }

    pub fn is_equipped(&self, item: ItemKey) -> bool {
        self.find_first(|s| s.item() == item).is_some()
    }

    /// Writes slot `index` of `id` (a backend's, or the attachment, synced), with the equip and unequip callbacks
    /// and [`CurioChange`]; false when there is no such slot.
    pub fn set_stack(
        &mut self,
        host: &mut dyn ServerHost,
        id: &str,
        index: usize,
        stack: Option<ItemStack>,
    ) -> bool {
        if index >= self.slot_count(id)
            || !write_slot(host, self.entity, id, index, false, stack.clone(), false)
        {
            return false;
        }
        if let Some((_, v)) = self.slots.iter_mut().find(|(s, _)| s == id) {
            v[index] = stack;
        }
        true
    }
}

// ---- storage ----

static INV: RwLock<Option<AttachmentKey<Compound>>> = RwLock::new(None);

fn inv_key() -> Option<AttachmentKey<Compound>> {
    INV.read().unwrap_or_else(|e| e.into_inner()).clone()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn list(t: Option<&Tag>) -> &[Tag] {
    match t {
        Some(Tag::List(l)) => l,
        _ => &[],
    }
}

/// One slot type's entry of the attachment; an empty compound is an empty slot.
pub(crate) fn decode_slot(raw: &Compound, id: &str) -> Stored<Compound> {
    let Some(Tag::Compound(c)) = raw.get(&id.into()) else {
        return Stored::default();
    };
    let stacks = |k: &str| -> Vec<Option<Compound>> {
        list(c.get(&k.into()))
            .iter()
            .map(|t| match t {
                Tag::Compound(s) if !s.is_empty() => Some(s.clone()),
                _ => None,
            })
            .collect()
    };
    Stored {
        stacks: stacks("stacks"),
        cosmetics: stacks("cosmetics"),
        renders: list(c.get(&"renders".into()))
            .iter()
            .map(|t| !matches!(t, Tag::Byte(0)))
            .collect(),
    }
}

pub(crate) fn encode_slot(s: &Stored<Compound>) -> Tag {
    let l = |v: &[Option<Compound>]| {
        Tag::List(
            v.iter()
                .map(|c| Tag::Compound(c.clone().unwrap_or_default()))
                .collect(),
        )
    };
    Tag::compound([
        ("stacks", l(&s.stacks)),
        ("cosmetics", l(&s.cosmetics)),
        (
            "renders",
            Tag::List(s.renders.iter().map(|r| Tag::Byte(*r as i8)).collect()),
        ),
    ])
}

/// The slot ids of an attachment value, in GUI order (its `order` list, written with it).
fn slot_order(raw: &Compound) -> Vec<String> {
    match raw.get(&"order".into()) {
        Some(Tag::List(l)) => l
            .iter()
            .filter_map(|t| match t {
                Tag::String(s) => Some(s.to_string_lossy()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn load(host: &mut dyn Host, uuid: u128) -> Compound {
    inv_key()
        .and_then(|k| {
            k.get_existing(host, Holder::Player(uuid), |c| c.cloned())
                .ok()
                .flatten()
        })
        .unwrap_or_default()
}

fn save(host: &mut dyn ServerHost, uuid: u128, raw: Compound) -> bool {
    let Some(key) = inv_key() else {
        return false;
    };
    let ok = key.set(host, Holder::Player(uuid), raw).is_ok();
    let _ = key.sync_data(host, Holder::Player(uuid));
    ok
}

/// The stack in a slot, from a backend or the attachment; Err(()) when the slot holds an item the game can't make.
fn get_slot(
    host: &mut dyn Host,
    uuid: u128,
    raw: &Compound,
    id: &str,
    index: usize,
    cosmetic: bool,
) -> Result<Option<ItemStack>, ()> {
    if !cosmetic && let Some(b) = read(&BACKENDS, &id.to_owned()) {
        return Ok(b.get(host, uuid, index));
    }
    let s = decode_slot(raw, id);
    let v = if cosmetic { &s.cosmetics } else { &s.stacks };
    match v.get(index).cloned().flatten() {
        None => Ok(None),
        Some(c) => ItemStack::from_nbt(&*host, &c).map(Some).ok_or(()),
    }
}

/// Writes one slot, runs the unequip and equip callbacks, re-reads the slot counts when modifiers changed, and posts
/// [`CurioChange`].
fn write_slot(
    host: &mut dyn ServerHost,
    uuid: u128,
    id: &str,
    index: usize,
    cosmetic: bool,
    stack: Option<ItemStack>,
    from_menu: bool,
) -> bool {
    // The open Curios screen would show the old stack (and let it be taken again): close it on a write it did not make.
    if !from_menu {
        menu::close_for(host, uuid);
    }
    let mut raw = load(host, uuid);
    let Ok(from) = get_slot(host, uuid, &raw, id, index, cosmetic) else {
        return false;
    };
    if !cosmetic && let Some(b) = read(&BACKENDS, &id.to_owned()) {
        if !b.set(host, uuid, index, stack.clone()) {
            return false;
        }
    } else {
        let mut s = decode_slot(&raw, id);
        let v = if cosmetic {
            &mut s.cosmetics
        } else {
            &mut s.stacks
        };
        let Some(slot) = v.get_mut(index) else {
            return false;
        };
        *slot = stack.as_ref().and_then(|s| s.to_nbt(&*host));
        raw.insert(id.into(), encode_slot(&s));
        if !save(host, uuid, raw) {
            return false;
        }
    }
    if !cosmetic {
        changed(host, uuid, id, index, from.as_ref(), stack.as_ref());
    }
    true
}

/// What follows a change of a (non-cosmetic) slot: the old item's callbacks and modifiers off, the new one's on.
fn changed(
    host: &mut dyn ServerHost,
    uuid: u128,
    id: &str,
    index: usize,
    from: Option<&ItemStack>,
    to: Option<&ItemStack>,
) {
    if from.is_none() && to.is_none() {
        return;
    }
    let ctx = SlotContext {
        slot: id.to_owned(),
        index: index as u32,
        entity: uuid,
        cosmetic: false,
    };
    let mut slots_changed = false;
    let living = host.player(uuid).map(|p| p.entity());
    if let Some(old) = from
        && let Some(b) = behaviour(old)
    {
        b.on_unequip(host, &ctx, to, old);
        for (attr, m) in b.attribute_modifiers(&ctx, old) {
            if attr.starts_with("curios:") {
                slots_changed = true;
            } else if let Some(l) = living.and_then(|e| host.living(e)) {
                let _ = l.remove_attribute_modifier(host, &attr, &m.id);
            }
        }
    }
    if let Some(new) = to
        && let Some(b) = behaviour(new)
    {
        b.on_equip(host, &ctx, from, new);
        for (attr, m) in b.attribute_modifiers(&ctx, new) {
            if attr.starts_with("curios:") {
                slots_changed = true;
            } else if let Some(l) = living.and_then(|e| host.living(e)) {
                let _ =
                    l.add_attribute_modifier(host, &attr, m, mod_api::ModifierLifetime::Transient);
            }
        }
    }
    let mut event = CurioChange {
        entity: uuid,
        slot: id.to_owned(),
        index: index as u32,
        from: from.cloned(),
        to: to.cloned(),
    };
    host.post(&mut event);
    if slots_changed {
        lock(&shared().refresh).push(uuid);
    }
}

// ---- the server's slot data ----

#[derive(Default)]
struct Data {
    types: BTreeMap<String, SlotType>,
    entities: data::Entities,
}

/// State shared by the hooks and the free functions (the reload listeners, the payload handlers).
#[derive(Default)]
struct Shared {
    data: RwLock<Data>,
    /// Players whose slots are to be worked out again on the next server tick.
    refresh: Mutex<Vec<u128>>,
    /// Players who asked to open the Curios screen, served on the next server tick.
    opens: Mutex<Vec<u128>>,
    /// Players whose worn ender mask keeps endermen calm.
    masked: RwLock<Vec<u128>>,
}

/// One instance, reached the same way by the hooks, the reload listeners and the payload handlers.
static SHARED: std::sync::OnceLock<Shared> = std::sync::OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get_or_init(Shared::default)
}

/// The slot types a player gets, in GUI order.
fn player_types(host: &dyn Host) -> Vec<SlotType> {
    let d = shared().data.read().unwrap_or_else(|e| e.into_inner());
    data::slots_for(&d.entities, &d.types, "minecraft:player", |tag| {
        host.entity_type_in_tag("minecraft:player", tag)
    })
    .into_iter()
    .cloned()
    .collect()
}

/// Whether `stack` fits slot type `slot` by its validators (tags) among `types`.
fn fits_slot(host: &dyn Host, types: &[SlotType], slot: &SlotType, stack: &ItemStack) -> bool {
    let tags = host.tags();
    let item = stack.item();
    let tagged = |id: &str| {
        Identifier::parse(&format!("curios:{id}"))
            .ok()
            .and_then(|i| tags.key(&i))
            .and_then(|k| item.is_in_tag(tags, k.typed()))
            == Some(true)
    };
    data::fits(slot, types.iter(), &tagged)
}

/// Whether `stack` may go in slot `index` of `slot`: tags, the item's behaviour, then [`CurioCanEquip`].
fn can_equip(
    host: &mut dyn ServerHost,
    uuid: u128,
    types: &[SlotType],
    slot: &SlotType,
    index: usize,
    stack: &ItemStack,
) -> bool {
    let ctx = SlotContext {
        slot: slot.id.clone(),
        index: index as u32,
        entity: uuid,
        cosmetic: false,
    };
    let mut allowed = fits_slot(&*host, types, slot, stack)
        && behaviour(stack).is_none_or(|b| b.can_equip(&ctx, stack));
    let mut event = CurioCanEquip {
        entity: uuid,
        slot: slot.id.clone(),
        index: index as u32,
        stack: stack.clone(),
        allowed,
    };
    host.post(&mut event);
    allowed = event.allowed;
    allowed
}

/// Whether the components carry `enchantment`.
fn enchanted(stack: &ItemStack, enchantment: &str) -> bool {
    stack.components().is_some_and(|c| {
        matches!(c.as_nbt().get(&"minecraft:enchantments".into()), Some(Tag::Compound(e)) if e.contains_key(&enchantment.into()))
    })
}

/// Works out a player's slots again: sizes from the data, worn modifiers and [`SlotModifiers`]; what no longer has a
/// slot drops at the player. Then syncs and sends the client its slot types.
fn refresh(host: &mut dyn ServerHost, uuid: u128) {
    let Some(player) = host.player(uuid) else {
        return;
    };
    let types = player_types(&*host);
    let mut raw = load(host, uuid);
    // Slot modifiers of the worn items (attribute `curios:<slot>`).
    let mut extra: HashMap<String, i32> = HashMap::new();
    for id in slot_order(&raw) {
        let s = decode_slot(&raw, &id);
        for (i, c) in s.stacks.iter().enumerate() {
            let Some(stack) = c.as_ref().and_then(|c| ItemStack::from_nbt(&*host, c)) else {
                continue;
            };
            let Some(b) = behaviour(&stack) else {
                continue;
            };
            let ctx = SlotContext {
                slot: id.clone(),
                index: i as u32,
                entity: uuid,
                cosmetic: false,
            };
            for (attr, m) in b.attribute_modifiers(&ctx, &stack) {
                if let Some(slot) = attr.strip_prefix("curios:")
                    && m.operation == AttributeOperation::AddValue
                {
                    *extra.entry(slot.to_owned()).or_default() += m.amount.round() as i32;
                }
            }
        }
    }
    let mut overflow: Vec<Compound> = Vec::new();
    let mut out = Compound::new();
    for t in &types {
        let mut event = SlotModifiers {
            entity: uuid,
            slot: t.id.clone(),
            base: t.size,
            amount: extra.get(&t.id).copied().unwrap_or(0),
        };
        host.post(&mut event);
        let size = (event.base as i64 + event.amount as i64).max(0) as usize;
        let mut s = decode_slot(&raw, &t.id);
        overflow.extend(s.resize(size, t.add_cosmetic));
        out.insert(t.id.as_str().into(), encode_slot(&s));
        raw.remove(&t.id.as_str().into());
    }
    // Slot types the player no longer has: their stacks drop.
    for id in slot_order(&raw) {
        let mut s = decode_slot(&raw, &id);
        overflow.extend(s.resize(0, false));
    }
    out.insert(
        "order".into(),
        Tag::List(
            types
                .iter()
                .map(|t| Tag::String(t.id.as_str().into()))
                .collect(),
        ),
    );
    if save(host, uuid, out) {
        // The open screen may show what no longer has a slot: close it before the overflow is dropped.
        menu::close_for(host, uuid);
        for c in overflow {
            if let Some(stack) = ItemStack::from_nbt(&*host, &c) {
                drop_at(host, player, stack);
            }
        }
    }
    let json = serde_json::to_vec(&types).unwrap_or_default();
    let _ = player.send_payload(host, &PayloadId(SLOTS.into()), PayloadBytes(json));
}

fn drop_at(host: &mut dyn ServerHost, player: PlayerRef, stack: ItemStack) {
    if let Err(e) = player.drop_stack(host, stack, false) {
        log::warn!("[curios] could not drop an overflowing curio: {e:?}");
    }
}

// ---- helpers for equipping ----

fn one(stack: &ItemStack) -> ItemStack {
    let mut s = stack.clone();
    let _ = s.set_count(1);
    s
}

/// The first empty slot `stack` may be worn in.
fn first_free(
    host: &mut dyn ServerHost,
    uuid: u128,
    types: &[SlotType],
    raw: &Compound,
    stack: &ItemStack,
) -> Option<(String, usize)> {
    for t in types {
        let n = match read(&BACKENDS, &t.id) {
            Some(b) => b.len(host, uuid),
            None => decode_slot(raw, &t.id).stacks.len(),
        };
        for i in 0..n {
            if matches!(get_slot(host, uuid, raw, &t.id, i, false), Ok(None))
                && can_equip(host, uuid, types, t, i, stack)
            {
                return Some((t.id.clone(), i));
            }
        }
    }
    None
}

fn give(host: &mut dyn ServerHost, player: PlayerRef, stack: ItemStack) {
    match player.give_stack(host, stack.clone()) {
        Ok(Some(rest)) => drop_at(host, player, rest),
        Ok(None) => {}
        Err(e) => {
            log::warn!("[curios] give_stack: {e:?}");
            drop_at(host, player, stack);
        }
    }
}

/// The client asks to open the Curios screen (its button, its key).
struct OpenHandler;

impl IPayloadHandler for OpenHandler {
    fn handle(
        &self,
        _payload: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        if let Ok(p) = context.player() {
            lock(&shared().opens).push(p.uuid());
        }
        Ok(())
    }
}

struct SlotsHandler;

impl IPayloadHandler for SlotsHandler {
    fn handle(
        &self,
        payload: PayloadBytes,
        _context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        if let Ok(types) = serde_json::from_slice::<Vec<SlotType>>(&payload.0) {
            ui::set_types(types);
        }
        Ok(())
    }
}

// ---- data reloads ----

/// Reads one folder of Curios' data on each data load.
struct Files(bool);

impl ServerReloadListener for Files {
    fn prepare(
        &self,
        context: &ServerReloadContext,
    ) -> Result<Box<dyn FnOnce() + Send + 'static>, ReloadResourceError> {
        let files: Vec<(String, String)> = context
            .list()
            .filter_map(|id| {
                Some((
                    id.to_string(),
                    String::from_utf8_lossy(context.read(id)?).into_owned(),
                ))
            })
            .collect();
        let refs = files.iter().map(|(a, b)| (a.as_str(), b.as_str()));
        let slots = self.0;
        let (types, entities) = if slots {
            (Some(data::merge_slots(refs)), None)
        } else {
            (None, Some(data::merge_entities(refs)))
        };
        Ok(Box::new(move || {
            let mut d = shared().data.write().unwrap_or_else(|e| e.into_inner());
            if let Some(t) = types {
                d.types = t;
            }
            if let Some(e) = entities {
                d.entities = e;
            }
        }))
    }
}

// ---- rendering ----

/// The worn stacks to draw, by entity id, read on the client tick (a layer has no host).
static WORN: RwLock<Option<HashMap<u32, Vec<(SlotContext, ItemStack)>>>> = RwLock::new(None);

struct CuriosLayer;

impl EntityRenderLayer for CuriosLayer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        model: Option<&dyn FrameModel>,
        draw: &mut dyn BlockEntityDrawContext,
        _stock: &mut dyn StockLayerDraw,
    ) -> Result<(), String> {
        let worn = WORN.read().unwrap_or_else(|e| e.into_inner());
        for (ctx, stack) in worn
            .as_ref()
            .and_then(|w| w.get(&entity.id))
            .into_iter()
            .flatten()
        {
            if let Some(r) = read(&RENDERERS, &stack.item()) {
                r.render(stack, ctx, entity, model, draw)?;
            }
        }
        Ok(())
    }
}

/// What a player shows: per slot, the cosmetic stack over the worn one, where the render toggle is on.
fn shown(host: &mut dyn Host, uuid: u128) -> Vec<(SlotContext, ItemStack)> {
    let raw = load(host, uuid);
    let mut out = Vec::new();
    for id in slot_order(&raw) {
        let s = decode_slot(&raw, &id);
        for (i, c) in s.stacks.iter().enumerate() {
            if !s.renders.get(i).copied().unwrap_or(true) {
                continue;
            }
            let cosmetic = s.cosmetics.get(i).cloned().flatten();
            let pick = cosmetic.clone().or_else(|| c.clone());
            if let Some(stack) = pick.and_then(|c| ItemStack::from_nbt(&*host, &c)) {
                out.push((
                    SlotContext {
                        slot: id.clone(),
                        index: i as u32,
                        entity: uuid,
                        cosmetic: cosmetic.is_some(),
                    },
                    stack,
                ));
            }
        }
    }
    out
}

// ---- the mod ----

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let codec = AttachmentCodec {
            encode: |c: &Compound, _| Ok(Some(c.clone())),
            decode: |c: &Compound, _| Ok(c.clone()),
        };
        let sync = AttachmentSyncCodec {
            encode: |c: &Compound, _, _| Ok(Some(c.clone())),
            decode: |c: &Compound, _| Ok(c.clone()),
        };
        let descriptor = AttachmentDescriptor::new(INVENTORY_ID, Compound::new)
            .serialize(codec)
            .sync(sync)
            .copy_on_death();
        match r.register_attachment_type(descriptor) {
            Ok(key) => *INV.write().unwrap_or_else(|e| e.into_inner()) = Some(key),
            Err(e) => log::error!("[curios] {INVENTORY_ID} not registered: {e}"),
        }
        r.menu_part(menu::MENU, menu::CuriosMenu);
        // Before the game's own answer: the player's handler gains the curio slots while their Curios screen is open.
        r.entity_capability_before_game(
            &mod_api::ENTITY_ITEMS,
            "minecraft:player",
            |host, entity, ()| menu::provide(host, entity),
        );
        if let Err(e) = r.register_menu_screen(menu::MENU, Arc::new(ui::screen)) {
            log::error!("[curios] menu screen: {e}");
        }
        r.register_key_mapping(
            KeyRegistration::new(KEY, "key.keyboard.g")
                .label("key.curios.open.desc")
                .category("key.category.curios.general"),
        );
        r.payload_handlers()
            .registrar("1")
            .optional()
            .play_to_server(PayloadId(OPEN.into()), Arc::new(OpenHandler))
            .play_to_client(PayloadId(SLOTS.into()), Some(Arc::new(SlotsHandler)));
    }

    fn add_server_reload_listeners(
        &self,
        _cx: &dyn ReloadContext,
        event: &mut AddServerReloadListenersEvent<'_>,
    ) {
        for (name, dir, slots) in [
            ("curios:slots", "curios/slots", true),
            ("curios:entities", "curios/entities", false),
        ] {
            if let (Ok(id), Ok(conv)) = (Identifier::parse(name), FileToIdConverter::json(dir))
                && let Err(e) = event
                    .listeners
                    .add_listener(id, conv, Arc::new(Files(slots)))
            {
                log::error!("[curios] reload listener {name}: {e:?}");
            }
        }
    }

    /// After a `/reload` every online player's slots are worked out again.
    fn tags_updated(&self, _cx: &dyn ReloadContext, event: &mut TagsUpdatedEvent) {
        if matches!(
            event.cause,
            TagsUpdateCause::ServerDataLoad { reload: true }
        ) {
            lock(&shared().refresh).push(u128::MAX);
        }
    }

    fn player_logged_in(&self, _host: &mut dyn ServerHost, event: &mut PlayerLoggedInEvent<'_>) {
        lock(&shared().refresh).push(event.player);
    }

    fn player_respawned(&self, _host: &mut dyn ServerHost, event: &mut PlayerRespawnedEvent<'_>) {
        lock(&shared().refresh).push(event.player);
    }

    fn server_tick(&self, host: &mut dyn ServerHost, event: &mut ServerTickEvent<'_>) {
        if !matches!(event.phase, ServerTickPhase::ServerTickEnd { .. }) {
            return;
        }
        let mut refresh = std::mem::take(&mut *lock(&shared().refresh));
        if refresh.contains(&u128::MAX) {
            refresh = host
                .players()
                .server_players()
                .iter()
                .map(|p| p.uuid())
                .collect();
        }
        refresh.dedup();
        for uuid in refresh {
            self::refresh(host, uuid);
        }
        let opens = std::mem::take(&mut *lock(&shared().opens));
        for uuid in opens {
            menu::open(host, uuid);
        }
        if !any(&BEHAVIOURS) {
            return;
        }
        let mut masked = Vec::new();
        for p in host.players().server_players() {
            let uuid = p.uuid();
            let raw = load(host, uuid);
            for id in slot_order(&raw) {
                for (i, c) in decode_slot(&raw, &id).stacks.iter().enumerate() {
                    let Some(stack) = c.as_ref().and_then(|c| ItemStack::from_nbt(&*host, c))
                    else {
                        continue;
                    };
                    if let Some(b) = behaviour(&stack) {
                        let ctx = SlotContext {
                            slot: id.clone(),
                            index: i as u32,
                            entity: uuid,
                            cosmetic: false,
                        };
                        b.curio_tick(host, &ctx, &stack);
                        if b.is_ender_mask(&ctx, &stack) {
                            masked.push(uuid);
                        }
                    }
                }
            }
        }
        *shared().masked.write().unwrap_or_else(|e| e.into_inner()) = masked;
    }

    fn enderman_anger(&self, _host: &dyn Host, event: &mut EndermanAngerEvent) -> Flow {
        let masked = shared().masked.read().unwrap_or_else(|e| e.into_inner());
        if masked.contains(&event.player.uuid()) {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }

    /// A right click with an item that fits wears it in the first empty slot that takes it.
    fn right_click_item(&self, host: HostSide<'_>, event: &mut RightClickItemEvent<'_>) -> Flow {
        let HostSide::Server(host) = host else {
            return Flow::Continue;
        };
        let click = event.click;
        let stack = click.stack.clone();
        if ItemResource::of(&stack).equippable_slot(&*host).is_some() {
            return Flow::Continue;
        }
        let types = player_types(&*host);
        if types.is_empty() {
            return Flow::Continue;
        }
        let raw = load(host, click.player);
        let Some((slot, index)) = first_free(host, click.player, &types, &raw, &stack) else {
            return Flow::Continue;
        };
        let ctx = SlotContext {
            slot: slot.clone(),
            index: index as u32,
            entity: click.player,
            cosmetic: false,
        };
        if behaviour(&stack).is_some_and(|b| !b.can_equip_from_use(&ctx, &stack)) {
            return Flow::Continue;
        }
        let Some(player) = host.player(click.player) else {
            return Flow::Continue;
        };
        let hand_slot = match click.hand {
            Hand::Main => player.selected_slot(&*host).map(|s| s as u32),
            _ => Some(40),
        };
        let Some(hand_slot) = hand_slot else {
            return Flow::Continue;
        };
        if !write_slot(
            host,
            click.player,
            &slot,
            index,
            false,
            Some(one(&stack)),
            false,
        ) {
            return Flow::Continue;
        }
        let _ = player.set_inventory_slot(host, hand_slot, stack.shrink(1));
        player
            .entity()
            .play_sound(host, "minecraft:item.armor.equip_generic", 1.0, 1.0);
        *event.cancellation_result = InteractionResult::Success;
        event.cancelled = true;
        Flow::Cancel
    }

    /// Death: each worn stack is kept, dropped or destroyed by its slot's (or item's) drop rule, under keepInventory.
    fn living_death(&self, host: &mut dyn ServerHost, event: &mut LivingDeathEvent<'_>) -> Flow {
        if event.kind != "minecraft:player" {
            return Flow::Continue;
        }
        let Some(entity) = host.entity(event.entity) else {
            return Flow::Continue;
        };
        let Some(uuid) = entity.uuid(host) else {
            return Flow::Continue;
        };
        let keep = entity.level(&*host).is_some_and(|l| {
            matches!(
                l.game_rule(&*host, "minecraft:keep_inventory"),
                Ok(Some(mod_api::GameRuleValue::Bool(true)))
            )
        });
        let types: BTreeMap<String, SlotType> = player_types(&*host)
            .into_iter()
            .map(|t| (t.id.clone(), t))
            .collect();
        let mut raw = load(host, uuid);
        let mut drops = Vec::new();
        for id in slot_order(&raw) {
            // Backend slots are their owner's to drop.
            if read(&BACKENDS, &id).is_some() {
                continue;
            }
            let rule = types.get(&id).map_or(DropRule::Default, |t| t.drop_rule);
            let mut s = decode_slot(&raw, &id);
            for (cosmetic, v) in [(false, &mut s.stacks), (true, &mut s.cosmetics)] {
                for (i, c) in v.iter_mut().enumerate() {
                    let Some(stack) = c.as_ref().and_then(|c| ItemStack::from_nbt(&*host, c))
                    else {
                        continue;
                    };
                    let ctx = SlotContext {
                        slot: id.clone(),
                        index: i as u32,
                        entity: uuid,
                        cosmetic,
                    };
                    let item =
                        behaviour(&stack).map_or(DropRule::Default, |b| b.drop_rule(&ctx, &stack));
                    match inventory::fate(
                        rule,
                        item,
                        keep,
                        enchanted(&stack, "minecraft:vanishing_curse"),
                    ) {
                        Fate::Keep => continue,
                        Fate::Drop => drops.push(stack),
                        Fate::Destroy => {}
                    }
                    *c = None;
                }
            }
            raw.insert(id.as_str().into(), encode_slot(&s));
        }
        save(host, uuid, raw);
        if drops.is_empty() {
            return Flow::Continue;
        }
        let mut ev = CurioDrops {
            entity: uuid,
            drops,
            cancelled: false,
        };
        if host.post(&mut ev).is_cancelled() {
            return Flow::Continue;
        }
        let Some(at) = entity.position(&*host) else {
            return Flow::Continue;
        };
        let Some(level) = entity.level(&*host) else {
            return Flow::Continue;
        };
        let pos = [
            at[0].floor() as i32,
            at[1].floor() as i32,
            at[2].floor() as i32,
        ];
        for stack in ev.drops {
            let _ = level.pop_resource(host, pos, stack);
        }
        Flow::Continue
    }

    fn register_entity_layers(
        &self,
        _cx: &RegistrationContext,
        event: &mut RegisterEntityLayersEvent<'_>,
    ) {
        if !any(&RENDERERS) {
            return;
        }
        let layer = Arc::new(CuriosLayer);
        for m in [PlayerModel::Wide, PlayerModel::Slim] {
            if let Err(e) = event.layers.add(LayerTarget::Player(m), layer.clone()) {
                log::warn!("[curios] player layer: {e:?}");
            }
        }
    }

    /// Notes which entity each drawn player is, for the layer.
    fn render_player_pre(
        &self,
        _host: &dyn ClientHost,
        event: &mut RenderPlayerPreEvent<'_>,
    ) -> Flow {
        if any(&RENDERERS) {
            ui::drawn(event.who.name, event.player.id);
        }
        Flow::Continue
    }

    fn input_key(&self, host: &mut dyn ClientHost, event: &mut InputKeyEvent<'_>) {
        if matches!(event.action, KeyAction::Press) {
            ui::key(host, event.key);
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        ui::tick(host);
        if any(&RENDERERS) {
            let drawn = ui::take_drawn();
            let mut worn = HashMap::new();
            for (uuid, name) in ui::tab_players(host) {
                if let Some(id) = drawn.get(&name) {
                    worn.insert(*id, shown(host, uuid));
                }
            }
            *WORN.write().unwrap_or_else(|e| e.into_inner()) = Some(worn);
        }
    }

    fn screen_init_post(&self, host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
        ui::mount(host, event);
    }

    /// The slots an item fits (Curios' "Slot: Ring") and what it does while worn.
    fn item_tooltip(&self, host: &dyn ClientHost, event: &mut ItemTooltipEvent<'_>) {
        let Some(stack) = event.stack.project() else {
            return;
        };
        for (line, color) in ui::tooltip(host, &stack) {
            let _ = event.lines.push(line, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_entry_round_trips() {
        let mut item = Compound::new();
        item.insert("id".into(), Tag::String("minecraft:diamond".into()));
        let s = Stored {
            stacks: vec![Some(item.clone()), None],
            cosmetics: vec![None, Some(item)],
            renders: vec![true, false],
        };
        let Tag::Compound(entry) = encode_slot(&s) else {
            panic!()
        };
        let raw = Tag::compound([("ring", Tag::Compound(entry))]);
        let Tag::Compound(raw) = raw else { panic!() };
        assert_eq!(decode_slot(&raw, "ring"), s);
        assert_eq!(decode_slot(&raw, "belt"), Stored::default());
    }
}
