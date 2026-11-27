//! Leaf components. Their logic (toggle, value mapping, entry activation) is plain methods so it
//! tests without the game; `draw` and the `on_*` events only wire it to the screen.
use crate::component_base;
use crate::layout::*;
use mod_api::client::hud_layout::Blend;
use mod_api::client::widgets::{EditKey, TextEdit};
use mod_api::{
    ClientHost, DrawContext, GuiBlitRegion, GuiEntity, GuiEntityLook, GuiEntityView, Identifier,
    ItemKey, ItemStack, Text,
};

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

type Callback<T> = Box<dyn FnMut(T) + Send>;

fn text_at(ctx: &mut dyn DrawContext, t: &Text, x: f32, y: f32, color: u32, shadow: bool) {
    let _ = ctx.text_with_font(&FONT, t, [x, y], color, shadow);
}

pub struct Label {
    base: Base,
    text: Text,
    max_width: Option<f32>,
    shadow: bool,
    color: Color,
    ha: HorizontalAlignment,
    va: VerticalAlignment,
    lines: Vec<(Text, f32)>,
}
pub fn label(text: Text) -> Label {
    Label {
        base: Base::default(),
        text,
        max_width: None,
        shadow: false,
        color: Color::WHITE,
        ha: HorizontalAlignment::Left,
        va: VerticalAlignment::Top,
        lines: Vec::new(),
    }
}
impl Label {
    pub fn max_width(mut self, px: f32) -> Self {
        self.max_width = Some(px);
        self
    }
    pub fn shadow(mut self, shadow: bool) -> Self {
        self.shadow = shadow;
        self
    }
    pub fn color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }
    /// Where the text sits when the label is larger than it.
    pub fn text_alignment(mut self, h: HorizontalAlignment, v: VerticalAlignment) -> Self {
        self.ha = h;
        self.va = v;
        self
    }
    pub fn set_text(&mut self, text: Text) {
        self.text = text;
        invalidate();
    }
}
impl Component for Label {
    component_base!();
    fn content_size(&mut self, m: &dyn Metrics, _: [f32; 2]) -> [f32; 2] {
        self.lines = m.lines(&self.text, self.max_width);
        [
            self.lines.iter().map(|l| l.1).fold(0.0, f32::max),
            self.lines.len() as f32 * LINE,
        ]
    }
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        let b = &self.base;
        let y0 = b.y + self.va.offset(b.h, self.lines.len() as f32 * LINE);
        for (i, (t, w)) in self.lines.iter().enumerate() {
            text_at(
                ctx,
                t,
                b.x + self.ha.offset(b.w, *w),
                y0 + i as f32 * LINE,
                self.color.0,
                self.shadow,
            );
        }
    }
}

pub struct Button {
    base: Base,
    text: Text,
    tw: f32,
    pub active: bool,
    on_press: Box<dyn FnMut() + Send>,
}
pub fn button(text: Text, on_press: impl FnMut() + Send + 'static) -> Button {
    Button {
        base: Base::default(),
        text,
        tw: 0.0,
        active: true,
        on_press: Box::new(on_press),
    }
}
impl Button {
    pub fn set_on_press(&mut self, f: impl FnMut() + Send + 'static) {
        self.on_press = Box::new(f);
    }
    pub fn press(&mut self) {
        if self.active {
            (self.on_press)();
        }
    }
}
impl Component for Button {
    component_base!();
    fn content_size(&mut self, m: &dyn Metrics, _: [f32; 2]) -> [f32; 2] {
        self.tw = m.width(&self.text);
        [self.tw + 12.0, 20.0]
    }
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        let b = &self.base;
        let sprite = match (self.active, b.hovered) {
            (false, _) => "widget/button_disabled",
            (_, true) => "widget/button_highlighted",
            _ => "widget/button",
        };
        ctx.gui_nine_slice(sprite, self.rect(), 0xFFFF_FFFF);
        let color = if self.active {
            0xFFFF_FFFF
        } else {
            0xFFA0_A0A0
        };
        text_at(
            ctx,
            &self.text,
            b.x + (b.w - self.tw) / 2.0,
            b.y + (b.h - LINE) / 2.0,
            color,
            true,
        );
    }
    fn on_mouse_down(&mut self, _: f32, _: f32, button: i32) -> bool {
        if button == 0 && self.active {
            self.press();
            return true;
        }
        false
    }
}

