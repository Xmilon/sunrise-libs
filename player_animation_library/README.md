# Player Animation Library for Sunrise

A library for mod authors. A Sunrise recreation of zigythebird's PlayerAnimationLibrary (PAL) 1.2.8:
animation controllers with state handlers in priority layers on the player model, PAL / GeckoLib JSON
with Molang, legacy Emotecraft JSON, chaining, modifiers and keyframe events. It does nothing until
another mod registers a factory or triggers an animation, and costs nothing then (players without a
controller are not touched).

MIT. Design by zigythebird (PAL, MIT); the clean-room rule held: only PAL's public documentation
was used. Public mod API only: no `[[native.mixin]]`, no game module, `#![deny(unsafe_code)]`.
Client side. Depends on the `geckolib` (Molang evaluator) and `playeranimator` (layer stack, posing
hooks, legacy loader) libraries.

## Animation files

`assets/<namespace>/player_animations/*.json`; the id is `<namespace>:<animation name in the file>`.
A bad file is logged by name and skipped.

- PAL / GeckoLib / Blockbench (`"animations"`): `animation_length`, `loop` (true, false,
  `"hold_on_last_frame"`), `loopTick`, `bones.<name>.{rotation, position, scale, bend}`. A value is a
  number, a Molang string, a vector, `{"vector": [..]}`, or a map from seconds to those (or to
  `{"pre", "post", "vector", "easing", "lerp_mode"}`). `lerp_mode` is `linear`, `catmullrom` or
  `step`; `easing` is any easings.net name (`easeInOutSine`...) and shapes the segment ending at that
  keyframe. Rotation and bend are degrees in files. Bone names are normalised (`leftArm` is
  `left_arm`). `player_animation_library{name, description, author, applyBendToOtherBones, beginTick,
  endTick, stopTick}` (`beginTick` is an in-out sine fade-in; `endTick`..`stopTick` a fade-out when the
  animation plays once), `model` / `parents` pivot bones (read, kept as data), `sound_effects`,
  `particle_effects` and `timeline` keyframe effects.
- Legacy Emotecraft / playerAnimator (`"emote"`, versions 1-3): through `playeranimator`.
- Molang (geckolib's evaluator): arithmetic, comparisons, `&& || !`, `?:`, `??`, assignments, `;`
  and `return`, `math.*` incl. easings, `variable.`/`v.` (per controller, persists), `temp.`/`t.`,
  `query.`/`q.`. An unknown query reads 0. Built-in queries: `anim_time`, `controller_speed`,
  `life_time`, `is_moving`, `ground_speed`, `vertical_speed`, `is_on_ground`, `is_sneaking`,
  `is_sprinting`, `is_swimming`, `is_riding`, `is_sleeping`, `health`, `max_health`, `is_first_person`
  (always 0). Add your own with `register_query` (no dots in the name).

## API (snake_case of PAL's)

```rust
use player_animation_library::*;

// Once, in Hooks::register.
PlayerAnimationAccess::register_factory("mymod:layer", 1000, |uuid| {
    PlayerAnimationController::new(uuid, |c, data| {
        if data.is_moving { c.set_animation(RawAnimation::begin().then_loop("mymod:walk")); }
        PlayState::Continue
    })
});
// Anywhere on the client.
if let Some(layer) = PlayerAnimationAccess::layer(player_uuid, "mymod:layer") {
    let mut c = layer.lock().unwrap();
    c.trigger_animation("mymod:wave"); // false and a log line for an unknown id
    c.add_modifier(FadeModifier::fade_in(5.0, Ease::Linear));
}
```

- `PlayerAnimationAccess`: `register_factory(layer, priority, factory)`, `layer`, `is_active`,
  `animation`, `has_animation`, `animations`, `mod_animations`, `register_query`,
  `add_keyframe_listener`. Priorities: 0-10 idle, 1000 emotes, 1500+ gameplay.
- `PlayerAnimationController`: `new` (state handler), `idle`, `set_animation`, `start`,
  `trigger_animation`, `trigger_raw`, `stop_triggered_animation`, `stop`, `pause`, `unpause`,
  `force_animation_reset`, `replace_animation_with_fade`, `is_active`, `animation_state`,
  `has_animation_finished`, `animation_time`, `animation_ticks`, `current_animation`,
  `current_raw_animation`, `animation_speed`, `set_animation_speed`, `variable`, `bone` (a bone as
  posed, in PAL's space), the modifier methods and the keyframe handlers
  (`set_sound_keyframe_handler`, `set_particle_keyframe_handler`,
  `set_custom_instruction_keyframe_handler`; `EventResult::{Pass, Success, Fail}`). Each keyframe
  fires once per playthrough; a `Pass` goes to the global listeners, then the default sound player
  (`namespace:id|volume|pitch`).
- `RawAnimation::begin().then(id, LoopType)`, `then_play`, `then_loop`, `then_play_and_hold`,
  `then_play_x_times`, `then_wait`. `LoopType`: `Default`, `PlayOnce`, `Loop`, `HoldOnLastFrame`,
  `ReturnToTick(t)`.
- Modifiers (`Modifier` trait; first added is outermost): `FadeModifier` (fade in / out, removes itself),
  `SpeedModifier`, `MirrorModifier`, `AdjustmentModifier`.
- `Bone` (position in pixels, rotation in radians, scale, bend), `FirstPersonMode`
  (`None`, `VanillaHands`, `ThirdPersonModel`, `Disabled`) and `FirstPersonConfiguration` are playeranimator's;
  set them on the controller's public fields.

## Gaps

- `bend` and `scale` are read and kept but not drawn (no mesh deform / part scale in the humanoid hook).
- `body` rotation and the `right_item` / `left_item` bones are not drawn; `cape`, `elytra` and custom
  pivot bones are data only.
- The animated model is not drawn in first person, so `ThirdPersonModel` can only hide the vanilla
  hands; `FirstPersonOffsetModifier`, `MirrorIfLeftHandModifier` (needs the main arm) and
  `showArmor` are not provided.
- Players only (no mannequins). Remote players tick only when playeranimator ticks them.
- Molang `loop`, `for_each`, strings, arrays and structs; the binary animation formats; the
  `play` / `stop` server payload; `AdvancedPlayerAnimBone` per-axis transitions.
- Particle effects are only handed to handlers; nothing spawns them by default.
- The legacy Emotecraft fade (`beginTick`) is not applied.
