//! The client side: Curios' button on the inventory screens, and the Curios screen, a mod menu whose slots are real
//! menu slots (see [`crate::menu`]), so clicks, shift-clicks and drags are the game's own. The screen is the player
//! with the inventory below and, left of it, the original's `inventory.png` panel of slot cells with its render toggles,
//! cosmetic switch and page arrows (sprites in the gui atlas through `assets/minecraft/atlases/gui.json`).
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use mod_api::text::TextStyle;
use mod_api::{
    ClientHost, DrawContext, GuiEntity, GuiEntityLook, GuiEntityView, Identifier, ItemStack,
    MenuScreen, MenuScreenFrame, MenuScreenLayout, MenuScreenOpen, PayloadBytes, PayloadId,
    ScreenInitPostEvent, ScreenSlot, ScreenView, ScreenWidget, Text,
};

use crate::menu::{BUTTON_COSMETIC, GRID, MENU, Opening, PLAYER, RESULT, SLOTS, active};
use crate::{SlotType, lock};

const SHEET: &str = "curios:inventory";
const CELL: f32 = 18.0;
const ROWS: usize = 8;
/// Slots per page, as the original's default `maxSlotsPerPage`.
const PAGE: usize = 48;
/// Where Curios' button sits on the survival inventory: three pixels into the player preview.
const BUTTON: [f32; 2] = [29.0, 11.0];
const CREATIVE_BUTTON: [f32; 2] = [76.0, 9.0];
/// The Curios screen's own button, back to the inventory, in the same place on its preview.
const BACK_BUTTON: [f32; 2] = BUTTON;
/// The player preview box, where the vanilla inventory draws the player (`renderEntityInInventoryFollowsMouse`).
const PREVIEW: [f32; 4] = [26.0, 8.0, 49.0, 70.0];
/// The vanilla inventory's texture, put in the gui atlas by `assets/minecraft/atlases/gui.json`.
const VANILLA: &str = "curios:vanilla_inventory";
/// The vanilla inventory's slots, by menu slot: the armour column (feet to head), the off hand, the crafting grid and
/// its result. The 36 inventory slots sit as in every container screen.
const ARMOUR: [(f32, f32, &str); 4] = [
    (8.0, 62.0, "minecraft:container/slot/boots"),
    (8.0, 44.0, "minecraft:container/slot/leggings"),
    (8.0, 26.0, "minecraft:container/slot/chestplate"),
    (8.0, 8.0, "minecraft:container/slot/helmet"),
];
const OFF_HAND: (f32, f32) = (77.0, 62.0);
const CRAFT_GRID: [(f32, f32); 4] = [(98.0, 18.0), (116.0, 18.0), (98.0, 36.0), (116.0, 36.0)];
const CRAFT_RESULT: (f32, f32) = (154.0, 28.0);

// ---- shared client state ----

/// The local player's slot types, as the server last sent them (for item tooltips).
static TYPES: RwLock<Vec<SlotType>> = RwLock::new(Vec::new());
/// Players drawn this frame, by name, with their entity id (for the worn-item layer).
static DRAWN: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);
/// The open Curios screen.
static VIEW: Mutex<Option<View>> = Mutex::new(None);
/// A press of the screen's own button: back to the inventory on the next tick.
static BACK: AtomicBool = AtomicBool::new(false);

struct View {
    op: Arc<Opening>,
    cosmetic: bool,
    page: usize,
    /// The page and view the slots were last laid out for.
    applied: Option<(usize, bool)>,
    data: Vec<i32>,
}

pub(crate) fn set_types(types: Vec<SlotType>) {
    *TYPES.write().unwrap_or_else(|e| e.into_inner()) = types;
}

pub(crate) fn drawn(name: &str, id: u32) {
    lock(&DRAWN)
        .get_or_insert_with(HashMap::new)
        .insert(name.to_owned(), id);
}

