# oωo

A native library mod for Sunrise: a UI framework for mod authors. It recreates the public
behaviour of the owo-ui part of [owo-lib](https://docs.wispforest.io/owo/) by glisco and the Wisp
Forest team (MIT) on the public Sunrise mod API only: no `[[native.mixin]]`, no game module, no
unsafe code. It was written clean-room, from the public documentation and observed behaviour; no
source of owo-lib was read. Licence MIT.

It does nothing by itself. With no owo screen, overlay or HUD component registered, nothing is
drawn and no widget is mounted; the only standing cost is an empty check per screen initialisation
and per HUD frame.

## What it does

- A component tree sized in owo's two passes: inflate (size inside the offered space), then mount
  (position). Sizing is `fixed`, `content`, `fill` or `expand`.
- Containers: vertical and horizontal flow, wrapping text flow, grid, stack, scroll (vanilla, flat
  and thin scrollbars), collapsible, draggable and a modal overlay.
- Components: label, button, checkbox, small checkbox, sliders, text box, dropdown (entries,
  checkbox entries, nested menus), texture, sprite, item, entity, box and spacer.
- Surfaces drawn with vanilla's own GUI sprites.
- XML UI models with templates, loaded from `assets/<namespace>/owo_ui/<name>.xml`.
- Mod screens, overlays on existing screens and HUD components.

## Public API (crate root)

| Item | Purpose |
| --- | --- |
| `Sizing`, `Insets`, `Positioning`, `HorizontalAlignment`, `VerticalAlignment`, `Color` | layout values |
| `Surface` | `panel`, `dark_panel`, `vanilla_translucent`, `flat(color)`, `outline(color)`, `tooltip`, `panel_inset`, `.and(other)` |
| `Component`, `Base`, `component_base!` | the trait (`sizing`, `margins`, `positioning`, `tooltip`, `id`, `inflate`, `mount`, `draw`, `on_mouse_*`, `on_key_press`, `on_char_typed`, `on_focus_*`, `mouse_enter/leave`) and the plumbing for your own components |
| `label`, `button`, `checkbox`, `small_checkbox`, `slider`, `discrete_slider`, `text_box`, `dropdown` | input components; `set_on_*` wires one found by id |
| `texture`, `sprite`, `item`, `item_by_id`, `entity`, `box_`, `spacer` | display components |
| `vertical_flow`, `horizontal_flow`, `ltr_text_flow`, `grid`, `stack`, `vertical_scroll`, `horizontal_scroll`, `collapsible`, `draggable`, `overlay` | containers: `Container` with `gap`, `padding`, `surface`, `alignment`, `child`, `children`, `add_child`, `remove_child`, `clear_children`, `child_by_id::<T>` |
| `OwoScreen::open(host, mod_id, build)`, `OwoScreen::close()` | a mod screen whose root is a flow filling the window |
| `on_screen(screen_id, build)` | an overlay on a vanilla or mod screen (`screen_init_post`) |
| `Hud::add(id, component)`, `Hud::remove(id)`, `Hud::update::<T>(id, f)` | HUD components (`register_gui_layers`) |
| `model(id)`, `Model::{build, build_boxed, expand_template}`, `ModelError` | XML models |
| `Metrics` | text measurement, for layout tests without the game |

Callbacks take no host: button and entry callbacks run on the client thread; call
`OwoScreen::close()` to close the open screen after the click that called it.

## XML models

```xml
<owo-ui>
  <components>
    <flow-layout direction="vertical">
      <sizing><horizontal method="fill">100</horizontal><vertical method="fill">100</vertical></sizing>
      <gap>4</gap>
      <padding><all>6</all></padding>
      <surface><panel/></surface>
      <children>
        <label><text>Settings</text></label>
        <template name="toggle"><caption>Fancy mode</caption></template>
        <button id="done"><text>Done</text></button>
      </children>
    </flow-layout>
  </components>
  <templates>
    <template name="toggle"><checkbox><text>{{caption}}</text></checkbox></template>
  </templates>
</owo-ui>
```

Elements: `flow-layout direction=`, `grid-layout rows= columns=`, `scroll direction= scrollbar=`,
`stack-layout`, `collapsible`, `label`, `button`, `checkbox`, `slider`, `text-box`, `texture`,
`item`, `box`, `spacer`, `template name=`. Properties are child elements: `sizing`
(`<horizontal method="fixed|content|fill|expand">`), `margins`, `padding`, `gap`, `surface`,
`horizontal-alignment`, `vertical-alignment`, `tooltip-text`, `id`, `text` (`translate="true"` for a
lang key), `children`. A template use passes each parameter as a child element named like the
`{{param}}`. A malformed model is skipped at load with a log line, and `Model::parse` refuses
it with an error naming the file and the element.

## Using it from another mod

`sunrise-mod.toml`:

```toml
[dependencies]
owo = ">=0.13.1"
```

```rust
use owo::*;
use mod_api::Text;

// In a hook with a ClientHost: open the mod's own screen ("mymod" is the calling mod's id).
OwoScreen::open(host, "mymod", |root| {
    root.add_child(
        vertical_flow(Sizing::fill(100.0), Sizing::fill(100.0))
            .gap(4.0)
            .padding(Insets::all(6.0))
            .surface(Surface::panel())
            .alignment(HorizontalAlignment::Center, VerticalAlignment::Center)
            .child(label(Text::literal("Settings")))
            .child(checkbox(Text::literal("Fancy mode")).on_changed(|on| log::info!("fancy {on}")))
            .child(button(Text::literal("Done"), OwoScreen::close)),
    );
});

// The same screen from assets/mymod/owo_ui/settings.xml:
OwoScreen::open(host, "mymod", |root| {
    let Some(model) = model("mymod:settings") else { return };
    let Ok(ui) = model.build_boxed() else { return };
    root.add_boxed(ui);
    if let Some(done) = root.child_by_id::<Button>("done") {
        done.set_on_press(OwoScreen::close);
    }
});

// A banner on the inventory screen, and a HUD label.
on_screen("inventory", |root| {
    root.add_child(label(Text::literal("Hello")).positioning(Positioning::absolute(4.0, 4.0)));
});
Hud::add("mymod:clock", label(Text::literal("12:00")).positioning(Positioning::relative(98.0, 2.0)));
```

## Differences and gaps

- `OwoScreen::open` takes the mod id, because the SDK opens a mod's screen by id.
- `Component::mount(x, y)` has no parent argument; the tree is owned top-down.
- `expand` shares the main-axis space left in a flow by weight (`percent / sum of percents`).
- Layout reflows on a window resize; a screen's `build` runs again only when the game rebuilds the
  screen's widgets (Sunrise does not fire `screen_init_post` for a layout-only resize), so state kept
  in components (scroll offset, text box content) is lost then. Keep it in your own state.
- The item tooltip of the game is not reachable from a draw call: give an `item` its own `.tooltip(..)`.
  `item_by_id` (and the XML `<item>`) shows its icon from the first draw after a screen or the HUD
  could ask the host for the id.
- Text boxes edit in place with `TextEdit` but draw no selection highlight, scroll to the tail
  rather than the caret, and take no pointer-placed caret.
- No Tab traversal or controller navigation between owo components; focus follows the mouse.
- A dropdown's open list is drawn over its own children's siblings drawn before it, not over later
  ones, and it closes when another component is clicked.
- `box_` is the `box` component (`box` is a Rust keyword). The overlay container does not dismiss
  itself; remove it from its parent.
- `Surface::blur` is left out: the SDK has no blur draw call.
- The HUD layer is registered once at startup (it must be) and returns at once while no HUD
  component exists.

## Out of scope

owo-config, OwoNetChannel, registration helpers, item groups, the particles system, the colour
picker, the blur surface, and owo's Kotlin/Java-only reflection features.

## Wired hooks

`add_client_reload_listeners` (XML model loader), `register_gui_layers` (HUD layer),
`screen_init_post` (mounts screens and overlays).
