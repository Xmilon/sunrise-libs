//! Containers: one `Container` type whose `Kind` picks how its children are sized and placed.
use crate::component_base;
use crate::layout::*;
use mod_api::{DrawContext, Text};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Axis {
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollbarStyle {
    Vanilla,
    Flat,
    Thin,
}
impl ScrollbarStyle {
    fn thickness(self) -> f32 {
        match self {
            Self::Vanilla => 6.0,
            Self::Flat => 4.0,
            Self::Thin => 2.0,
        }
    }
}

const HEADER: f32 = 14.0;
const MIN_THUMB: f32 = 8.0;
const WHEEL: f32 = 10.0;

/// Scroll offset kept inside `0..=content - view`.
pub fn clamp_scroll(offset: f32, content: f32, view: f32) -> f32 {
    offset.clamp(0.0, (content - view).max(0.0))
}
/// Length of the scrollbar thumb on a track of `track` px.
pub fn thumb_len(content: f32, view: f32, track: f32) -> f32 {
    if content <= view {
        track
    } else {
        (track * view / content).clamp(MIN_THUMB.min(track), track)
    }
}

enum Kind {
    Flow(Axis),
    TextFlow,
    Grid(usize, usize),
    Stack,
    Scroll {
        axis: Axis,
        style: ScrollbarStyle,
        offset: f32,
        bar_drag: bool,
    },
    Collapsible {
        title: Text,
        expanded: bool,
        tw: f32,
    },
    Draggable {
        drag: [f32; 2],
        home: [f32; 2],
        held: bool,
    },
    Overlay,
}

pub struct Container {
    base: Base,
    kind: Kind,
    children: Vec<Box<dyn Component>>,
    gap: f32,
    padding: Insets,
    surface: Option<Surface>,
    ha: HorizontalAlignment,
    va: VerticalAlignment,
    /// Children's size from the last inflate.
    content: [f32; 2],
}

fn container(kind: Kind, h: Sizing, v: Sizing) -> Container {
    Container {
        base: Base::sized(h, v),
        kind,
        children: Vec::new(),
        gap: 0.0,
        padding: Insets::default(),
        surface: None,
        ha: HorizontalAlignment::Left,
        va: VerticalAlignment::Top,
        content: [0.0; 2],
    }
}
pub fn vertical_flow(h: Sizing, v: Sizing) -> Container {
    container(Kind::Flow(Axis::Vertical), h, v)
}
pub fn horizontal_flow(h: Sizing, v: Sizing) -> Container {
    container(Kind::Flow(Axis::Horizontal), h, v)
}
/// Left to right, wrapping at the container's width.
pub fn ltr_text_flow(h: Sizing, v: Sizing) -> Container {
    container(Kind::TextFlow, h, v)
}
pub fn grid(h: Sizing, v: Sizing, rows: usize, cols: usize) -> Container {
    container(Kind::Grid(rows.max(1), cols.max(1)), h, v)
}
/// Children overlap, each aligned in the container.
pub fn stack(h: Sizing, v: Sizing) -> Container {
    container(Kind::Stack, h, v)
}
fn scroll(axis: Axis, h: Sizing, v: Sizing, child: impl Component) -> Container {
    container(
        Kind::Scroll {
            axis,
            style: ScrollbarStyle::Vanilla,
            offset: 0.0,
            bar_drag: false,
        },
        h,
        v,
    )
    .child(child)
}
pub fn vertical_scroll(h: Sizing, v: Sizing, child: impl Component) -> Container {
    scroll(Axis::Vertical, h, v, child)
}
pub fn horizontal_scroll(h: Sizing, v: Sizing, child: impl Component) -> Container {
    scroll(Axis::Horizontal, h, v, child)
}
pub fn collapsible(h: Sizing, v: Sizing, title: Text, expanded: bool) -> Container {
    container(
        Kind::Collapsible {
            title,
            expanded,
            tw: 0.0,
        },
        h,
        v,
    )
}
/// Drag it with the mouse to move it.
pub fn draggable(h: Sizing, v: Sizing, child: impl Component) -> Container {
    container(
        Kind::Draggable {
            drag: [0.0; 2],
            home: [0.0; 2],
            held: false,
        },
        h,
        v,
    )
    .child(child)
}
/// A modal layer: dims the window, centres its child and swallows every mouse event.
pub fn overlay(child: impl Component) -> Container {
    let mut c = container(Kind::Overlay, Sizing::Fill(100.0), Sizing::Fill(100.0)).child(child);
    c.base.positioning = Positioning::Absolute(0.0, 0.0);
    c.alignment(HorizontalAlignment::Center, VerticalAlignment::Center)
}

fn outer(c: &dyn Component) -> [f32; 2] {
    let b = c.base();
    [b.w + b.margins.h(), b.h + b.margins.v()]
}
fn inside(r: Rect, x: f32, y: f32) -> bool {
    x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
}
fn set_hover(c: &mut dyn Component, hovered: bool) {
    if hovered != c.base().hovered {
        c.base_mut().hovered = hovered;
        if hovered {
            c.mouse_enter()
        } else {
            c.mouse_leave()
        }
    }
}

impl Container {
    pub fn child(mut self, c: impl Component) -> Self {
        self.children.push(Box::new(c));
        self
    }
    pub fn children(mut self, cs: impl IntoIterator<Item = Box<dyn Component>>) -> Self {
        self.children.extend(cs);
        self
    }
    pub fn add_child(&mut self, c: impl Component) -> &mut Self {
        self.children.push(Box::new(c));
        self
    }
    pub fn add_boxed(&mut self, c: Box<dyn Component>) {
        self.children.push(c);
    }
    /// Removes the direct child with `id`.
    pub fn remove_child(&mut self, id: &str) -> bool {
        let before = self.children.len();
        self.children.retain(|c| c.base().id.as_deref() != Some(id));
        invalidate();
        self.children.len() != before
    }
    pub fn clear_children(&mut self) {
        self.children.clear();
        invalidate();
    }
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
    pub fn padding(mut self, padding: Insets) -> Self {
        self.padding = padding;
        self
    }
    pub fn surface(mut self, surface: Surface) -> Self {
        self.surface = Some(surface);
        self
    }
    pub fn alignment(mut self, h: HorizontalAlignment, v: VerticalAlignment) -> Self {
        (self.ha, self.va) = (h, v);
        self
    }
    pub fn scrollbar(mut self, style: ScrollbarStyle) -> Self {
        if let Kind::Scroll { style: s, .. } = &mut self.kind {
            *s = style;
        }
        self
    }
    /// The descendant with `id`, as a `T`; `None` for no such id or another type.
    pub fn child_by_id<T: Component>(&mut self, id: &str) -> Option<&mut T> {
        for c in &mut self.children {
            if let Some(found) = c.find(id) {
                return found.as_any_mut().downcast_mut();
            }
        }
        None
    }

    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }
    /// The smallest rectangle holding every child.
    pub fn children_bounds(&self) -> Rect {
        let mut it = self.children.iter().map(|c| c.rect());
        let Some(first) = it.next() else {
            return [0.0; 4];
        };
        let [x0, y0, x1, y1] = it.fold(
            [first[0], first[1], first[0] + first[2], first[1] + first[3]],
            |a, r| {
                [
                    a[0].min(r[0]),
                    a[1].min(r[1]),
                    a[2].max(r[0] + r[2]),
                    a[3].max(r[1] + r[3]),
                ]
            },
        );
        [x0, y0, x1 - x0, y1 - y0]
    }

    fn pad(&self) -> Insets {
        let mut p = self.padding;
        if matches!(self.kind, Kind::Collapsible { .. }) {
            p.top += HEADER;
        }
        p
    }
    fn shown(&self) -> bool {
        !matches!(
            self.kind,
            Kind::Collapsible {
                expanded: false,
                ..
            }
        )
    }
    fn live(&mut self) -> &mut [Box<dyn Component>] {
        if self.shown() {
            &mut self.children
        } else {
            &mut []
        }
    }
    fn flow_axis(&self) -> Option<usize> {
        match &self.kind {
            Kind::Flow(a) | Kind::Scroll { axis: a, .. } => Some(*a as usize),
            Kind::Collapsible { .. } | Kind::Draggable { .. } => Some(1),
            _ => None,
        }
    }
    fn align(&self, axis: usize, space: f32, size: f32) -> f32 {
        if axis == 0 {
            self.ha.offset(space, size)
        } else {
            self.va.offset(space, size)
        }
    }
    fn inner(&self) -> Rect {
        let (p, b) = (self.pad(), &self.base);
        [
            b.x + p.left,
            b.y + p.top,
            (b.w - p.h()).max(0.0),
            (b.h - p.v()).max(0.0),
        ]
    }

    /// Where each child's outer box (margins included) goes relative to the inner top-left, and
    /// the size they take together. Pure over the children's current sizes.
    fn place(&self, inner: [f32; 2]) -> (Vec<[f32; 2]>, [f32; 2]) {
        let kids = &self.children;
        let lay: Vec<usize> = (0..kids.len())
            .filter(|&i| kids[i].base().positioning == Positioning::Layout)
            .collect();
        let gaps = self.gap * lay.len().saturating_sub(1) as f32;
        let mut pos = vec![[0.0; 2]; kids.len()];
        let mut content = [0.0; 2];
        if let Some(a) = self.flow_axis() {
            let c = 1 - a;
            let total = gaps + lay.iter().map(|&i| outer(kids[i].as_ref())[a]).sum::<f32>();
            let mut cur = self.align(a, inner[a], total);
            for &i in &lay {
                let o = outer(kids[i].as_ref());
                pos[i][a] = cur;
                pos[i][c] = self.align(c, inner[c], o[c]);
                cur += o[a] + self.gap;
                content[c] = f32::max(content[c], o[c]);
            }
            content[a] = total;
        } else {
            match self.kind {
                Kind::TextFlow => {
                    let (mut x, mut y, mut line) = (0.0, 0.0, 0.0f32);
                    for &i in &lay {
                        let o = outer(kids[i].as_ref());
                        if x > 0.0 && x + o[0] > inner[0] {
                            (x, y, line) = (0.0, y + line + self.gap, 0.0);
                        }
                        pos[i] = [x, y];
                        x += o[0] + self.gap;
                        line = line.max(o[1]);
                        content[0] = content[0].max(x - self.gap);
                    }
                    content[1] = y + line;
                }
                Kind::Grid(rows, cols) => {
                    let (mut cw, mut rh) = (vec![0.0f32; cols], vec![0.0f32; rows]);
                    let cells = &lay[..lay.len().min(rows * cols)];
                    for (k, &i) in cells.iter().enumerate() {
                        let o = outer(kids[i].as_ref());
                        cw[k % cols] = cw[k % cols].max(o[0]);
                        rh[k / cols] = rh[k / cols].max(o[1]);
                    }
                    let origin = |sizes: &[f32], n: usize| {
                        sizes[..n].iter().map(|s| s + self.gap).sum::<f32>()
                    };
                    for (k, &i) in cells.iter().enumerate() {
                        let (r, c) = (k / cols, k % cols);
                        let o = outer(kids[i].as_ref());
                        pos[i] = [
                            origin(&cw, c) + self.align(0, cw[c], o[0]),
                            origin(&rh, r) + self.align(1, rh[r], o[1]),
                        ];
                    }
                    content = [origin(&cw, cols) - self.gap, origin(&rh, rows) - self.gap];
                }
                _ => {
                    for &i in &lay {
                        let o = outer(kids[i].as_ref());
                        pos[i] = [self.align(0, inner[0], o[0]), self.align(1, inner[1], o[1])];
                        content = [content[0].max(o[0]), content[1].max(o[1])];
                    }
                }
            }
        }
        for (i, k) in kids.iter().enumerate() {
            let (o, m) = (outer(k.as_ref()), k.base().margins);
            match k.base().positioning {
                Positioning::Layout => {}
                Positioning::Absolute(x, y) => pos[i] = [x - m.left, y - m.top],
                Positioning::Relative(px, py) => {
                    pos[i] = [
                        (inner[0] - o[0]) * px / 100.0,
                        (inner[1] - o[1]) * py / 100.0,
                    ]
                }
            }
        }
        (pos, content)
    }

    fn inflate_children(&mut self, m: &dyn Metrics, inner: [f32; 2]) -> [f32; 2] {
        if !self.shown() {
            return [0.0; 2];
        }
        let room = |c: &dyn Component| {
            let mg = c.base().margins;
            [inner[0] - mg.h(), inner[1] - mg.v()]
        };
        if let Some(a) = self.flow_axis() {
            let (mut used, mut pct, mut deferred) = (0.0, 0.0, Vec::new());
            let flowing = self
                .children
                .iter()
                .filter(|c| c.base().positioning == Positioning::Layout)
                .count();
            for (i, c) in self.children.iter_mut().enumerate() {
                let sizing = if a == 0 { c.base().hs } else { c.base().vs };
                match sizing {
                    Sizing::Expand(p) if c.base().positioning == Positioning::Layout => {
                        deferred.push((i, p));
                        pct += p;
                    }
                    _ => {
                        c.inflate(m, room(c.as_ref()));
                        if c.base().positioning == Positioning::Layout {
                            used += outer(c.as_ref())[a];
                        }
                    }
                }
            }
            let left = (inner[a] - used - self.gap * flowing.saturating_sub(1) as f32).max(0.0);
            for (i, p) in deferred {
                let c = &mut self.children[i];
                let mut space = room(c.as_ref());
                space[a] = left * p / pct
                    - c.base().margins.h() * (1 - a) as f32
                    - c.base().margins.v() * a as f32;
                c.inflate(m, space);
            }
        } else if let Kind::Grid(rows, cols) = self.kind {
            let cell = [
                (inner[0] - self.gap * (cols - 1) as f32) / cols as f32,
                (inner[1] - self.gap * (rows - 1) as f32) / rows as f32,
            ];
            for c in &mut self.children {
                let mg = c.base().margins;
                c.inflate(m, [cell[0] - mg.h(), cell[1] - mg.v()]);
            }
        } else {
            for c in &mut self.children {
                c.inflate(m, room(c.as_ref()));
            }
        }
        self.place(inner).1
    }

    fn place_children(&mut self) {
        let [ix, iy, iw, ih] = self.inner();
        let shown = self.shown();
        let (pos, content) = self.place([iw, ih]);
        self.content = content;
        let mut off = [0.0; 2];
        if let Kind::Scroll { axis, offset, .. } = &mut self.kind {
            let a = *axis as usize;
            *offset = clamp_scroll(*offset, content[a], [iw, ih][a]);
            off[a] = *offset;
        }
        if !shown {
            return;
        }
        for (c, p) in self.children.iter_mut().zip(pos) {
            let m = c.base().margins;
            c.mount(ix + p[0] + m.left - off[0], iy + p[1] + m.top - off[1]);
        }
    }

    /// Scrollbar track and thumb, when the content overflows.
    fn bar(&self) -> Option<(Rect, Rect)> {
        let Kind::Scroll {
            axis,
            style,
            offset,
            ..
        } = &self.kind
        else {
            return None;
        };
        let [x, y, w, h] = self.inner();
        let a = *axis as usize;
        let (view, t) = ([w, h][a], style.thickness());
        if self.content[a] <= view {
            return None;
        }
        let thumb = thumb_len(self.content[a], view, view);
        let at = offset / (self.content[a] - view) * (view - thumb);
        Some(if a == 1 {
            ([x + w - t, y, t, h], [x + w - t, y + at, t, thumb])
        } else {
            ([x, y + h - t, w, t], [x + at, y + h - t, thumb, t])
        })
    }
    fn scroll_to_pointer(&mut self, px: f32, py: f32) {
        let Some((track, thumb)) = self.bar() else {
            return;
        };
        let Kind::Scroll { axis, offset, .. } = &mut self.kind else {
            return;
        };
        let a = *axis as usize;
        let (start, len, tl, p) = (track[a], track[2 + a], thumb[2 + a], [px, py][a]);
        let max = self.content[a] - len;
        *offset = ((p - start - tl / 2.0) / (len - tl).max(1.0)).clamp(0.0, 1.0) * max;
        self.place_children();
    }
}