pub(crate) fn take_drawn() -> HashMap<String, u32> {
    lock(&DRAWN).take().unwrap_or_default()
}

/// The open Curios screen's slots and view, for the client's prediction of the slot rules.
pub(crate) fn view() -> Option<(Arc<Opening>, bool)> {
    lock(&VIEW).as_ref().map(|v| (v.op.clone(), v.cosmetic))
}

// ---- layout ----

/// Where the entries sit on one page.
#[derive(Debug, PartialEq)]
struct Placed {
    /// Per entry: its cell on the page, or None when it is not shown (other page, other view).
    cell: Vec<Option<usize>>,
    cells: usize,
    pages: usize,
    page: usize,
}

fn place(op: &Opening, cosmetic: bool, page: usize) -> Placed {
    let shown: Vec<usize> = (0..op.entries.len())
        .filter(|&i| active(op, &op.entries[i], cosmetic))
        .collect();
    let pages = shown.len().div_ceil(PAGE).max(1);
    let page = page.min(pages - 1);
    let mut cell = vec![None; op.entries.len()];
    for (k, &i) in shown.iter().skip(page * PAGE).take(PAGE).enumerate() {
        cell[i] = Some(k);
    }
    Placed {
        cell,
        cells: shown.len().saturating_sub(page * PAGE).min(PAGE),
        pages,
        page,
    }
}

/// The panel's frame, relative to the screen's panel: `cells` slot cells in columns of eight, ending one pixel left
/// of the inventory and growing to the left.
fn frame_rect(cells: usize) -> [f32; 4] {
    let rows = cells.clamp(1, ROWS);
    let cols = cells.div_ceil(ROWS).max(1);
    let (w, h) = (14.0 + CELL * cols as f32, 14.0 + CELL * rows as f32);
    [-1.0 - w, 0.0, w, h]
}

/// The top left of cell `k`'s item (the slot's `position`).
fn item_pos(frame: [f32; 4], k: usize) -> [f32; 2] {
    [
        frame[0] + 8.0 + (k / ROWS) as f32 * CELL,
        8.0 + (k % ROWS) as f32 * CELL,
    ]
}

fn toggle_rect(item: [f32; 2]) -> [f32; 4] {
    [item[0] + 12.0, item[1] - 2.0, 6.0, 6.0]
}

fn cosmetic_rect(frame: [f32; 4]) -> [f32; 4] {
    [frame[0] + frame[2] - 21.0, frame[1] - 16.0, 20.0, 17.0]
}

/// The two page arrows, below the frame.
fn page_rect(frame: [f32; 4], next: bool) -> [f32; 4] {
    [
        frame[0] + (frame[2] - 20.0) / 2.0 + if next { 10.0 } else { 0.0 },
        frame[1] + frame[3] + 2.0,
        10.0,
        12.0,
    ]
}

fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

fn shift(r: [f32; 4], by: [f32; 2]) -> [f32; 4] {
    [r[0] + by[0], r[1] + by[1], r[2], r[3]]
}

fn slot_name(id: &str) -> Text {
    let mut c = id.chars();
    let fallback: String = c
        .next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default();
    Text::translate_with_fallback(format!("curios.identifier.{id}"), fallback, vec![])
}

// ---- the screen ----

