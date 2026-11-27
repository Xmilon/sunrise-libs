# Player Animator for Sunrise: spec

A native library mod that recreates the public behaviour of KosmX's playerAnimator (MIT) on the
Sunrise mod API only (no `[[native.mixin]]`, no game module). Written from its public
README/wiki and observed behaviour; its source is never read, copied or paraphrased.

Mod id `playeranimator` (NeoForge's id, so ports that depend on it resolve). Licence MIT,
credits "Original by KosmX; recreated for Sunrise".

## What other mods get (public Rust API from the crate root)

- `Ease`: every easing the original has: `Linear`, `Constant`, and `In`/`Out`/`InOut` of
  `Sine`, `Quad`, `Cubic`, `Quart`, `Quint`, `Expo`, `Circ`, `Back`, `Elastic`, `Bounce`.
  `Ease::apply(t) -> f32` for `t` in `0..=1`; standard easings.net formulas.
- `Part`: `Head`, `Body` (whole model), `Torso`, `RightArm`, `LeftArm`, `RightLeg`, `LeftLeg`,
  `RightItem`, `LeftItem`.
- `Transform` per part: `x, y, z, pitch, yaw, roll` (+ `bend`, `bend_direction` kept as data but
  not drawn: Sunrise model parts do not deform; document it).
- `KeyframeAnimation`: parsed data: `begin_tick`, `end_tick`, `stop_tick`, `is_infinite`,
  `return_tick` (loop point), per part per axis keyframe lists `(tick, value, Ease)`, `enabled`
  flags per part/axis, `name`, `description`.
- Loader for the Emotecraft JSON format (`version` 1-3, `emote: { beginTick, endTick, stopTick,
  isLoop, returnTick, degrees, moves: [{ tick, easing, turn, <part>: { x, y, z, pitch, yaw, roll,
  bend, axis } }] }`) from `assets/<namespace>/player_animation/*.json`, keyed
  `<namespace>:<file stem>`. Refuse malformed files with a message naming the file; never panic.
- `Animation` trait: `tick()`, `is_active()`, `transform(part, base, tick_delta) -> Transform`,
  `setup_frame(tick_delta)`, `first_person_mode() -> FirstPersonMode`.
- `KeyframeAnimationPlayer` (implements `Animation`): plays one `KeyframeAnimation`; loops at
  `return_tick`; interpolates between keyframes with the target keyframe's `Ease`.
- Modifiers wrapping an `Animation`: `SpeedModifier(f32)`, `MirrorModifier` (swaps left/right,
  negates yaw/roll/x), `FadeModifier { length_ticks, ease }` used when switching animations
  (`ModifierLayer::replace_with_fade`).
- `ModifierLayer`: holds an optional `Animation` + modifier list; `set_animation`,
  `replace_with_fade(fade, anim)`, `is_active`.
- `AnimationStack`: per player, layers ordered by `priority: i32`; higher priority overrides lower
  per part/axis where the higher one is enabled.
- `PlayerAnimationAccess`: `stack(player_uuid)` on the client; `register_layer_factory(id,
  priority, factory)` so every player (local and remote) gets a layer at join.
- `FirstPersonMode`: `None`, `ThirdPersonModel`, `VanillaHands`, `Disabled`; with
  `FirstPersonConfiguration { show_right_arm, show_left_arm, show_right_item, show_left_item }`.
  Implement what the API's first-person hooks allow; document anything it cannot.

## Wiring into the game

- Apply the stack's transforms in the humanoid posing hook(s) the SDK exposes
  (`humanoid_setup_anim`, `living_model_posed`, posed parts / `HumanoidPart`), for local and
  remote players. No mod installed or no active layer: the model is untouched (free when unused).
- Tick active animations once per client tick.
- Extra beyond the original (small): `playeranimator:play` server→client payload so a server mod
  can start an animation id on a player for everyone tracking them (`play(host, player,
  animation_id, layer_id)`), and `stop`.

## Tests (plain `cargo test`, no game)

- Every `Ease` at 0, 0.5, 1 against the easings.net formulas.
- JSON loader: a valid v3 file, a looping one, a malformed one (refused with the file named).
- Player: value at keyframe ticks and between them; loop wraps at `return_tick`.
- Stack priority + enabled masks; mirror; fade halfway.

## Out of scope (say so in README)

Bend drawing, the binary `.emotecraft` format, GeckoLib-format player animations.
