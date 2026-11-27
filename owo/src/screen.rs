//! Where component trees meet the game: mod screens, overlays on existing screens, HUD layers.
use crate::components::resolve_items;
use crate::containers::{Container, stack, vertical_flow};
use crate::layout::*;
use mod_api::client::widgets::{ScreenWidget, ScreenWidgets};
use mod_api::{ClientHost, DrawContext, GuiLayerPlacement, ScreenView};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

type Build = Arc<dyn Fn(&mut Container) + Send + Sync>;
static SCREENS: LazyLock<Mutex<HashMap<String, Build>>> = LazyLock::new(Default::default);
static OVERLAYS: LazyLock<Mutex<Vec<(String, Build)>>> = LazyLock::new(Default::default);
static HUD: Mutex<Option<Root>> = Mutex::new(None);
static CLOSE: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A component tree filling the window, laid out again when the window or the tree changes.
struct Root {
    tree: Container,
    size: [f32; 2],
    generation: u64,
}
impl Root {
    fn new(tree: Container, size: [f32; 2]) -> Self {
        Self {
            tree,
            size,
            generation: 0,
        }
    }
    fn ensure(&mut self, ctx: &dyn DrawContext) {
        let size = ctx.size();
        if size != self.size || generation() != self.generation {
            self.size = size;
            self.generation = generation();
            self.tree.inflate(&Gui(ctx), size);
            self.tree.mount(0.0, 0.0);
        }
    }
}

/// A root mounted on a screen. A mod screen's is the whole window; an overlay's takes only the
/// rectangle its children cover, so the screen underneath keeps the rest of the mouse.
struct RootWidget {
    root: Root,
    full: bool,
}
impl RootWidget {
    fn done(&self, host: &mut dyn ClientHost) {
        if CLOSE.swap(false, Ordering::Relaxed) {
            host.close_screen();
        }
    }
}
impl ScreenWidget for RootWidget {
    fn bounds(&self) -> [f32; 4] {
        if self.full {
            [0.0, 0.0, self.root.size[0], self.root.size[1]]
        } else {
            self.root.tree.children_bounds()
        }
    }
    fn render(
        &mut self,
        host: &dyn ClientHost,
        draw: &mut dyn DrawContext,
        mouse: [f32; 2],
        _: bool,
        _: bool,
        partial_tick: f32,
    ) {
        resolve_items(host);
        self.root.ensure(draw);
        self.root.tree.draw(draw, mouse, partial_tick);
        if let Some(t) = self.root.tree.tooltip_at(mouse[0], mouse[1]) {
            let _ = draw.gui_tooltip(std::slice::from_ref(t), mouse);
        }
    }
    fn mouse_clicked(
        &mut self,
        host: &mut dyn ClientHost,
        m: [f32; 2],
        button: i32,
        _: u32,
        _: bool,
    ) -> bool {
        let handled = self.root.tree.on_mouse_down(m[0], m[1], button);
        self.done(host);
        handled
    }
    fn mouse_released(
        &mut self,
        host: &mut dyn ClientHost,
        m: [f32; 2],
        button: i32,
        _: u32,
    ) -> bool {
        let handled = self.root.tree.on_mouse_up(m[0], m[1], button);
        self.done(host);
        handled
    }
    fn mouse_dragged(
        &mut self,
        host: &mut dyn ClientHost,
        m: [f32; 2],
        button: i32,
        d: [f32; 2],
        _: u32,
    ) -> bool {
        let handled = self.root.tree.on_mouse_drag(m[0], m[1], d[0], d[1], button);
        self.done(host);
        handled
    }
    fn mouse_scrolled(
        &mut self,
        host: &mut dyn ClientHost,
        m: [f32; 2],
        scroll: [f64; 2],
        _: u32,
    ) -> bool {
        let handled = self.root.tree.on_mouse_scroll(m[0], m[1], scroll[1]);
        self.done(host);
        handled
    }
    fn key_pressed(
        &mut self,
        host: &mut dyn ClientHost,
        key: &str,
        _: bool,
        modifiers: u32,
    ) -> bool {
        let handled = self.root.tree.on_key_press(key, modifiers);
        self.done(host);
        handled
    }
    fn char_typed(&mut self, host: &mut dyn ClientHost, c: char, _: u32) -> bool {
        let handled = self.root.tree.on_char_typed(c);
        self.done(host);
        handled
    }
    fn captures_input(&self) -> bool {
        self.root.tree.wants_input()
    }
}