/// The slots of the vanilla inventory in the menu's order: the player's items, with `curios` slots after them
/// (hidden until laid out) and the crafting grid and result at the end.
fn base_slots() -> Vec<Option<ScreenSlot>> {
    let at = |position: [f32; 2], icon: Option<&str>| {
        Some(ScreenSlot {
            position,
            no_item_icon: icon.map(str::to_owned),
            ..Default::default()
        })
    };
    let mut slots: Vec<Option<ScreenSlot>> = vec![None; GRID + 4];
    for i in 0..9 {
        slots[i] = at([8.0 + 18.0 * i as f32, 142.0], None);
    }
    for i in 9..36 {
        slots[i] = at(
            [
                8.0 + 18.0 * ((i - 9) % 9) as f32,
                84.0 + 18.0 * ((i - 9) / 9) as f32,
            ],
            None,
        );
    }
    for (k, (x, y, icon)) in ARMOUR.iter().enumerate() {
        slots[36 + k] = at([*x, *y], Some(icon));
    }
    slots[40] = at(
        [OFF_HAND.0, OFF_HAND.1],
        Some("minecraft:container/slot/shield"),
    );
    for (k, (x, y)) in CRAFT_GRID.iter().enumerate() {
        slots[GRID + k] = at([*x, *y], None);
    }
    slots[RESULT] = at([CRAFT_RESULT.0, CRAFT_RESULT.1], None);
    slots
}

/// The Curios screen: factory of the registered menu screen.
pub(crate) fn screen(_host: &dyn ClientHost, open: MenuScreenOpen<'_>) -> Option<MenuScreen> {
    if open.menu != MENU {
        return None;
    }
    let op: Opening = serde_json::from_slice(open.extra).ok()?;
    let placed = place(&op, false, 0);
    let frame = frame_rect(placed.cells);
    let mut slots = base_slots();
    for (i, c) in placed.cell.iter().enumerate() {
        slots[PLAYER + i] = c.map(|k| ScreenSlot {
            position: item_pos(frame, k),
            ..Default::default()
        });
    }
    *lock(&VIEW) = Some(View {
        op: Arc::new(op),
        cosmetic: false,
        page: 0,
        applied: Some((0, false)),
        data: Vec::new(),
    });
    let layout = MenuScreenLayout {
        width: 176.0,
        height: 166.0,
        slots,
        inventory_x: 8.0,
        inventory_y: 84.0,
        own_labels: true,
        own_background: true,
        ..Default::default()
    };
    Some(
        MenuScreen::new(layout)
            .with_draw(draw)
            .with_tooltip(slot_tooltip),
    )
}

/// Lays the slots out for the page and view the screen is in now.
fn relayout(host: &dyn ClientHost, v: &mut View) {
    let placed = place(&v.op, v.cosmetic, v.page);
    v.page = placed.page;
    let frame = frame_rect(placed.cells);
    for (i, c) in placed.cell.iter().enumerate() {
        let _ = host.set_screen_slot(MENU, PLAYER + i, c.map(|k| item_pos(frame, k)));
    }
    v.applied = Some((v.page, v.cosmetic));
}

fn draw(host: &dyn ClientHost, frame: MenuScreenFrame<'_>, ctx: &mut dyn DrawContext) {
    let mut guard = lock(&VIEW);
    let Some(v) = guard.as_mut() else {
        return;
    };
    v.data = frame.data.to_vec();
    let cosmetic = v.data.first().is_some_and(|&c| c != 0);
    if cosmetic != v.cosmetic {
        v.cosmetic = cosmetic;
        v.page = 0;
    }
    if v.applied != Some((v.page, v.cosmetic)) {
        relayout(host, v);
    }
    let origin = frame.origin;
    // The vanilla inventory's background (the player box, the slot frames) and its "Crafting" label.
    ctx.sprite(
        VANILLA,
        [0.0, 0.0, 176.0, 166.0],
        [origin[0], origin[1], 176.0, 166.0],
        None,
    );
    if let Ok(font) = Identifier::parse("minecraft:default") {
        let _ = ctx.text_with_font(
            &font,
            &Text::translate("container.crafting", vec![]),
            [origin[0] + 97.0, origin[1] + 8.0],
            0xFF404040,
            false,
        );
    }
    // The player, as the inventory shows it.
    if let Some(player) = host.local_player() {
        let [x, y, w, h] = shift(PREVIEW, origin);
        let _ = ctx.entity(
            &GuiEntity::existing(player.entity()),
            GuiEntityView::new(
                [x, y, x + w, y + h],
                30.0,
                0.0625,
                GuiEntityLook::At([frame.pointer[0] as f32, frame.pointer[1] as f32]),
            ),
        );
    }
    let placed = place(&v.op, v.cosmetic, v.page);
    let rect = frame_rect(placed.cells);
    draw_frame(ctx, shift(rect, origin), placed.cells);
    // Empty slots show their slot type's icon.
    let menu = host.local_player().and_then(|p| p.container_menu(host));
    for (i, c) in placed.cell.iter().enumerate() {
        let Some(k) = c else {
            continue;
        };
        if let Some(menu) = &menu
            && !matches!(menu.slot(host, PLAYER + i), Some(None))
        {
            continue;
        }
        let icon = if v.cosmetic {
            "curios:slot/empty_cosmetic_slot".to_owned()
        } else {
            v.op.slot_type(&v.op.entries[i])
                .map(|t| t.icon.clone())
                .unwrap_or_default()
        };
        let at = item_pos(rect, *k);
        ctx.sprite(
            &icon,
            [0.0, 0.0, 16.0, 16.0],
            [origin[0] + at[0], origin[1] + at[1], 16.0, 16.0],
            None,
        );
    }
}