pub struct Checkbox {
    base: Base,
    text: Text,
    tw: f32,
    checked: bool,
    size: f32,
    on_changed: Option<Callback<bool>>,
}
pub fn checkbox(text: Text) -> Checkbox {
    Checkbox {
        base: Base::default(),
        text,
        tw: 0.0,
        checked: false,
        size: 17.0,
        on_changed: None,
    }
}
pub fn small_checkbox(text: Text) -> Checkbox {
    Checkbox {
        size: 12.0,
        ..checkbox(text)
    }
}
impl Checkbox {
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    pub fn on_changed(mut self, f: impl FnMut(bool) + Send + 'static) -> Self {
        self.set_on_changed(f);
        self
    }
    pub fn set_on_changed(&mut self, f: impl FnMut(bool) + Send + 'static) {
        self.on_changed = Some(Box::new(f));
    }
    pub fn is_checked(&self) -> bool {
        self.checked
    }
    pub fn toggle(&mut self) {
        self.checked = !self.checked;
        if let Some(f) = &mut self.on_changed {
            f(self.checked);
        }
    }
}
impl Component for Checkbox {
    component_base!();
    fn content_size(&mut self, m: &dyn Metrics, _: [f32; 2]) -> [f32; 2] {
        self.tw = m.width(&self.text);
        [self.size + 4.0 + self.tw, self.size]
    }
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        let b = &self.base;
        let sprite = match (self.checked, b.hovered) {
            (true, true) => "widget/checkbox_selected_highlighted",
            (true, false) => "widget/checkbox_selected",
            (false, true) => "widget/checkbox_highlighted",
            _ => "widget/checkbox",
        };
        ctx.sprite(
            sprite,
            [0.0, 0.0, 17.0, 17.0],
            [b.x, b.y, self.size, self.size],
            None,
        );
        text_at(
            ctx,
            &self.text,
            b.x + self.size + 4.0,
            b.y + (b.h - LINE) / 2.0,
            0xFFFF_FFFF,
            true,
        );
    }
    fn on_mouse_down(&mut self, _: f32, _: f32, button: i32) -> bool {
        if button == 0 {
            self.toggle();
        }
        button == 0
    }
}

const HANDLE: f32 = 8.0;
pub struct Slider {
    base: Base,
    t: f64,
    min: f64,
    max: f64,
    discrete: bool,
    dragging: bool,
    on_changed: Option<Callback<f64>>,
}
/// A continuous slider over 0..1; see [`Slider::range`].
pub fn slider() -> Slider {
    Slider {
        base: Base::sized(Sizing::Fixed(100.0), Sizing::Fixed(20.0)),
        t: 0.0,
        min: 0.0,
        max: 1.0,
        discrete: false,
        dragging: false,
        on_changed: None,
    }
}
pub fn discrete_slider(min: f64, max: f64) -> Slider {
    Slider {
        min,
        max,
        discrete: true,
        ..slider()
    }
}
impl Slider {
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.min = min;
        self.max = max;
        self
    }
    pub fn value(mut self, v: f64) -> Self {
        self.set_value(v);
        self
    }
    pub fn on_changed(mut self, f: impl FnMut(f64) + Send + 'static) -> Self {
        self.set_on_changed(f);
        self
    }
    pub fn set_on_changed(&mut self, f: impl FnMut(f64) + Send + 'static) {
        self.on_changed = Some(Box::new(f));
    }
    pub fn get_value(&self) -> f64 {
        let v = self.min + self.t * (self.max - self.min);
        if self.discrete { v.round() } else { v }
    }
    pub fn set_value(&mut self, v: f64) {
        let span = self.max - self.min;
        self.t = if span == 0.0 {
            0.0
        } else {
            ((v - self.min) / span).clamp(0.0, 1.0)
        };
        self.snap();
    }
    fn snap(&mut self) {
        let span = self.max - self.min;
        if self.discrete && span != 0.0 {
            self.t = (self.t * span).round() / span;
        }
    }
    /// Move the handle to pointer x; reports a changed value.
    pub fn drag_to(&mut self, mx: f32) {
        let old = self.get_value();
        self.t = (((mx - self.base.x - HANDLE / 2.0) / (self.base.w - HANDLE).max(1.0)) as f64)
            .clamp(0.0, 1.0);
        self.snap();
        let v = self.get_value();
        if v != old
            && let Some(f) = &mut self.on_changed
        {
            f(v);
        }
    }
}
impl Component for Slider {
    component_base!();
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        let b = &self.base;
        ctx.gui_nine_slice("widget/slider", self.rect(), 0xFFFF_FFFF);
        let handle = if b.hovered || self.dragging {
            "widget/slider_handle_highlighted"
        } else {
            "widget/slider_handle"
        };
        let hx = b.x + self.t as f32 * (b.w - HANDLE);
        ctx.gui_nine_slice(handle, [hx, b.y, HANDLE, b.h], 0xFFFF_FFFF);
        let s = if self.discrete {
            format!("{:.0}", self.get_value())
        } else {
            format!("{:.2}", self.get_value())
        };
        let tw = ctx.text_width(&s);
        ctx.text(
            &s,
            [b.x + (b.w - tw) / 2.0, b.y + (b.h - LINE) / 2.0],
            0xFFFF_FFFF,
            true,
        );
    }
    fn on_mouse_down(&mut self, x: f32, _: f32, button: i32) -> bool {
        self.dragging = button == 0;
        if self.dragging {
            self.drag_to(x);
        }
        self.dragging
    }
    fn on_mouse_drag(&mut self, x: f32, _: f32, _: f32, _: f32, _: i32) -> bool {
        if self.dragging {
            self.drag_to(x);
        }
        self.dragging
    }
    fn on_mouse_up(&mut self, _: f32, _: f32, _: i32) -> bool {
        std::mem::take(&mut self.dragging)
    }
}

