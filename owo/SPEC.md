# oωo for Sunrise: spec

A native library mod that recreates the public behaviour of owo-lib's UI framework (owo-ui,
wisp-forest, MIT) on the Sunrise mod API only (no `[[native.mixin]]`, no game module). Written
from its public docs (docs.wispforest.io/owo) and observed behaviour; its source is never read,
copied or paraphrased.

Mod id `owo`. Licence MIT, credits "Original by glisco and the Wisp Forest team; recreated for
Sunrise". Scope: owo-ui only. owo's config, networking, registration and item-group parts are out:
Sunrise's API already has config screens, typed payloads and creative tabs.

## Public Rust API (crate root)

Core types:
- `Sizing`: `fixed(px)`, `content(padding)`, `fill(percent)`, `expand(percent)`.
- `Insets { top, bottom, left, right }` (`of`, `vertical`, `horizontal`, `both`); padding and
  margins.
- `Positioning`: `layout()`, `absolute(x, y)`, `relative(x_percent, y_percent)`.
- `HorizontalAlignment`, `VerticalAlignment`: `Left/Center/Right`, `Top/Center/Bottom`.
- `Color` (ARGB) with `from_rgb`, `from_argb`, named constants.
- `Surface`: `panel()`, `dark_panel()`, `vanilla_translucent()`, `blur?` (skip if no API),
  `flat(color)`, `outline(color)`, `tooltip()`, `panel_inset()`, and `.and(other)`.

Component tree:
- `Component` trait: `sizing`, `margins`, `positioning`, `tooltip(Text)`, `id(String)`,
  `inflate(space)`, `mount(parent, x, y)`, `draw(ctx, mouse, delta)`, input callbacks
  (`on_mouse_down/up/scroll/drag`, `on_key_press`, `on_char_typed`, `on_focus_gained/lost`),
  `mouse_enter/leave` events. Layout is owo's two-pass model: inflate (size) then mount
  (position).
- Components: `label(Text)` (max width, wrapping, shadow, color, alignment), `button(Text,
  on_press)`, `checkbox(Text)` + `on_changed`, `slider` (continuous) and `discrete_slider(min,
  max)` + `on_changed`, `text_box(sizing)` + `on_changed`, `dropdown` (entries, checkbox
  entries, nested dropdowns), `texture(id, u, v, w, h, tex_w, tex_h)`, `sprite(id)`,
  `item(stack)` (with tooltip), `entity(type)` if the gui-entity API allows, `box(w, h)` (filled,
  gradient), `spacer()`, `small_checkbox`.
- Containers: `vertical_flow`, `horizontal_flow`, `ltr_text_flow` (wrapping), `grid(rows,
  cols)`, `stack` (overlay), `vertical_scroll`/`horizontal_scroll` (scrollbar styles: vanilla,
  flat, thin), `collapsible(Text, expanded)`, `draggable`, `overlay` (modal). Each with `gap`,
  `padding`, `surface`, alignment, `child`/`children`/`remove_child`/`clear_children`.
- Queries: `child_by_id::<T>(id)` on any container.

Screens and HUD:
- `OwoScreen` builder: `open(host, |root| { ... })` opens a mod screen whose root is a flow
  layout filling the window; Escape closes; layout reflows on window resize.
- Hooking into existing screens: `on_screen(screen_id, |root_overlay| ...)` adds an owo layer to
  a vanilla or mod screen through `screen_init_post`.
- `Hud::add(id, component)`, `Hud::remove(id)`: HUD components on `register_gui_layers`.

Models (owo's XML UI models):
- Load `assets/<namespace>/owo_ui/<name>.xml`: `<owo-ui><components>...</components>
  <templates>...</templates></owo-ui>`, element names as owo's (`flow-layout direction=`,
  `grid-layout`, `scroll`, `label`, `button`, `checkbox`, `slider`, `text-box`, `texture`,
  `item`, `box`, `spacer`, `stack-layout`, `collapsible`), child elements for properties
  (`<sizing><horizontal method="fill">100</horizontal></sizing>`, `<padding><all>5</all>
  </padding>`, `<surface><panel/></surface>`, `<text>`, `<id>`), and `<template name=>` with
  `{{param}}` expansion. `model(id).expand_template::<T>(name, params)`.
- Malformed model: a refusal naming file and element; never panic.

## Implementation notes

- Draw with the SDK's `GuiCanvas` / `DrawContext` (blit, sprites, fill, text, scissor for scroll
  containers, pose scope). Use vanilla's own GUI sprites (`widget/button`, `widget/slider`,
  `widget/checkbox`, `container/...`) so the look stays vanilla.
- Mount into screens through the SDK's `ScreenWidget` trait and `screen_init_post`; open own
  screens the way `docs/modding/examples/src/widget_screen.rs` does.
- Layout math, XML parsing and template expansion are plain functions so `cargo test` covers them
  without the game.

## Tests (plain `cargo test`)

- Sizing resolution (fixed/content/fill/expand) in vertical, horizontal and grid layouts, with
  gap, padding, margins, alignment.
- Scroll container clamp and scrollbar thumb size.
- XML: a full model parses to the expected tree; templates expand params; malformed input refused
  with file and element named.
- Slider value mapping (continuous and discrete), checkbox toggle, dropdown entry callbacks.

## Out of scope (README)

owo-config, OwoNetChannel, registration helpers, item groups, particles system, color picker,
blur surface if the SDK has none, owo's Kotlin/Java-only reflection features.