/// An empty slot's tooltip names its slot type.
fn slot_tooltip(
    _host: &dyn ClientHost,
    frame: MenuScreenFrame<'_>,
    slot: Option<u32>,
    lines: &mut Vec<(Text, u32)>,
) {
    let (Some(slot), true) = (slot, lines.is_empty()) else {
        return;
    };
    let guard = lock(&VIEW);
    let Some(v) = guard.as_ref() else {
        return;
    };
    let Some(slot) = (slot as usize).checked_sub(PLAYER).filter(|&k| k < SLOTS) else {
        return;
    };
    let Some(e) = v.op.entries.get(slot) else {
        return;
    };
    if !active(&v.op, e, v.cosmetic) {
        return;
    }
    // Over the render toggle the toggle's own tooltip is the one to show.
    let placed = place(&v.op, v.cosmetic, v.page);
    let at = [
        frame.pointer[0] as f32 - frame.origin[0],
        frame.pointer[1] as f32 - frame.origin[1],
    ];
    if let Some(k) = placed.cell[slot]
        && v.op
            .slot_type(e)
            .is_some_and(|t| t.render_toggle && !v.cosmetic)
        && inside(toggle_rect(item_pos(frame_rect(placed.cells), k)), at)
    {
        return;
    }
    let name = slot_name(&e.slot);
    lines.push((
        if v.cosmetic {
            Text::translate("curios.cosmetic", vec![])
                .append(Text::literal(" "))
                .append(name)
        } else {
            name
        },
        0xFFFFFFFF,
    ));
}

/// The panel's frame from `inventory.png`: its 7 pixel border pieces round the columns of slot cells; the last
/// column's cells past the end are plain.
fn draw_frame(ctx: &mut dyn DrawContext, frame: [f32; 4], n: usize) {
    let rows = n.clamp(1, ROWS);
    let cols = n.div_ceil(ROWS).max(1);
    let [x, y, w, _] = frame;
    let bottom = 7.0 + CELL * rows as f32;
    let mut blit = |src: [f32; 4], dx: f32, dy: f32| {
        ctx.sprite(SHEET, src, [x + dx, y + dy, src[2], src[3]], None);
    };
    blit([0.0, 0.0, 7.0, 7.0], 0.0, 0.0);
    blit([25.0, 0.0, 7.0, 7.0], w - 7.0, 0.0);
    blit([0.0, 151.0, 7.0, 7.0], 0.0, bottom);
    blit([25.0, 151.0, 7.0, 7.0], w - 7.0, bottom);
    for c in 0..cols {
        let cx = 7.0 + CELL * c as f32;
        blit([7.0, 0.0, CELL, 7.0], cx, 0.0);
        blit([7.0, 151.0, CELL, 7.0], cx, bottom);
    }
    for r in 0..rows {
        let ry = 7.0 + CELL * r as f32;
        blit([0.0, 7.0, 7.0, CELL], 0.0, ry);
        blit([25.0, 7.0, 7.0, CELL], w - 7.0, ry);
        for c in 0..cols {
            let cx = 7.0 + CELL * c as f32;
            if c * ROWS + r < n {
                blit([7.0, 7.0, CELL, CELL], cx, ry);
            }
        }
    }
    // The cells past the last slot are plain.
    for k in n..cols * rows {
        let (c, r) = (k / ROWS, k % ROWS);
        ctx.fill(
            [
                x + 7.0 + CELL * c as f32,
                y + 7.0 + CELL * r as f32,
                CELL,
                CELL,
            ],
            0xFFC6C6C6,
        );
    }
}