pub struct TextBox {
    base: Base,
    edit: TextEdit,
    focused: bool,
    on_changed: Option<Callback<String>>,
}
pub fn text_box(horizontal: Sizing) -> TextBox {
    TextBox {
        base: Base::sized(horizontal, Sizing::Fixed(20.0)),
        edit: TextEdit::new(256),
        focused: false,
        on_changed: None,
    }
}
impl TextBox {
    pub fn text(mut self, text: &str) -> Self {
        self.edit.set_value(text);
        self
    }
    pub fn on_changed(mut self, f: impl FnMut(String) + Send + 'static) -> Self {
        self.set_on_changed(f);
        self
    }
    pub fn set_on_changed(&mut self, f: impl FnMut(String) + Send + 'static) {
        self.on_changed = Some(Box::new(f));
    }
    pub fn get_text(&self) -> &str {
        &self.edit.value
    }
    fn edited(&mut self, before: String) {
        if before != self.edit.value
            && let Some(f) = &mut self.on_changed
        {
            f(self.edit.value.clone());
        }
    }
}
impl Component for TextBox {
    component_base!();
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        let b = &self.base;
        ctx.gui_nine_slice(
            if self.focused {
                "widget/text_field_highlighted"
            } else {
                "widget/text_field"
            },
            self.rect(),
            0xFFFF_FFFF,
        );
        // shortcut: no selection highlight and no horizontal scroll to the caret; the tail is shown.
        let mut skip = 0;
        let mut shown = self.edit.value.as_str();
        while ctx.text_width(shown) > b.w - 8.0 {
            let Some(c) = shown.chars().next() else { break };
            shown = &shown[c.len_utf8()..];
            skip += 1;
        }
        let ty = b.y + (b.h - LINE) / 2.0;
        ctx.text(shown, [b.x + 4.0, ty], 0xFFE0_E0E0, true);
        if self.focused {
            let before: String = shown
                .chars()
                .take(self.edit.cursor.saturating_sub(skip))
                .collect();
            ctx.fill(
                [
                    b.x + 4.0 + ctx.text_width(&before),
                    ty - 1.0,
                    1.0,
                    LINE + 2.0,
                ],
                0xFFFF_FFFF,
            );
        }
    }
    fn on_mouse_down(&mut self, _: f32, _: f32, _: i32) -> bool {
        self.on_focus_gained();
        true
    }
    fn on_focus_gained(&mut self) {
        self.focused = true;
    }
    fn on_focus_lost(&mut self) {
        self.focused = false;
    }
    fn wants_input(&self) -> bool {
        self.focused
    }
    fn on_key_press(&mut self, key: &str, modifiers: u32) -> bool {
        let (ctrl, shift) = (modifiers & 2 != 0, modifiers & 1 != 0);
        let Some(name) = key.strip_prefix("key.keyboard.") else {
            return false;
        };
        let k = match name {
            "a" if ctrl => EditKey::SelectAll,
            "backspace" => EditKey::Backspace,
            "delete" => EditKey::Delete,
            "left" => EditKey::Left,
            "right" => EditKey::Right,
            "home" => EditKey::Home,
            "end" => EditKey::End,
            _ => return false,
        };
        if !self.focused {
            return false;
        }
        let before = self.edit.value.clone();
        self.edit.key(k, ctrl, shift);
        self.edited(before);
        true
    }
    fn on_char_typed(&mut self, c: char) -> bool {
        if !self.focused || c.is_control() {
            return false;
        }
        let before = self.edit.value.clone();
        self.edit.insert_text(&c.to_string());
        self.edited(before);
        true
    }
}