impl Component for Container {
    component_base!(no_find);
    fn find(&mut self, id: &str) -> Option<&mut dyn Component> {
        if self.base.id.as_deref() == Some(id) {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find(id))
    }

    fn inflate(&mut self, m: &dyn Metrics, space: [f32; 2]) {
        let (hs, vs, pad) = (self.base.hs, self.base.vs, self.pad());
        let known =
            |s: Sizing, sp: f32| (!matches!(s, Sizing::Content(_))).then(|| s.resolve(sp, 0.0));
        let kn = [known(hs, space[0]), known(vs, space[1])];
        let inner = [
            (kn[0].unwrap_or(space[0]) - pad.h()).max(0.0),
            (kn[1].unwrap_or(space[1]) - pad.v()).max(0.0),
        ];
        let mut content = self.inflate_children(m, inner);
        if let Kind::Collapsible { title, tw, .. } = &mut self.kind {
            *tw = m.width(title) + 14.0;
            content[0] = content[0].max(*tw);
        }
        self.content = content;
        self.base.w = hs.resolve(space[0], content[0] + pad.h());
        self.base.h = vs.resolve(space[1], content[1] + pad.v());
    }
    fn mount(&mut self, x: f32, y: f32) {
        let (mut x, mut y) = (x, y);
        if let Kind::Draggable { drag, home, .. } = &mut self.kind {
            *home = [x, y];
            (x, y) = (x + drag[0], y + drag[1]);
        }
        self.base.x = x;
        self.base.y = y;
        self.place_children();
    }

