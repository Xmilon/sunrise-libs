# GeckoLib for Sunrise

A library for mod authors, recreating the design of GeckoLib (MIT, bernie-g): Bedrock geo models
and animations, animation controllers, and renderers for entities, block entities, items and armour.
It does nothing until another mod uses it, and reads nothing but the folders below.

Clean-room: written from the public Bedrock geometry and animation formats, Molang basics and
GeckoLib's public wiki concepts; see `NOTICE`. Pinned SDK `ba1f24e`. Run in the game: entity, block entity, item and armour draw, animate and trigger as expected (see `page/`).

## Assets

| File | Path |
| --- | --- |
| Model | `assets/<ns>/geckolib/models/**/<name>.geo.json` (or `assets/<ns>/geo/...`) |
| Animations | `assets/<ns>/geckolib/animations/**/<name>.animation.json` (or `assets/<ns>/animations/...`) |

Models are keyed by `<ns>:<path>` without `.geo.json` (`mymod:gecko`, `mymod:boss/dragon`). Animations
are found by their own name (`animation.gecko.walk`) in any loaded animation file. A malformed file is
logged by name (`geckolib: refused mymod:gecko: ...`) and skipped; the rest load. A model file's first
geometry is used; `format_version` 1.8 (`geometry.name` object) and 1.12+ (`minecraft:geometry`) both work.
Textures are ordinary sprites: `mymod:entity/gecko` is `assets/mymod/textures/entity/gecko.png`.

Supported: bones (pivot, rotation, parent, mirror, inflate, `neverRender`), cubes (box UV, per-face UV,
inflate, mirror, own pivot and rotation), locators. Animations: `loop` true / false / `"hold_on_last_frame"`,
rotation / position / scale keyframes (also written `{"vector": [...]}`; `easing` is accepted but not
applied), `lerp_mode` linear, catmullrom and step, and Molang values using numbers, `+ - * /`, comparisons,
`&& || !`, `?:`, `??`, parentheses, `;` statements with `return` and `variable.*`/`temp.*` assignments,
`math.sin cos asin acos atan atan2 abs clamp lerp lerprotate inverse_lerp hermite_blend min max mod sqrt pow
floor ceil round pi e`, `query.anim_time`, `query.life_time` and `variable.*`. Any other Molang is refused
at load. For other libraries: `Expr::parse_open`/`parse_animations_open` accept any `query.*` (unknown reads
0) and `Expr::eval_in`/`sample_channel_in` evaluate through a `MolangEnv`; `parse_channel` parses one channel.

## API (crate root, `geckolib::`)

- Data: `model(id)`, `find_animation(name)`, `parse_geo`, `parse_animations`, `GeoModel`, `Animation`,
  `Expr`, `bake`, `pose`.
- Controllers: `AnimationController::new(name, transition_ticks, |state| ...)`,
  `AnimationController::looping(anim)`, `.triggerable(name, raw)`, `PlayState::{Continue, Stop}`,
  `AnimationState` (`age`, `is_moving()`, `set_and_continue(raw)`), `RawAnimation::begin().then_loop(a).then_play(b)`
  (`then_play_and_hold` too), `AnimatableManager`, `with_manager(&AnimTarget, make, f)` (one cached manager
  per `AnimTarget::{Entity, Block, Item}`, pruned when idle).
- Server trigger: `trigger_anim(host, TriggerTarget::{Entity, Block, Item}, controller, anim)`.
  The channel `geckolib:trigger_anim` is optional on both sides.
- Renderers: `GeoEntityRenderer` (implements `EntityRenderer`), `GeoBlockRenderer::draw(pos, yaw, draw)`,
  `geo_item_factory(controllers)` (a `SpecialModelFactory`), `GeoArmorRenderer` (implements `EntityRenderLayer`),
  `GeoLayer::glowmask(texture)` / `GeoLayer::extra(texture)`.

## A dependent mod

`sunrise-mod.toml`: `[dependencies]` `geckolib = "^0.1"`. Build with `cargo sunrise-mod check --with ../geckolib`.

```rust
use geckolib::{AnimationController, GeoEntityRenderer, GeoLayer, PlayState, RawAnimation};
use mod_api::{Hooks, RegisterEntityRenderersEvent, RegistrationContext};
use std::sync::Arc;

fn controllers() -> Vec<AnimationController> {
    vec![AnimationController::new("move", 5, |state| {
        let name = if state.is_moving() { "animation.gecko.walk" } else { "animation.gecko.idle" };
        state.set_and_continue(RawAnimation::begin().then_loop(name))
    })
    .triggerable("bite", RawAnimation::begin().then_play("animation.gecko.bite"))]
}

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn register_entity_renderers(&self, _: &RegistrationContext, event: &mut RegisterEntityRenderersEvent<'_>) {
        let renderer = GeoEntityRenderer::new("mymod:gecko", "mymod:entity/gecko", controllers)
            .layer(GeoLayer::glowmask("mymod:entity/gecko_glow"));
        event.renderers.register("mymod:gecko".into(), Arc::new(renderer));
    }
}
// Server side, when it bites:
// geckolib::trigger_anim(host, geckolib::TriggerTarget::Entity(entity), "move", "bite")?;
```