/// One row of a [`Dropdown`].
pub enum Entry {
    Button(Text, Box<dyn FnMut() + Send>),
    Checkbox(Text, bool, Callback<bool>),
    Nested(Text, Vec<Entry>),
}
impl Entry {
    fn text(&self) -> &Text {
        match self {
            Entry::Button(t, _) | Entry::Checkbox(t, ..) | Entry::Nested(t, _) => t,
        }
    }
}
const ROW: f32 = 12.0;
pub struct Dropdown {
    base: Base,
    label: Text,
    tw: f32,
    entries: Vec<Entry>,
    /// Indices of the nested entries currently open, outermost first.
    open: Vec<usize>,
    is_open: bool,
    col_w: f32,
}
pub fn dropdown(label: Text) -> Dropdown {
    Dropdown {
        base: Base::default(),
        label,
        tw: 0.0,
        entries: Vec::new(),
        open: Vec::new(),
        is_open: false,
        col_w: 0.0,
    }
}
fn widest(entries: &[Entry], m: &dyn Metrics) -> f32 {
    entries.iter().fold(0.0, |w, e| {
        let inner = if let Entry::Nested(_, sub) = e {
            widest(sub, m)
        } else {
            0.0
        };
        w.max(m.width(e.text()) + 18.0).max(inner)
    })
}
impl Dropdown {
    pub fn entry(mut self, text: Text, on_press: impl FnMut() + Send + 'static) -> Self {
        self.entries.push(Entry::Button(text, Box::new(on_press)));
        self
    }
    pub fn checkbox_entry(
        mut self,
        text: Text,
        checked: bool,
        on_changed: impl FnMut(bool) + Send + 'static,
    ) -> Self {
        self.entries
            .push(Entry::Checkbox(text, checked, Box::new(on_changed)));
        self
    }
    /// A submenu; `build` fills a dropdown whose entries become it.
    pub fn nested(mut self, text: Text, build: impl FnOnce(Dropdown) -> Dropdown) -> Self {
        self.entries.push(Entry::Nested(
            text,
            build(dropdown(Text::literal(""))).entries,
        ));
        self
    }
    pub fn is_open(&self) -> bool {
        self.is_open
    }
    /// Activate the entry at `path` (indices from the top list down): a button runs, a checkbox
    /// flips, a nested entry opens or closes its submenu; running one closes the dropdown.
    pub fn activate(&mut self, path: &[usize]) {
        let (mut list, mut entry) = (&mut self.entries, None);
        for (d, &i) in path.iter().enumerate() {
            let Some(e) = list.get_mut(i) else { return };
            if d + 1 == path.len() {
                entry = Some(e);
                break;
            }
            let Entry::Nested(_, sub) = e else { return };
            list = sub;
        }
        match entry {
            Some(Entry::Button(_, f)) => f(),
            Some(Entry::Checkbox(_, on, f)) => {
                *on = !*on;
                f(*on);
            }
            Some(Entry::Nested(..)) => {
                self.open = if self.open == path {
                    path[..path.len() - 1].to_vec()
                } else {
                    path.to_vec()
                };
                return;
            }
            None => return,
        }
        self.is_open = false;
        self.open.clear();
    }
    fn lists(&self) -> Vec<(Rect, &[Entry])> {
        let b = &self.base;
        let (mut x, mut y, mut list) = (b.x, b.y + b.h, self.entries.as_slice());
        let mut out = vec![([x, y, self.col_w, list.len() as f32 * ROW], list)];
        for &i in &self.open {
            let Some(Entry::Nested(_, sub)) = list.get(i) else {
                break;
            };
            (x, y, list) = (x + self.col_w, y + i as f32 * ROW, sub.as_slice());
            out.push(([x, y, self.col_w, list.len() as f32 * ROW], list));
        }
        out
    }
    fn entry_at(&self, px: f32, py: f32) -> Option<Vec<usize>> {
        if !self.is_open {
            return None;
        }
        // Deepest list first: it overlaps its parent.
        let lists = self.lists();
        let (depth, ([x, y, w, h], _)) = lists
            .iter()
            .enumerate()
            .rev()
            .find(|(_, ([x, y, w, h], _))| px >= *x && px < x + w && py >= *y && py < y + h)?;
        let _ = (x, w, h);
        let mut path = self.open[..depth].to_vec();
        path.push(((py - y) / ROW) as usize);
        Some(path)
    }
}
impl Component for Dropdown {
    component_base!();
    fn content_size(&mut self, m: &dyn Metrics, _: [f32; 2]) -> [f32; 2] {
        self.tw = m.width(&self.label);
        self.col_w = widest(&self.entries, m);
        [self.tw + 20.0, 20.0]
    }
    fn hit(&self, x: f32, y: f32) -> bool {
        let [rx, ry, w, h] = self.rect();
        (x >= rx && x < rx + w && y >= ry && y < ry + h) || self.entry_at(x, y).is_some()
    }
    fn draw(&mut self, ctx: &mut dyn DrawContext, mouse: [f32; 2], _: f32) {
        let b = &self.base;
        let sprite = if b.hovered || self.is_open {
            "widget/button_highlighted"
        } else {
            "widget/button"
        };
        ctx.gui_nine_slice(sprite, self.rect(), 0xFFFF_FFFF);
        text_at(
            ctx,
            &self.label,
            b.x + 6.0,
            b.y + (b.h - LINE) / 2.0,
            0xFFFF_FFFF,
            true,
        );
        ctx.text(
            "v",
            [b.x + b.w - 11.0, b.y + (b.h - LINE) / 2.0],
            0xFFFF_FFFF,
            true,
        );
        if !self.is_open {
            return;
        }
        let hover = self.entry_at(mouse[0], mouse[1]);
        for (depth, ([x, y, w, h], list)) in self.lists().into_iter().enumerate() {
            ctx.fill([x - 1.0, y - 1.0, w + 2.0, h + 2.0], 0xFF00_0000);
            ctx.fill([x, y, w, h], 0xFF22_2222);
            for (i, e) in list.iter().enumerate() {
                let ry = y + i as f32 * ROW;
                let mut path = self.open[..depth.min(self.open.len())].to_vec();
                path.push(i);
                if hover.as_ref().is_some_and(|p| *p == path) || self.open.get(depth) == Some(&i) {
                    ctx.fill([x, ry, w, ROW], 0x40FF_FFFF);
                }
                let (mark, tail) = match e {
                    Entry::Checkbox(_, on, _) => (if *on { "[x] " } else { "[ ] " }, ""),
                    Entry::Nested(..) => ("", " >"),
                    Entry::Button(..) => ("", ""),
                };
                ctx.text(mark, [x + 3.0, ry + 2.0], 0xFFFF_FFFF, false);
                let mw = ctx.text_width(mark);
                text_at(ctx, e.text(), x + 3.0 + mw, ry + 2.0, 0xFFFF_FFFF, false);
                ctx.text(tail, [x + w - 12.0, ry + 2.0], 0xFFFF_FFFF, false);
            }
        }
    }
    fn on_mouse_down(&mut self, x: f32, y: f32, button: i32) -> bool {
        if button != 0 {
            return false;
        }
        if let Some(path) = self.entry_at(x, y) {
            self.activate(&path);
        } else {
            self.is_open = !self.is_open;
            self.open.clear();
        }
        true
    }
    fn on_focus_lost(&mut self) {
        self.is_open = false;
        self.open.clear();
    }
}