    fn hit(&self, x: f32, y: f32) -> bool {
        matches!(self.kind, Kind::Overlay) || inside(self.rect(), x, y)
    }
    fn tooltip_at(&self, x: f32, y: f32) -> Option<&Text> {
        if let Kind::Scroll { .. } = self.kind
            && !inside(self.inner(), x, y)
        {
            return None;
        }
        let shown = if self.shown() {
            &self.children[..]
        } else {
            &[]
        };
        shown
            .iter()
            .rev()
            .find_map(|c| c.tooltip_at(x, y))
            .or_else(|| self.base.tooltip.as_ref().filter(|_| self.hit(x, y)))
    }

    fn draw(&mut self, ctx: &mut dyn DrawContext, mouse: [f32; 2], delta: f32) {
        if matches!(self.kind, Kind::Overlay) {
            let [w, h] = ctx.size();
            ctx.fill([0.0, 0.0, w, h], 0x8000_0000);
        }
        if let Some(s) = &self.surface {
            s.draw(ctx, self.rect());
        }
        if let Kind::Collapsible {
            title, expanded, ..
        } = &self.kind
        {
            let (x, y) = (self.base.x + 4.0, self.base.y + (HEADER - LINE) / 2.0 + 1.0);
            ctx.text(if *expanded { "v" } else { ">" }, [x, y], 0xFFFF_FFFF, true);
            let _ = ctx.text_with_font(&FONT, title, [x + 10.0, y], 0xFFFF_FFFF, true);
        }
        let view = self.inner();
        let clipped = matches!(self.kind, Kind::Scroll { .. });
        let hover_ok = !clipped || inside(view, mouse[0], mouse[1]);
        let paint = |kids: &mut [Box<dyn Component>], ctx: &mut dyn DrawContext| {
            for c in kids {
                let over = hover_ok && c.hit(mouse[0], mouse[1]);
                set_hover(c.as_mut(), over);
                c.draw(ctx, mouse, delta);
            }
        };
        let shown = self.shown();
        if clipped {
            let _ = ctx.with_scissor(view, &mut |c| paint(&mut self.children, c));
            if let Some((track, thumb)) = self.bar() {
                let Kind::Scroll { style, .. } = self.kind else {
                    return;
                };
                if style == ScrollbarStyle::Vanilla {
                    ctx.gui_nine_slice("widget/scroller_background", track, 0xFFFF_FFFF);
                    ctx.gui_nine_slice("widget/scroller", thumb, 0xFFFF_FFFF);
                } else {
                    ctx.fill(track, 0x4000_0000);
                    ctx.fill(thumb, 0xFFC0_C0C0);
                }
            }
        } else if shown {
            paint(&mut self.children, ctx);
        }
    }