// ---- widgets ----

#[derive(Clone, Copy)]
enum Kind {
    /// The button on the inventory screens (the creative one at its own place).
    Open {
        creative: bool,
    },
    /// The button on the Curios screen, back to the inventory.
    Back,
    /// The render toggle of entry `i`.
    Toggle(usize),
    Cosmetic,
    Page {
        next: bool,
    },
}

struct Control {
    kind: Kind,
    /// The screen's panel top left.
    origin: [f32; 2],
}

/// Whether the creative screen shows its inventory tab (the only one Curios' button is on).
fn inventory_tab(host: &dyn ClientHost) -> bool {
    host.local_player()
        .and_then(|p| p.container_menu(host))
        .and_then(|m| m.slot_boxes(host))
        .is_some_and(|b| b.get(9).copied().flatten().is_some())
}

impl Control {
    fn rect(&self) -> Option<[f32; 4]> {
        let o = self.origin;
        let button = |b: [f32; 2]| Some([o[0] + b[0], o[1] + b[1], 10.0, 10.0]);
        let guard = lock(&VIEW);
        let (v, placed) = match (self.kind, guard.as_ref()) {
            (Kind::Open { creative }, _) => {
                return button(if creative { CREATIVE_BUTTON } else { BUTTON });
            }
            (Kind::Back, _) => return button(BACK_BUTTON),
            (_, None) => return None,
            (_, Some(v)) => (v, place(&v.op, v.cosmetic, v.page)),
        };
        let frame = frame_rect(placed.cells);
        match self.kind {
            Kind::Toggle(i) => {
                let t = v.op.slot_type(v.op.entries.get(i)?)?;
                (t.render_toggle && !v.cosmetic).then_some(())?;
                Some(shift(
                    toggle_rect(item_pos(frame, placed.cell.get(i).copied().flatten()?)),
                    o,
                ))
            }
            Kind::Cosmetic => {
                v.op.types
                    .iter()
                    .any(|t| t.add_cosmetic)
                    .then(|| shift(cosmetic_rect(frame), o))
            }
            Kind::Page { next } => (placed.pages > 1).then(|| shift(page_rect(frame, next), o)),
            _ => None,
        }
    }
}

fn press_button(host: &mut dyn ClientHost, id: i32) {
    if let Some(menu) = host.local_player().and_then(|p| p.container_menu(&*host)) {
        menu.click_button(host, id);
    }
}

impl ScreenWidget for Control {
    fn bounds(&self) -> [f32; 4] {
        self.rect().unwrap_or([0.0; 4])
    }

    fn visible(&self) -> bool {
        self.rect().is_some()
    }

