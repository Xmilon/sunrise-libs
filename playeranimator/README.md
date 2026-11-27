# Player Animator

A native library mod for Sunrise: keyframe animation layers for player models. It recreates the
public behaviour of [KosmX's playerAnimator](https://github.com/KosmX/minecraftPlayerAnimator)
(MIT) on the public Sunrise mod API only: no `[[native.mixin]]`, no game module, no unsafe code.
It was written clean-room, from the public documentation and observed behaviour; no source of
playerAnimator or Emotecraft was read. Licence MIT.

It does nothing by itself. With no active layer the player model is not touched.

## What it does

- Loads Emotecraft JSON files (`version` 1 to 3) from `assets/<namespace>/player_animation/*.json`
  as `<namespace>:<file stem>`. A malformed file is skipped with a log line naming it.
- Plays animations on local and remote players, in the humanoid posing hook, ticked once per
  client tick.
- Stacks layers per player by priority; a higher layer wins on every part and axis it animates.
- Easings (easings.net), mirror, speed and fade modifiers.
- First-person control of the vanilla hands and held items.
- `playeranimator:play`: a server mod starts or stops an animation for everyone tracking a player.

## Public API (crate root)

| Item | Purpose |
| --- | --- |
| `Ease`, `Curve` | `Linear`, `Constant`, `In/Out/InOut(Curve)`; `Ease::apply(t)`, `Ease::parse(name)` |
| `Part`, `Axis`, `Transform` | `Head`, `Body` (whole model), `Torso`, arms, legs, items; pose values |
| `KeyframeAnimation`, `Keyframe` | parsed data; `KeyframeAnimation::from_json(file, text)`, `value_at`, `enabled` |
| `Animation` | trait: `tick`, `is_active`, `transform(part, base, tick_delta)`, `setup_frame`, `first_person_mode` |
| `KeyframeAnimationPlayer` | plays one `KeyframeAnimation`, loops at `return_tick` |
| `SpeedModifier(f32)`, `MirrorModifier`, `FadeModifier { length_ticks, ease }` | modifiers; `Modifier::wrap` |
| `ModifierLayer` | one animation plus modifiers: `set_animation`, `replace_with_fade`, `add_modifier` |
| `AnimationStack` | layers by priority: `add_layer`, `layer(id)` |
| `PlayerAnimationAccess` | `stack(uuid)`, `register_layer_factory(id, priority, factory)`, `animation(id)` |
| `FirstPersonMode`, `FirstPersonConfiguration` | `None`, `ThirdPersonModel`, `VanillaHands`, `Disabled` and per-hand flags |
| `play(host, player, animation_id, layer_id)`, `stop(host, player, layer_id)` | server to client payload |

Transform values: `x/y/z` are offsets from the vanilla position in model pixels, `pitch/yaw/roll`
are absolute radians. A file's angles are radians unless it says `"degrees": true`.
`Transform::bend` and `bend_direction` are kept as data.

## Using it from another mod

`sunrise-mod.toml`:

```toml
[dependencies]
playeranimator = "^0.1"
```

Register a layer for every player, then drive it from the client:

```rust
use playeranimator::{
    Ease, FadeModifier, KeyframeAnimationPlayer, ModifierLayer, PlayerAnimationAccess,
};

// In Hooks::register: every player, local and remote, gets a layer "mymod:emote" at priority 100.
PlayerAnimationAccess::register_layer_factory("mymod:emote", 100, |_uuid| ModifierLayer::new());

// Later, on the client: start assets/mymod/player_animation/wave.json on a player.
if let Some(animation) = PlayerAnimationAccess::animation("mymod:wave") {
    let stack = PlayerAnimationAccess::stack(player_uuid);
    if let Some(layer) = stack.lock().unwrap().layer("mymod:emote") {
        layer.replace_with_fade(
            FadeModifier { length_ticks: 5, ease: Ease::Linear },
            Box::new(KeyframeAnimationPlayer::new(animation)),
        );
    }
}

// From a server mod, for everyone tracking the player (the layer must exist on the clients):
// playeranimator::play(host, player, "mymod:wave", "mymod:emote")?;
```

## Wired hooks

`register` (payload), `add_client_reload_listeners` (JSON loader), `client_tick_post` (ticking, entity
id to UUID), `client_level_unload` (cleanup), `render_player_pre`/`post` and `humanoid_setup_anim`
(posing), `render_arm` and `render_hand` (first person).

## Differences and gaps

- Out of scope: bend drawing (Sunrise model parts do not deform), the binary `.emotecraft` format,
  GeckoLib-format player animations.
- `Body` (whole model) moves every part by its `x/y/z`; its rotation is not drawn.
- `RightItem` and `LeftItem` are parsed and stackable but not drawn: the posing hook has no item parts.
- A move's `turn` is ignored.
- First person: the API cannot draw the animated model in first person. `ThirdPersonModel` hides the
  vanilla hands and held items; `VanillaHands` hides the ones the configuration turns off; `Disabled`
  hides all. Held items are matched to a side assuming the main hand is the right one, because
  `render_hand` does not report the main arm.
- Modifiers apply to animations set after they are added, not to the one already playing.
- Animations tick from `client_tick_post`, not while the game is paused. `player_tick_pre` does not
  fire on the client, and the posing hook reports players as entity id 0, so the player being drawn
  is taken from `render_player_pre`.
- `register_json_animation_types` is not used: it extends Sunrise's own entity animation files, not
  this format.
- The play payload is optional: clients without the mod ignore it.