    fn on_mouse_down(&mut self, x: f32, y: f32, button: i32) -> bool {
        let overlay = matches!(self.kind, Kind::Overlay);
        if let Kind::Collapsible { expanded, .. } = &mut self.kind
            && inside([self.base.x, self.base.y, self.base.w, HEADER], x, y)
        {
            *expanded = !*expanded;
            invalidate();
            return true;
        }
        if matches!(self.kind, Kind::Scroll { .. }) {
            if !inside(self.inner(), x, y) {
                self.on_focus_lost();
                return false;
            }
            if let Some((track, _)) = self.bar()
                && inside(track, x, y)
            {
                if let Kind::Scroll { bar_drag, .. } = &mut self.kind {
                    *bar_drag = true;
                }
                self.scroll_to_pointer(x, y);
                return true;
            }
        }
        let mut handled = false;
        for c in self.live().iter_mut().rev() {
            if !handled && c.hit(x, y) {
                handled = c.on_mouse_down(x, y, button);
            } else {
                c.on_focus_lost();
            }
        }
        if let Kind::Draggable { held, .. } = &mut self.kind
            && !handled
            && button == 0
        {
            *held = true;
            handled = true;
        }
        handled || overlay
    }
    fn on_mouse_up(&mut self, x: f32, y: f32, button: i32) -> bool {
        let mut handled = false;
        for c in self.live() {
            handled |= c.on_mouse_up(x, y, button);
        }
        match &mut self.kind {
            Kind::Draggable { held, .. } => handled |= std::mem::take(held),
            Kind::Scroll { bar_drag, .. } => handled |= std::mem::take(bar_drag),
            Kind::Overlay => handled = true,
            _ => {}
        }
        handled
    }
    fn on_mouse_drag(&mut self, x: f32, y: f32, dx: f32, dy: f32, button: i32) -> bool {
        let mut handled = false;
        for c in self.live() {
            handled |= c.on_mouse_drag(x, y, dx, dy, button);
        }
        match &mut self.kind {
            Kind::Draggable {
                drag,
                held: true,
                home,
            } => {
                *drag = [drag[0] + dx, drag[1] + dy];
                let home = *home;
                self.mount(home[0], home[1]);
                handled = true;
            }
            Kind::Scroll { bar_drag: true, .. } => {
                self.scroll_to_pointer(x, y);
                handled = true;
            }
            _ => {}
        }
        handled
    }
    fn on_mouse_scroll(&mut self, x: f32, y: f32, amount: f64) -> bool {
        if matches!(self.kind, Kind::Scroll { .. }) && !inside(self.inner(), x, y) {
            return false;
        }
        for c in self.live().iter_mut().rev() {
            if c.hit(x, y) && c.on_mouse_scroll(x, y, amount) {
                return true;
            }
        }
        let (content, inner) = (self.content, self.inner());
        let Kind::Scroll { axis, offset, .. } = &mut self.kind else {
            return false;
        };
        let a = *axis as usize;
        *offset = clamp_scroll(*offset - amount as f32 * WHEEL, content[a], inner[2 + a]);
        self.place_children();
        true
    }
    fn on_key_press(&mut self, key: &str, modifiers: u32) -> bool {
        self.live()
            .iter_mut()
            .fold(false, |h, c| c.on_key_press(key, modifiers) | h)
    }
    fn on_char_typed(&mut self, ch: char) -> bool {
        self.live()
            .iter_mut()
            .fold(false, |h, c| c.on_char_typed(ch) | h)
    }
    fn on_focus_lost(&mut self) {
        for c in &mut self.children {
            c.on_focus_lost();
        }
    }
    fn wants_input(&self) -> bool {
        self.children.iter().any(|c| c.wants_input())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::*;
    use HorizontalAlignment::*;

    fn lay(c: &mut impl Component, space: [f32; 2]) {
        c.inflate(&Mono, space);
        c.mount(0.0, 0.0);
    }
    fn rects(c: &Container) -> Vec<Rect> {
        c.children.iter().map(|k| k.rect()).collect()
    }

    #[test]
    fn vertical_flow_gap_padding_margins_alignment() {
        let mut c = vertical_flow(Sizing::fixed(100.0), Sizing::fixed(200.0))
            .gap(3.0)
            .padding(Insets::all(5.0))
            .alignment(Center, VerticalAlignment::Top)
            .child(box_(20.0, 10.0))
            .child(box_(30.0, 10.0).margins(Insets::all(2.0)));
        lay(&mut c, [400.0, 300.0]);
        assert_eq!(c.rect(), [0.0, 0.0, 100.0, 200.0]);
        // inner is 90 wide at x 5; the second outer box is 34 wide, y 5 + 10 + 3, margin 2.
        assert_eq!(
            rects(&c),
            vec![[40.0, 5.0, 20.0, 10.0], [35.0, 20.0, 30.0, 10.0]]
        );
    }

    #[test]
    fn content_fill_and_expand_sizing() {
        let mut c = vertical_flow(Sizing::content(5.0), Sizing::content(0.0))
            .gap(4.0)
            .child(box_(20.0, 10.0))
            .child(box_(30.0, 10.0));
        lay(&mut c, [400.0, 300.0]);
        assert_eq!((c.base.w, c.base.h), (40.0, 24.0));

        let mut row = horizontal_flow(Sizing::fixed(200.0), Sizing::fixed(50.0))
            .gap(10.0)
            .child(box_(40.0, 10.0))
            .child(box_(0.0, 10.0).sizing(Sizing::expand(50.0), Sizing::fill(50.0)))
            .child(box_(0.0, 10.0).sizing(Sizing::expand(50.0), Sizing::fixed(10.0)));
        lay(&mut row, [400.0, 300.0]);
        // 200 - 40 - 2 gaps of 10 = 140, split evenly.
        assert_eq!(
            rects(&row),
            vec![
                [0.0, 0.0, 40.0, 10.0],
                [50.0, 0.0, 70.0, 25.0],
                [130.0, 0.0, 70.0, 10.0]
            ]
        );
    }

    #[test]
    fn grid_cells_take_the_widest_and_tallest() {
        let mut g = grid(Sizing::content(0.0), Sizing::content(0.0), 2, 2)
            .gap(2.0)
            .child(box_(10.0, 5.0))
            .child(box_(20.0, 5.0))
            .child(box_(10.0, 8.0))
            .child(box_(10.0, 8.0));
        lay(&mut g, [400.0, 300.0]);
        assert_eq!((g.base.w, g.base.h), (32.0, 15.0));
        assert_eq!(rects(&g)[3], [12.0, 7.0, 10.0, 8.0]);
    }

    #[test]
    fn stack_aligns_and_text_flow_wraps() {
        let mut s = stack(Sizing::fixed(100.0), Sizing::fixed(100.0))
            .alignment(Right, VerticalAlignment::Bottom)
            .child(box_(10.0, 10.0));
        lay(&mut s, [400.0, 300.0]);
        assert_eq!(rects(&s), vec![[90.0, 90.0, 10.0, 10.0]]);

        let mut t = ltr_text_flow(Sizing::fixed(50.0), Sizing::content(0.0))
            .child(box_(30.0, 8.0))
            .child(box_(30.0, 10.0));
        lay(&mut t, [400.0, 300.0]);
        assert_eq!(rects(&t)[1], [0.0, 8.0, 30.0, 10.0]);
        assert_eq!(t.base.h, 18.0);
    }

    #[test]
    fn scroll_clamps_and_sizes_the_thumb() {
        assert_eq!(clamp_scroll(-5.0, 300.0, 100.0), 0.0);
        assert_eq!(clamp_scroll(500.0, 300.0, 100.0), 200.0);
        assert_eq!(clamp_scroll(50.0, 80.0, 100.0), 0.0);
        assert_eq!(thumb_len(400.0, 100.0, 100.0), 25.0);
        assert_eq!(thumb_len(2000.0, 100.0, 100.0), MIN_THUMB);
        assert_eq!(thumb_len(50.0, 100.0, 100.0), 100.0);

        let tall =
            vertical_flow(Sizing::fill(100.0), Sizing::content(0.0)).child(box_(10.0, 300.0));
        let mut s = vertical_scroll(Sizing::fixed(50.0), Sizing::fixed(100.0), tall);
        lay(&mut s, [400.0, 300.0]);
        s.on_mouse_scroll(10.0, 10.0, -50.0);
        assert_eq!(s.children[0].rect()[1], -200.0);
        let (track, thumb) = s.bar().unwrap();
        assert_eq!((track[3], thumb[3]), (100.0, 100.0 * 100.0 / 300.0));
    }

    #[test]
    fn child_by_id_finds_nested_components() {
        let mut root = vertical_flow(Sizing::fill(100.0), Sizing::fill(100.0)).child(
            horizontal_flow(Sizing::content(0.0), Sizing::content(0.0))
                .child(checkbox(Text::literal("x")).id("c")),
        );
        assert!(root.child_by_id::<Checkbox>("c").is_some());
        assert!(root.child_by_id::<Button>("c").is_none());
        assert!(!root.remove_child("c"));
    }
}
