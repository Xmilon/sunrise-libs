//! Sizing, insets, alignment, colour, surfaces and the `Component` trait: owo's two-pass model.
//! Inflate sizes a component inside the space it is given, mount then positions it.
use mod_api::{DrawContext, Identifier, Text};
use std::any::Any;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

pub type Rect = [f32; 4];
pub const LINE: f32 = 9.0;
pub(crate) static FONT: LazyLock<Identifier> =
    LazyLock::new(|| Identifier::parse("minecraft:default").unwrap());
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// Ask the screen or HUD root to lay out again before its next draw.
pub fn invalidate() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}
/// Changes whenever `invalidate` is called; a root re-lays out when its copy is stale.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sizing {
    Fixed(f32),
    /// Content plus this padding on both sides.
    Content(f32),
    /// Percent of the space the parent offers.
    Fill(f32),
    /// Percent weight of the main-axis space left in a flow; elsewhere it fills.
    Expand(f32),
}
impl Sizing {
    pub fn fixed(px: f32) -> Self {
        Self::Fixed(px)
    }
    pub fn content(padding: f32) -> Self {
        Self::Content(padding)
    }
    pub fn fill(percent: f32) -> Self {
        Self::Fill(percent)
    }
    pub fn expand(percent: f32) -> Self {
        Self::Expand(percent)
    }
    pub fn resolve(self, space: f32, content: f32) -> f32 {
        match self {
            Self::Fixed(px) => px,
            Self::Content(pad) => content + 2.0 * pad,
            Self::Fill(p) => space * p / 100.0,
            Self::Expand(_) => space,
        }
    }
}
impl Default for Sizing {
    fn default() -> Self {
        Self::Content(0.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub top: f32,
    pub bottom: f32,
    pub left: f32,
    pub right: f32,
}
impl Insets {
    pub fn of(top: f32, bottom: f32, left: f32, right: f32) -> Self {
        Self {
            top,
            bottom,
            left,
            right,
        }
    }
    pub fn all(n: f32) -> Self {
        Self::of(n, n, n, n)
    }
    pub fn vertical(v: f32) -> Self {
        Self::of(v, v, 0.0, 0.0)
    }
    pub fn horizontal(h: f32) -> Self {
        Self::of(0.0, 0.0, h, h)
    }
    pub fn both(h: f32, v: f32) -> Self {
        Self::of(v, v, h, h)
    }
    pub fn h(&self) -> f32 {
        self.left + self.right
    }
    pub fn v(&self) -> f32 {
        self.top + self.bottom
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Positioning {
    #[default]
    Layout,
    Absolute(f32, f32),
    Relative(f32, f32),
}
impl Positioning {
    pub fn layout() -> Self {
        Self::Layout
    }
    pub fn absolute(x: f32, y: f32) -> Self {
        Self::Absolute(x, y)
    }
    pub fn relative(x_percent: f32, y_percent: f32) -> Self {
        Self::Relative(x_percent, y_percent)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum HorizontalAlignment {
    #[default]
    Left,
    Center,
    Right,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum VerticalAlignment {
    #[default]
    Top,
    Center,
    Bottom,
}
fn aligned(k: f32, space: f32, size: f32) -> f32 {
    ((space - size) * k).max(0.0)
}
impl HorizontalAlignment {
    pub fn offset(self, space: f32, size: f32) -> f32 {
        aligned([0.0, 0.5, 1.0][self as usize], space, size)
    }
}
impl VerticalAlignment {
    pub fn offset(self, space: f32, size: f32) -> f32 {
        aligned([0.0, 0.5, 1.0][self as usize], space, size)
    }
}

/// ARGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);
impl Color {
    pub const WHITE: Color = Color(0xFFFF_FFFF);
    pub const BLACK: Color = Color(0xFF00_0000);
    pub const GRAY: Color = Color(0xFF80_8080);
    pub const RED: Color = Color(0xFFFF_5555);
    pub const GREEN: Color = Color(0xFF55_FF55);
    pub const BLUE: Color = Color(0xFF55_55FF);
    pub const YELLOW: Color = Color(0xFFFF_FF55);
    pub const TRANSPARENT: Color = Color(0);
    pub fn from_rgb(rgb: u32) -> Self {
        Self(0xFF00_0000 | (rgb & 0xFF_FFFF))
    }
    pub fn from_argb(argb: u32) -> Self {
        Self(argb)
    }
}

/// Text and wrapping measurement; the game's font in play, a fixed width in tests.
pub trait Metrics {
    fn width(&self, text: &Text) -> f32;
    /// `text` split to lines at most `max` wide, each with its width.
    fn lines(&self, text: &Text, max: Option<f32>) -> Vec<(Text, f32)>;
}
pub(crate) struct Gui<'a>(pub &'a dyn DrawContext);
impl Metrics for Gui<'_> {
    fn width(&self, text: &Text) -> f32 {
        let d: &dyn DrawContext = self.0;
        d.with_tooltip_font(&FONT, |f| f.width(text).unwrap_or(0) as f32)
    }
    fn lines(&self, text: &Text, max: Option<f32>) -> Vec<(Text, f32)> {
        let d: &dyn DrawContext = self.0;
        d.with_tooltip_font(&FONT, |f| {
            let parts = match max {
                Some(m) => f
                    .split(text, m as i32)
                    .unwrap_or_else(|_| vec![text.clone()]),
                None => vec![text.clone()],
            };
            parts
                .into_iter()
                .map(|t| {
                    let w = f.width(&t).unwrap_or(0) as f32;
                    (t, w)
                })
                .collect()
        })
    }
}
#[cfg(test)]
pub(crate) struct Mono;
#[cfg(test)]
impl Metrics for Mono {
    fn width(&self, t: &Text) -> f32 {
        match &t.content {
            mod_api::text::TextContent::Literal(s) => s.chars().count() as f32 * 6.0,
            _ => 0.0,
        }
    }
    fn lines(&self, t: &Text, _: Option<f32>) -> Vec<(Text, f32)> {
        vec![(t.clone(), self.width(t))]
    }
}

type SurfaceFn = dyn Fn(&mut dyn DrawContext, Rect) + Send + Sync;
/// Draws a background behind a component, in its rectangle.
#[derive(Clone)]
pub struct Surface(Arc<SurfaceFn>);
impl Surface {
    fn new(f: impl Fn(&mut dyn DrawContext, Rect) + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }
    pub fn draw(&self, ctx: &mut dyn DrawContext, rect: Rect) {
        (self.0)(ctx, rect)
    }
    pub fn and(self, other: Surface) -> Self {
        Self::new(move |c, r| {
            self.draw(c, r);
            other.draw(c, r);
        })
    }
    fn slice(sprite: &'static str, tint: u32) -> Self {
        Self::new(move |c, r| c.gui_nine_slice(sprite, r, tint))
    }
    pub fn panel() -> Self {
        Self::slice("popup/background", 0xFFFF_FFFF)
    }
    pub fn dark_panel() -> Self {
        Self::slice("popup/background", 0xFF70_7070)
    }
    pub fn panel_inset() -> Self {
        Self::slice("widget/text_field", 0xFFFF_FFFF)
    }
    pub fn tooltip() -> Self {
        Self::slice("tooltip/background", 0xFFFF_FFFF)
            .and(Self::slice("tooltip/frame", 0xFFFF_FFFF))
    }
    pub fn vanilla_translucent() -> Self {
        Self::new(|c, r| c.fill_gradient(r, 0xC010_1010, 0xD010_1010))
    }
    pub fn flat(color: Color) -> Self {
        Self::new(move |c, r| c.fill(r, color.0))
    }
    pub fn outline(color: Color) -> Self {
        Self::new(move |c, [x, y, w, h]| {
            for r in [
                [x, y, w, 1.0],
                [x, y + h - 1.0, w, 1.0],
                [x, y + 1.0, 1.0, h - 2.0],
                [x + w - 1.0, y + 1.0, 1.0, h - 2.0],
            ] {
                c.fill(r, color.0);
            }
        })
    }
}

/// State every component carries.
pub struct Base {
    pub hs: Sizing,
    pub vs: Sizing,
    pub margins: Insets,
    pub positioning: Positioning,
    pub tooltip: Option<Text>,
    pub id: Option<String>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub hovered: bool,
}
impl Default for Base {
    fn default() -> Self {
        Self {
            hs: Sizing::default(),
            vs: Sizing::default(),
            margins: Insets::default(),
            positioning: Positioning::Layout,
            tooltip: None,
            id: None,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            hovered: false,
        }
    }
}
impl Base {
    pub fn sized(hs: Sizing, vs: Sizing) -> Self {
        Self {
            hs,
            vs,
            ..Self::default()
        }
    }
}

/// The base-state plumbing every component needs; put it in the `impl Component` block.
#[macro_export]
macro_rules! component_base {
    () => {
        $crate::component_base!(no_find);
        fn find(&mut self, id: &str) -> Option<&mut dyn $crate::Component> {
            if self.base.id.as_deref() == Some(id) {
                Some(self)
            } else {
                None
            }
        }
    };
    (no_find) => {
        fn base(&self) -> &$crate::Base {
            &self.base
        }
        fn base_mut(&mut self) -> &mut $crate::Base {
            &mut self.base
        }
        fn as_any(&self) -> &dyn ::std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn ::std::any::Any {
            self
        }
        fn into_any(self: Box<Self>) -> Box<dyn ::std::any::Any> {
            self
        }
    };
}

pub trait Component: Send + 'static {
    fn base(&self) -> &Base;
    fn base_mut(&mut self) -> &mut Base;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
    /// This component or the descendant with `id`.
    fn find(&mut self, id: &str) -> Option<&mut dyn Component>;

    fn sizing(mut self, horizontal: Sizing, vertical: Sizing) -> Self
    where
        Self: Sized,
    {
        self.base_mut().hs = horizontal;
        self.base_mut().vs = vertical;
        self
    }
    fn margins(mut self, margins: Insets) -> Self
    where
        Self: Sized,
    {
        self.base_mut().margins = margins;
        self
    }
    fn positioning(mut self, positioning: Positioning) -> Self
    where
        Self: Sized,
    {
        self.base_mut().positioning = positioning;
        self
    }
    fn tooltip(mut self, text: Text) -> Self
    where
        Self: Sized,
    {
        self.base_mut().tooltip = Some(text);
        self
    }
    fn id(mut self, id: impl Into<String>) -> Self
    where
        Self: Sized,
    {
        self.base_mut().id = Some(id.into());
        self
    }

    /// Natural size, before any `Content` padding.
    fn content_size(&mut self, _m: &dyn Metrics, _space: [f32; 2]) -> [f32; 2] {
        [0.0; 2]
    }
    /// Size this component inside `space`.
    fn inflate(&mut self, m: &dyn Metrics, space: [f32; 2]) {
        let c = self.content_size(m, space);
        let b = self.base_mut();
        b.w = b.hs.resolve(space[0], c[0]);
        b.h = b.vs.resolve(space[1], c[1]);
    }
    /// Place this component's top-left corner.
    fn mount(&mut self, x: f32, y: f32) {
        let b = self.base_mut();
        b.x = x;
        b.y = y;
    }
    fn rect(&self) -> Rect {
        let b = self.base();
        [b.x, b.y, b.w, b.h]
    }
    fn hit(&self, x: f32, y: f32) -> bool {
        let [rx, ry, w, h] = self.rect();
        x >= rx && x < rx + w && y >= ry && y < ry + h
    }
    fn tooltip_at(&self, x: f32, y: f32) -> Option<&Text> {
        self.base().tooltip.as_ref().filter(|_| self.hit(x, y))
    }
    fn draw(&mut self, ctx: &mut dyn DrawContext, mouse: [f32; 2], delta: f32);

    fn mouse_enter(&mut self) {}
    fn mouse_leave(&mut self) {}
    fn on_mouse_down(&mut self, _x: f32, _y: f32, _button: i32) -> bool {
        false
    }
    fn on_mouse_up(&mut self, _x: f32, _y: f32, _button: i32) -> bool {
        false
    }
    fn on_mouse_scroll(&mut self, _x: f32, _y: f32, _amount: f64) -> bool {
        false
    }
    fn on_mouse_drag(&mut self, _x: f32, _y: f32, _dx: f32, _dy: f32, _button: i32) -> bool {
        false
    }
    /// `key` as the game names it (`key.keyboard.enter`); `modifiers` are GLFW's (shift 1, ctrl 2).
    fn on_key_press(&mut self, _key: &str, _modifiers: u32) -> bool {
        false
    }
    fn on_char_typed(&mut self, _c: char) -> bool {
        false
    }
    fn on_focus_gained(&mut self) {}
    fn on_focus_lost(&mut self) {}
    /// A focused text box wants typing before screen hotkeys.
    fn wants_input(&self) -> bool {
        false
    }
}