pub struct Texture {
    base: Base,
    id: Option<Identifier>,
    region: GuiBlitRegion,
}
/// A region of `id` (`mymod:textures/gui/x.png`), `w` by `h` starting at `u`, `v` in a `tex_w` by `tex_h` image.
pub fn texture(id: &str, u: f32, v: f32, w: i32, h: i32, tex_w: i32, tex_h: i32) -> Texture {
    Texture {
        base: Base::sized(Sizing::Fixed(w as f32), Sizing::Fixed(h as f32)),
        id: Identifier::parse(id).ok(),
        region: GuiBlitRegion::new([u, v], [w, h], [tex_w, tex_h]),
    }
}
impl Component for Texture {
    component_base!();
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        let Some(id) = &self.id else { return };
        let (rect, region) = (self.rect(), self.region);
        let _ = ctx.draw_gui(&mut |c| c.texture(id, rect, region, 0xFFFF_FFFF));
    }
}

pub struct Sprite {
    base: Base,
    id: String,
}
/// A GUI atlas sprite, 16 by 16 unless sized otherwise.
pub fn sprite(id: &str) -> Sprite {
    Sprite {
        base: Base::sized(Sizing::Fixed(16.0), Sizing::Fixed(16.0)),
        id: id.to_owned(),
    }
}
impl Component for Sprite {
    component_base!();
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        let (rect, id) = (self.rect(), self.id.as_str());
        let _ = ctx.draw_gui(&mut |c| c.blit_sprite(id, rect, None, 0xFFFF_FFFF, Blend::Textured));
    }
}