    fn render(
        &mut self,
        host: &dyn ClientHost,
        draw: &mut dyn DrawContext,
        mouse: [f32; 2],
        _hovered: bool,
        _focused: bool,
        _partial_tick: f32,
    ) {
        let Some(r) = self.rect() else {
            return;
        };
        let hover = inside(r, mouse);
        let mut tip: Option<Text> = None;
        match self.kind {
            Kind::Open { creative } => {
                if creative && !inventory_tab(host) {
                    return;
                }
                draw.sprite(
                    if hover {
                        "curios:button_highlighted"
                    } else {
                        "curios:button"
                    },
                    [0.0, 0.0, 10.0, 10.0],
                    r,
                    None,
                );
            }
            Kind::Back => {
                draw.sprite(
                    if hover {
                        "curios:button_highlighted"
                    } else {
                        "curios:button"
                    },
                    [0.0, 0.0, 10.0, 10.0],
                    r,
                    None,
                );
            }
            Kind::Toggle(i) => {
                let on = lock(&VIEW)
                    .as_ref()
                    .and_then(|v| v.data.get(1 + i).copied())
                    .is_none_or(|d| d != 0);
                draw.sprite(
                    SHEET,
                    if on {
                        [76.0, 1.0, 6.0, 6.0]
                    } else {
                        [84.0, 1.0, 6.0, 6.0]
                    },
                    r,
                    None,
                );
                if hover {
                    tip = Some(Text::translate("gui.curios.toggle", vec![]));
                }
            }
            Kind::Cosmetic => {
                let on = lock(&VIEW).as_ref().is_some_and(|v| v.cosmetic);
                let name = match (on, hover) {
                    (true, true) => "curios:cosmetic_on_highlighted",
                    (true, false) => "curios:cosmetic_on",
                    (false, true) => "curios:cosmetic_off_highlighted",
                    (false, false) => "curios:cosmetic_off",
                };
                draw.sprite(name, [0.0, 0.0, 20.0, 17.0], r, None);
                if hover {
                    tip = Some(Text::translate("gui.curios.toggle.cosmetics", vec![]));
                }
            }
            Kind::Page { next } => {
                let Some(placed) = lock(&VIEW)
                    .as_ref()
                    .map(|v| place(&v.op, v.cosmetic, v.page))
                else {
                    return;
                };
                let enabled = if next {
                    placed.page + 1 < placed.pages
                } else {
                    placed.page > 0
                };
                let src_x = if next { 43.0 } else { 33.0 };
                let src = if !enabled {
                    [src_x, 37.0, 10.0, 12.0]
                } else if hover {
                    [src_x + 22.0, 25.0, 10.0, 12.0]
                } else {
                    [src_x, 25.0, 10.0, 12.0]
                };
                draw.sprite(SHEET, src, r, None);
                if hover {
                    tip = Some(Text::translate(
                        "gui.curios.page",
                        vec![
                            Text::literal((placed.page + 1).to_string()),
                            Text::literal(placed.pages.to_string()),
                        ],
                    ));
                }
            }
        }
        if let Some(t) = tip {
            let _ = draw.gui_tooltip(&[t], mouse);
        }
    }

    fn mouse_clicked(
        &mut self,
        host: &mut dyn ClientHost,
        mouse: [f32; 2],
        button: i32,
        _modifiers: u32,
        _double_click: bool,
    ) -> bool {
        let Some(r) = self.rect() else {
            return false;
        };
        if button != 0 || !inside(r, mouse) {
            return false;
        }
        match self.kind {
            Kind::Open { creative } => {
                if creative && !inventory_tab(&*host) {
                    return false;
                }
                request_open(host);
            }
            Kind::Back => BACK.store(true, Ordering::Relaxed),
            Kind::Toggle(i) => press_button(host, i as i32),
            Kind::Cosmetic => press_button(host, BUTTON_COSMETIC),
            Kind::Page { next } => {
                if let Some(v) = lock(&VIEW).as_mut() {
                    let pages = place(&v.op, v.cosmetic, v.page).pages;
                    v.page = if next {
                        (v.page + 1).min(pages - 1)
                    } else {
                        v.page.saturating_sub(1)
                    };
                }
            }
        }
        true
    }
}

fn request_open(host: &mut dyn ClientHost) {
    if let Err(e) =
        host.send_payload_to_server(&PayloadId(crate::OPEN.into()), PayloadBytes(vec![0]))
    {
        log::warn!("[curios] open: {e:?}");
    }
}