Block entity: hold a `GeoBlockRenderer` in a static and call `renderer.draw(pos, yaw, draw)` from
`block_entity_submit`. Item: `event.renderers.register(Identifier::parse("mymod:geo")?,
geckolib::geo_item_factory(controllers))` in `register_special_model_renderer`, then an item definition
`{"model": {"type": "minecraft:special", "base": "mymod:item/gecko", "model": {"type": "mymod:geo",
"model": "mymod:gecko", "texture": "mymod:item/gecko"}}}`; the texture must be in the item or block atlas.
Armour: `event.layers.add(LayerTarget::Player(PlayerModel::Wide), Arc::new(GeoArmorRenderer::new(..)))`
in `register_entity_layers`; bones named `head body right_arm left_arm right_leg left_leg` copy the worn body's rotations.

## 2D icon, 3D in hand

A flat sprite in the GUI and the geo model everywhere else (hand, ground, item frame) is vanilla's
`minecraft:select` on `minecraft:display_context`; GeckoLib's special model is the fallback. Checked in game:
the sprite shows in the inventory and hotbar, the animated geo model in first and third person, dropped and in a frame.

```json
{"model": {"type": "minecraft:select", "property": "minecraft:display_context",
  "cases": [{"when": "gui", "model": {"type": "minecraft:model", "model": "mymod:item/gecko_icon"}}],
  "fallback": {"type": "minecraft:special", "base": "mymod:item/gecko",
    "model": {"type": "mymod:geo", "model": "mymod:gecko", "texture": "mymod:item/gecko"}}}}
```

`mymod:item/gecko_icon` is a normal `minecraft:item/generated` model of the 16x16 sprite. The `display` block of the
`base` model (`mymod:item/gecko`) sets the size and angle per context (`firstperson_righthand`, `thirdperson_righthand`,
`ground`, `fixed`, `gui`); GeckoLib adds no scale of its own. A base of `minecraft:item/generated` carries its 0.68 hand scale,
so a two-block geo model looks about 1.5 blocks in hand: give the base your own `display` to shrink it.

## Out of scope (and the missing hook)

Written against the SDK and checked, not run. Sign conventions of geo rotation and position in the model
frame (and so which way a geo model faces) are derived, not seen in game: expect to flip a sign.

- Render type per layer (translucent, emissive-only, cutout choice): `BlockEntityDrawContext::model_part`
  takes a sprite and tint only, so a `GeoLayer` is lit or full bright and nothing else.
- Item animation per stack, item layers and `GUI`/`hand` display: `SpecialModelRenderer::extract_argument`
  gives the item type, so one animation state is shared by all stacks of a type; `SpecialModelCollector` has
  no per-layer render type, so `GeoLayer` does not apply to items. Item geometry is baked from atlas sprites.
- Locators in world space and attaching things to bones (held items, passengers, particles): the posed
  `ModelPart` is private to the draw call and `submit` has no way to hand a bone's matrix to the caller.
  `GeoModel::locator` gives the rest offset only.
- Armour equipment detection: `EntityRenderState` carries no worn stacks, so `GeoArmorRenderer::new` takes a
  `worn` predicate the mod feeds from a hook. Armour on players needs `LayerTarget::Player`; it does not
  replace vanilla armour (hide `StockLayer::Armor` yourself).
- Living-entity death tip-over, hurt tint, head look, baby proportions: a replacement renderer gets the
  state but not vanilla's turn; use `GeoEntityRenderer::custom_pose` and `LivingRenderState`.
- Molang beyond the subset (`loop`, `for_each`, `{}`, strings, structs, `math.random*`, `math.ease_*`;
  in `parse`, `query.*` other than the two). Assignments to `variable.*` only stick through `eval_in`.
- Animation events (sound, particle, custom instruction keyframes), per-bone additive blending between
  controllers (a later controller overrides an earlier one), animation speed multipliers.
- Several geometries per file (the first is used), `.geo.json` `format_version` features beyond 1.16
  (texture meshes, poly meshes, bone `bind_pose_rotation`, `material` per bone).
- Per-entity pose objects are cloned from the baked tree each frame; fine for dozens, not thousands.