pub struct Item {
    base: Base,
    stack: Option<ItemStack>,
    /// An id and count a host has not turned into a stack yet (see [`item_by_id`]).
    pending: Option<(String, u32)>,
}
/// An item icon. The game's item tooltip is not reachable from a draw call, so give it a `.tooltip(..)`.
pub fn item(stack: ItemStack) -> Item {
    Item {
        base: Base::sized(Sizing::Fixed(16.0), Sizing::Fixed(16.0)),
        stack: Some(stack),
        pending: None,
    }
}
static WANTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static KNOWN: LazyLock<Mutex<HashMap<String, ItemKey>>> = LazyLock::new(Default::default);
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// An item icon by id, for models: only a host can turn an id into an item, so the stack is made
/// on the first draw after a screen or the HUD has had a host to ask.
pub fn item_by_id(id: &str, count: u32) -> Item {
    lock(&WANTED).push(id.to_owned());
    Item {
        stack: None,
        pending: Some((id.to_owned(), count)),
        ..item_blank()
    }
}
fn item_blank() -> Item {
    Item {
        base: Base::sized(Sizing::Fixed(16.0), Sizing::Fixed(16.0)),
        stack: None,
        pending: None,
    }
}
pub(crate) fn resolve_items(host: &dyn ClientHost) {
    let mut wanted = lock(&WANTED);
    for id in wanted.drain(..) {
        match Identifier::parse(&id).ok().and_then(|i| host.item_key(&i)) {
            Some(k) => drop(lock(&KNOWN).insert(id, k)),
            None => log::warn!("owo: no item {id:?}"),
        }
    }
}
impl Component for Item {
    component_base!();
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        if let Some((id, n)) = &self.pending
            && let Some(k) = lock(&KNOWN).get(id)
        {
            self.stack = ItemStack::new(*k, *n);
            self.pending = None;
        }
        let b = &self.base;
        if let Some(stack) = &self.stack {
            ctx.item_stack(stack, [b.x, b.y], b.w.min(b.h));
        }
    }
}

pub struct Entity {
    base: Base,
    entity: GuiEntity,
    scale: f32,
}
/// A living entity of `kind` (`minecraft:zombie`) turned toward the cursor.
pub fn entity(kind: &str) -> Entity {
    Entity {
        base: Base::sized(Sizing::Fixed(40.0), Sizing::Fixed(60.0)),
        entity: GuiEntity::kind(kind),
        scale: 25.0,
    }
}
impl Entity {
    /// GUI pixels per block.
    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
}
impl Component for Entity {
    component_base!();
    fn draw(&mut self, ctx: &mut dyn DrawContext, mouse: [f32; 2], _: f32) {
        let [x, y, w, h] = self.rect();
        let _ = ctx.entity(
            &self.entity,
            GuiEntityView::new(
                [x, y, x + w, y + h],
                self.scale,
                0.0625,
                GuiEntityLook::At(mouse),
            ),
        );
    }
}