/// Whether a screen is a plain inventory screen (survival or creative's inventory tab): Some(creative).
fn plain_inventory(screen: &ScreenView<'_>) -> Option<bool> {
    if screen.id == "inventory"
        && screen.menu.is_none()
        && screen.title.is_none()
        && screen.mod_screen.is_none()
    {
        Some(false)
    } else {
        (screen.id == "creative").then_some(true)
    }
}

/// Mounts the controls: the button on the inventory screens, the toggles, cosmetic switch, page arrows and back
/// button on the Curios screen.
pub(crate) fn mount(_host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
    let origin = [event.screen.rect[0], event.screen.rect[1]];
    let mut kinds = Vec::new();
    if event.screen.menu == Some(MENU) {
        let n = lock(&VIEW).as_ref().map_or(0, |v| v.op.entries.len());
        kinds.extend([
            Kind::Back,
            Kind::Cosmetic,
            Kind::Page { next: false },
            Kind::Page { next: true },
        ]);
        kinds.extend((0..n).map(Kind::Toggle));
    } else if let Some(creative) = plain_inventory(event.screen) {
        kinds.push(Kind::Open { creative });
    }
    for kind in kinds {
        event.widgets.add_widget(Box::new(Control { kind, origin }));
    }
}

// ---- keys and ticks ----

/// The Curios key: on the Curios screen it closes it, in the game and on the inventory it opens it.
pub(crate) fn key(host: &mut dyn ClientHost, key: &str) {
    let bound = host
        .mod_key_mapping("curios", crate::KEY)
        .ok()
        .and_then(|m| m.binding(&*host).ok().map(|(k, _)| k == key))
        == Some(true);
    if !bound {
        return;
    }
    if lock(&VIEW).is_some() {
        host.close_screen();
    } else if host.observed_screen_id().is_none_or(|s| {
        (s.id == "inventory" || s.id == "creative") && host.screen_title().is_none()
    }) && host.playing()
    {
        request_open(host);
    }
}

/// Each client tick: forget the Curios screen once it is gone; the screen's own button goes back to the inventory.
pub(crate) fn tick(host: &mut dyn ClientHost) {
    let open = host
        .local_player()
        .and_then(|p| p.container_menu(&*host))
        .and_then(|m| m.kind(&*host))
        .flatten()
        .is_some_and(|k| k == MENU);
    if !open {
        *lock(&VIEW) = None;
        BACK.store(false, Ordering::Relaxed);
    } else if BACK.swap(false, Ordering::Relaxed) {
        host.close_screen();
        host.open_inventory();
    }
}

/// The tooltip lines: "Slot: Ring, Belt" for the slot types the item fits.
pub(crate) fn tooltip(host: &dyn ClientHost, stack: &ItemStack) -> Vec<(Text, u32)> {
    let types = TYPES.read().unwrap_or_else(|e| e.into_inner());
    let fits: Vec<&SlotType> = types
        .iter()
        .filter(|t| t.id != "curio" && crate::fits_slot(host, &types, t, stack))
        .collect();
    if fits.is_empty() {
        return Vec::new();
    }
    let style = |c: &str| {
        let mut s = TextStyle::default();
        s.color = Some(c.into());
        s
    };
    let mut line = Text::translate("curios.tooltip.slot", vec![])
        .with_style(style("gold"))
        .append(Text::literal(" "));
    for (k, t) in fits.iter().enumerate() {
        if k > 0 {
            line = line.append(Text::literal(", ").with_style(style("yellow")));
        }
        line = line.append(slot_name(&t.id).with_style(style("yellow")));
    }
    vec![(line, u32::MAX)]
}