/// A mod's own screen: a flow layout filling the window; Escape closes it.
pub struct OwoScreen;
impl OwoScreen {
    /// Opens `mod_id`'s own screen (the calling mod's id) and fills its root with `build`,
    /// which runs again whenever the game rebuilds the screen's widgets.
    pub fn open(
        host: &mut dyn ClientHost,
        mod_id: &str,
        build: impl Fn(&mut Container) + Send + Sync + 'static,
    ) -> bool {
        lock(&SCREENS).insert(mod_id.to_owned(), Arc::new(build));
        host.mod_screen_open(mod_id)
    }
    /// Closes the open screen after the click or key that called this.
    pub fn close() {
        CLOSE.store(true, Ordering::Relaxed);
    }
}

/// Adds a layer to a screen, vanilla (`inventory`, `title`, ..) or a mod's, whenever it
/// initializes. `build` fills a stack layout over the window: place children with
/// `Positioning::absolute` or `relative`.
pub fn on_screen(screen_id: &str, build: impl Fn(&mut Container) + Send + Sync + 'static) {
    lock(&OVERLAYS).push((screen_id.to_owned(), Arc::new(build)));
}

pub(crate) fn mount(screen: &ScreenView<'_>, widgets: &mut dyn ScreenWidgets) {
    let own = screen
        .mod_screen
        .and_then(|id| lock(&SCREENS).get(id).cloned());
    let overlays: Vec<Build> = lock(&OVERLAYS)
        .iter()
        .filter(|(id, _)| id == screen.id || Some(id.as_str()) == screen.mod_screen)
        .map(|(_, b)| b.clone())
        .collect();
    if own.is_none() && overlays.is_empty() {
        return;
    }
    let size = [screen.rect[2], screen.rect[3]];
    let fill = Sizing::Fill(100.0);
    for (build, full) in own
        .into_iter()
        .map(|b| (b, true))
        .chain(overlays.into_iter().map(|b| (b, false)))
    {
        let mut tree = if full {
            vertical_flow(fill, fill)
        } else {
            stack(fill, fill)
        };
        build(&mut tree);
        widgets.add_widget(Box::new(RootWidget {
            root: Root::new(tree, size),
            full,
        }));
    }
}

/// HUD components, drawn above every other layer.
pub struct Hud;
impl Hud {
    /// Shows `component` under `id`, replacing the one with that id.
    pub fn add(id: &str, component: impl Component) {
        let mut hud = lock(&HUD);
        let root = hud.get_or_insert_with(|| {
            Root::new(stack(Sizing::Fill(100.0), Sizing::Fill(100.0)), [0.0; 2])
        });
        root.tree.remove_child(id);
        root.tree.add_child(component.id(id));
    }
    pub fn remove(id: &str) {
        if let Some(root) = lock(&HUD).as_mut() {
            root.tree.remove_child(id);
        }
    }
    /// Changes the HUD component `id`, if it is a `T`, and lays the HUD out again.
    pub fn update<T: Component>(id: &str, change: impl FnOnce(&mut T)) {
        if let Some(c) = lock(&HUD)
            .as_mut()
            .and_then(|r| r.tree.child_by_id::<T>(id))
        {
            change(c);
            invalidate();
        }
    }
}

pub(crate) fn register_hud(layers: &mut dyn mod_api::GuiLayerRegistrar) {
    layers.register(
        "owo:hud".into(),
        GuiLayerPlacement::AboveAll,
        Box::new(|host, draw| {
            let mut hud = lock(&HUD);
            let Some(root) = hud.as_mut().filter(|r| !r.tree.is_empty()) else {
                return;
            };
            resolve_items(host);
            root.ensure(draw);
            root.tree.draw(draw, [f32::MIN; 2], 0.0);
        }),
    );
}