/// A filled or gradient rectangle; with nothing to fill, a spacer.
pub struct BoxComponent {
    base: Base,
    top: Color,
    bottom: Color,
    filled: bool,
}
pub fn box_(width: f32, height: f32) -> BoxComponent {
    BoxComponent {
        base: Base::sized(Sizing::Fixed(width), Sizing::Fixed(height)),
        top: Color::WHITE,
        bottom: Color::WHITE,
        filled: true,
    }
}
pub fn spacer() -> BoxComponent {
    BoxComponent {
        base: Base::sized(Sizing::Expand(100.0), Sizing::Expand(100.0)),
        filled: false,
        ..box_(0.0, 0.0)
    }
}
impl BoxComponent {
    pub fn color(mut self, color: Color) -> Self {
        (self.top, self.bottom) = (color, color);
        self
    }
    pub fn gradient(mut self, top: Color, bottom: Color) -> Self {
        (self.top, self.bottom) = (top, bottom);
        self
    }
}
impl Component for BoxComponent {
    component_base!();
    fn draw(&mut self, ctx: &mut dyn DrawContext, _: [f32; 2], _: f32) {
        if !self.filled {
            return;
        }
        if self.top == self.bottom {
            ctx.fill(self.rect(), self.top.0);
        } else {
            ctx.fill_gradient(self.rect(), self.top.0, self.bottom.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as M};

    #[test]
    fn slider_maps_pointer_to_continuous_and_discrete_values() {
        let seen = Arc::new(M::new(Vec::new()));
        let log = seen.clone();
        let mut s = slider()
            .range(10.0, 20.0)
            .on_changed(move |v| log.lock().unwrap().push(v));
        s.base.x = 100.0;
        s.base.w = 108.0; // 100 px of travel beside the 8 px handle
        s.drag_to(104.0);
        assert_eq!(s.get_value(), 10.0);
        s.drag_to(154.0);
        assert_eq!(s.get_value(), 15.0);
        s.drag_to(1000.0);
        assert_eq!(s.get_value(), 20.0);
        assert_eq!(*seen.lock().unwrap(), vec![15.0, 20.0]);

        let mut d = discrete_slider(0.0, 4.0);
        d.base.w = 108.0;
        d.drag_to(60.0); // t = 0.52 snaps to 2 of 4
        assert_eq!(d.get_value(), 2.0);
        d.set_value(3.4);
        assert_eq!(d.get_value(), 3.0);
    }

    #[test]
    fn checkbox_toggles_and_reports() {
        let seen = Arc::new(M::new(Vec::new()));
        let log = seen.clone();
        let mut c = checkbox(Text::literal("x")).on_changed(move |on| log.lock().unwrap().push(on));
        c.toggle();
        c.toggle();
        assert!(!c.is_checked());
        assert_eq!(*seen.lock().unwrap(), vec![true, false]);
    }

    #[test]
    fn dropdown_entries_run_their_callbacks() {
        let seen = Arc::new(M::new(Vec::<String>::new()));
        let (a, b, c) = (seen.clone(), seen.clone(), seen.clone());
        let mut d = dropdown(Text::literal("menu"))
            .entry(Text::literal("one"), move || {
                a.lock().unwrap().push("one".into())
            })
            .checkbox_entry(Text::literal("two"), false, move |on| {
                b.lock().unwrap().push(format!("two={on}"))
            })
            .nested(Text::literal("more"), |n| {
                n.entry(Text::literal("deep"), move || {
                    c.lock().unwrap().push("deep".into())
                })
            });
        d.is_open = true;
        d.activate(&[2]);
        assert_eq!(d.open, vec![2]);
        assert!(d.is_open());
        d.activate(&[2, 0]);
        d.is_open = true;
        d.activate(&[1]);
        d.activate(&[0]);
        assert_eq!(*seen.lock().unwrap(), vec!["deep", "two=true", "one"]);
        assert!(!d.is_open());
        d.activate(&[9]); // out of range: ignored
    }

    #[test]
    fn dropdown_finds_the_row_under_the_pointer() {
        let mut d = dropdown(Text::literal("menu"))
            .entry(Text::literal("a"), || {})
            .nested(Text::literal("n"), |n| n.entry(Text::literal("b"), || {}));
        d.inflate(&Mono, [200.0, 200.0]);
        d.mount(0.0, 0.0); // header 0..20, list below at 20, 12 px rows
        d.is_open = true;
        assert_eq!(d.entry_at(5.0, 33.0), Some(vec![1]));
        d.activate(&[1]);
        let x = d.col_w + 1.0; // the submenu opens beside its row, level 1 starts at y 32
        assert_eq!(d.entry_at(x, 34.0), Some(vec![1, 0]));
        assert_eq!(d.entry_at(500.0, 500.0), None);
    }
}