/// The tab list's players: (uuid, name).
pub(crate) fn tab_players(host: &dyn ClientHost) -> Vec<(u128, String)> {
    let mut out = Vec::new();
    if let Ok(Some(tab)) = host.client_session().client_tab_list() {
        let _ = tab.visit_entries(&mut |e| {
            out.push((e.uuid(), e.name().to_owned()));
            ControlFlow::Continue(())
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::entries;

    fn opening(n: usize, cosmetic_types: bool) -> Opening {
        let json = if cosmetic_types {
            r#"{"add_cosmetic": true}"#
        } else {
            "{}"
        };
        let types = vec![
            crate::data::merge_slots([("curios:ring", json)])
                .remove("ring")
                .unwrap(),
        ];
        Opening {
            entries: entries(&types, |_| n),
            types,
        }
    }

    #[test]
    fn one_slot_sits_like_the_original() {
        // Measured on the original at GUI scale: a 32 wide frame ending one pixel left of the inventory, top aligned.
        let frame = frame_rect(2);
        assert_eq!(frame, [-33.0, 0.0, 32.0, 50.0]);
        assert_eq!(item_pos(frame, 0), [-25.0, 8.0]);
        assert_eq!(item_pos(frame, 1), [-25.0, 26.0]);
        assert_eq!(toggle_rect(item_pos(frame, 0)), [-13.0, 6.0, 6.0, 6.0]);
    }

    #[test]
    fn columns_fill_top_down_then_grow_left() {
        let frame = frame_rect(9);
        assert_eq!(frame, [-1.0 - 50.0, 0.0, 50.0, 158.0]);
        assert_eq!(item_pos(frame, 7)[1], 8.0 + 7.0 * 18.0);
        assert_eq!(item_pos(frame, 8), [-51.0 + 8.0 + 18.0, 8.0]);
    }

    #[test]
    fn pages_hold_forty_eight() {
        let op = opening(50, false);
        let p0 = place(&op, false, 0);
        assert_eq!((p0.cells, p0.pages, p0.page), (48, 2, 0));
        assert_eq!(p0.cell[47], Some(47));
        assert_eq!(p0.cell[48], None);
        let p1 = place(&op, false, 1);
        assert_eq!(
            (p1.cells, p1.cell[48], p1.cell[49], p1.cell[0]),
            (2, Some(0), Some(1), None)
        );
        assert_eq!(
            place(&op, false, 9).page,
            1,
            "past the end is the last page"
        );
    }

    #[test]
    fn the_cosmetic_view_shows_only_cosmetic_types() {
        assert_eq!(place(&opening(2, false), true, 0).cells, 0);
        assert_eq!(place(&opening(2, true), true, 0).cells, 2);
    }

    #[test]
    fn the_inventory_slots_sit_where_vanilla_puts_them() {
        let at = |i: usize| slots_at(i);
        fn slots_at(i: usize) -> [f32; 2] {
            base_slots()[i].clone().unwrap().position
        }
        assert_eq!(
            (at(0), at(8), at(9), at(35)),
            ([8.0, 142.0], [152.0, 142.0], [8.0, 84.0], [152.0, 120.0])
        );
        // armour from feet to head up the column, the off hand under the player box
        assert_eq!(
            (at(36), at(37), at(38), at(39), at(40)),
            (
                [8.0, 62.0],
                [8.0, 44.0],
                [8.0, 26.0],
                [8.0, 8.0],
                [77.0, 62.0]
            )
        );
        assert_eq!(
            (at(GRID), at(GRID + 3), at(RESULT)),
            ([98.0, 18.0], [116.0, 36.0], [154.0, 28.0])
        );
        // the curio slots start hidden, the screen shows them when it lays them out
        assert!(base_slots()[PLAYER..RESULT].iter().all(Option::is_none));
    }

    #[test]
    fn the_player_box_and_buttons_are_vanillas() {
        assert_eq!(PREVIEW, [26.0, 8.0, 49.0, 70.0]);
        assert_eq!(BACK_BUTTON, BUTTON);
    }
}
