//! PlayerAnimationLibrary for Sunrise: PAL-format player animations (Blockbench / GeckoLib JSON
//! with Molang, and legacy Emotecraft JSON), per-player controllers in priority layers with state
//! handlers, modifiers and keyframe events. Built on geckolib (formats, Molang) and playeranimator
//! (layers and posing hooks). Client side only; see README.md.
#![deny(unsafe_code)]

mod animation;
mod controller;

pub use animation::{
    Animation, Bone, BoneChannels, Channel, Effect, Extras, LoopType, normalise_bone, parse_file,
};
pub use controller::{
    AdjustmentModifier, AnimationData, AnimationState, EventHandler, EventResult, FadeModifier,
    MirrorModifier, Modifier, PlayerAnimationController, RawAnimation, SpeedModifier,
};
pub use geckolib::PlayState;
pub use playeranimator::{Curve, Ease, FirstPersonConfiguration, FirstPersonMode, Part, Transform};

use controller::Proxy;
use mod_api::{
    AddClientReloadListenersEvent, ClientHost, ClientLevelUnloadEvent, ClientReloadContext,
    ClientReloadListener, ClientReloadListenerContext, ClientTickPostEvent, FileToIdConverter,
    Hooks, Identifier, ReloadResourceError, SoundPlay, SoundSource,
};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

type Shared<T> = Arc<Mutex<T>>;
type Query = Arc<dyn Fn(u128) -> f64 + Send + Sync>;
type Listener = Arc<dyn Fn(u128, f32, &Effect) -> EventResult + Send + Sync>;

static ANIMATIONS: Mutex<BTreeMap<String, Arc<Animation>>> = Mutex::new(BTreeMap::new());
static CONTROLLERS: Mutex<BTreeMap<(u128, String), Shared<PlayerAnimationController>>> =
    Mutex::new(BTreeMap::new());
static FACTORIES: Mutex<usize> = Mutex::new(0);
static QUERIES: Mutex<BTreeMap<String, Query>> = Mutex::new(BTreeMap::new());
static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());
/// Built-in query values per player, read once a client tick.
static STATE: Mutex<BTreeMap<u128, HashMap<&'static str, f64>>> = Mutex::new(BTreeMap::new());
/// Default sound keyframes waiting for the next client tick: (player, `ns:id|volume|pitch`).
static SOUNDS: Mutex<Vec<(u128, String)>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What mods use. Client side only.
pub struct PlayerAnimationAccess;

impl PlayerAnimationAccess {
    /// Gives every player a controller made by `factory` (called with the player's UUID) in
    /// playeranimator layer `layer_id` at `priority` (0-10 idle, 1000 emotes, 1500+ gameplay).
    /// Call it once, during `Hooks::register`.
    pub fn register_factory(
        layer_id: &str,
        priority: i32,
        factory: impl Fn(u128) -> PlayerAnimationController + Send + Sync + 'static,
    ) {
        *lock(&FACTORIES) += 1;
        let id = layer_id.to_owned();
        playeranimator::PlayerAnimationAccess::register_layer_factory(
            layer_id,
            priority,
            move |uuid| {
                let c = Arc::new(Mutex::new(factory(uuid)));
                lock(&CONTROLLERS).insert((uuid, id.clone()), c.clone());
                let mut layer = playeranimator::ModifierLayer::new();
                layer.set_animation(Some(Box::new(Proxy(c))));
                layer
            },
        );
    }

    /// The player's controller of `layer_id`, made on first use. Valid until the world is left.
    pub fn layer(player: u128, layer_id: &str) -> Option<Shared<PlayerAnimationController>> {
        drop(playeranimator::PlayerAnimationAccess::stack(player));
        lock(&CONTROLLERS)
            .get(&(player, layer_id.to_owned()))
            .cloned()
    }

    /// Whether any of the player's controllers plays something.
    pub fn is_active(player: u128) -> bool {
        let cs: Vec<_> = lock(&CONTROLLERS)
            .range((player, String::new())..)
            .take_while(|((p, _), _)| *p == player)
            .map(|(_, c)| c.clone())
            .collect();
        cs.iter().any(|c| lock(c).is_active())
    }

    /// A loaded animation by `<namespace>:<name in the file>`.
    pub fn animation(id: &str) -> Option<Arc<Animation>> {
        lock(&ANIMATIONS).get(id).cloned()
    }

    pub fn has_animation(id: &str) -> bool {
        lock(&ANIMATIONS).contains_key(id)
    }

    pub fn animations() -> Vec<String> {
        lock(&ANIMATIONS).keys().cloned().collect()
    }

    pub fn mod_animations(namespace: &str) -> Vec<String> {
        let prefix = format!("{namespace}:");
        lock(&ANIMATIONS)
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect()
    }

    /// Makes `query.<name>` read `f(player)`. False for a dotted or empty name. A later
    /// registration replaces an earlier one: prefix names with the mod id.
    pub fn register_query(name: &str, f: impl Fn(u128) -> f64 + Send + Sync + 'static) -> bool {
        if name.is_empty() || name.contains('.') {
            return false;
        }
        lock(&QUERIES).insert(name.to_ascii_lowercase(), Arc::new(f));
        true
    }

    /// Runs for every sound, particle and timeline keyframe a controller's own handler passed.
    pub fn add_keyframe_listener(
        f: impl Fn(u128, f32, &Effect) -> EventResult + Send + Sync + 'static,
    ) {
        lock(&LISTENERS).push(Arc::new(f));
    }
}

pub(crate) fn query(player: u128, name: &str) -> Option<f64> {
    let custom = lock(&QUERIES).get(name).cloned();
    if let Some(f) = custom {
        return Some(f(player));
    }
    lock(&STATE).get(&player)?.get(name).copied()
}

pub(crate) fn animation_data(player: u128, partial_tick: f32) -> AnimationData {
    let q = |n| query(player, n).unwrap_or(0.0);
    AnimationData {
        partial_tick,
        velocity: [q("velocity_x"), q("velocity_y"), q("velocity_z")],
        is_moving: q("is_moving") != 0.0,
        is_first_person_pass: false,
    }
}

pub(crate) fn global_event(player: u128, tick: f32, effect: &Effect) {
    let listeners = lock(&LISTENERS).clone();
    if listeners
        .iter()
        .any(|l| l(player, tick, effect) != EventResult::Pass)
    {
        return;
    }
    if let Effect::Sound { effect } = effect {
        lock(&SOUNDS).push((player, effect.clone()));
    }
}

/// `ns:id|volume|pitch`, the last two optional.
fn sound(spec: &str) -> (&str, f32, f32) {
    let mut it = spec.split('|');
    let id = it.next().unwrap_or("").trim();
    let mut num = || it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(1.0);
    (id, num(), num())
}

/// Reads `assets/<namespace>/player_animations/*.json`.
struct Loader;

impl ClientReloadListener for Loader {
    fn prepare(
        &self,
        context: &ClientReloadContext,
    ) -> Result<Box<dyn FnOnce() + Send + 'static>, ReloadResourceError> {
        let mut loaded = BTreeMap::new();
        for id in context.list() {
            let name = id.to_string();
            let ns = name.split(':').next().unwrap_or("minecraft").to_owned();
            let parsed = context
                .read(id)
                .ok_or_else(|| format!("{name}: unreadable"))
                .and_then(|b| parse_file(&ns, &name, b));
            // Like vanilla's JSON listeners: log the bad file, keep the rest.
            match parsed {
                Ok(list) => loaded.extend(list.into_iter().map(|a| (a.id.clone(), Arc::new(a)))),
                Err(e) => log::warn!("player_animation_library: skipped {e}"),
            }
        }
        Ok(Box::new(move || {
            log::info!("player_animation_library: {} animations", loaded.len());
            *lock(&ANIMATIONS) = loaded;
        }))
    }
}

fn read_state(host: &dyn ClientHost, player: mod_api::PlayerRef) -> HashMap<&'static str, f64> {
    let e = player.entity();
    let b = |v: Option<bool>| f64::from(u8::from(v.unwrap_or(false)));
    let v = e.velocity(host).unwrap_or([0.0; 3]);
    let ground = (v[0] * v[0] + v[2] * v[2]).sqrt() * 20.0;
    let mut s = HashMap::from([
        ("velocity_x", v[0]),
        ("velocity_y", v[1]),
        ("velocity_z", v[2]),
        ("ground_speed", ground),
        ("vertical_speed", v[1] * 20.0),
        ("is_moving", f64::from(u8::from(ground > 0.05))),
        ("is_on_ground", b(e.on_ground(host))),
        ("is_sneaking", b(e.is_crouching(host))),
        ("is_sprinting", b(e.is_sprinting(host))),
        ("is_swimming", b(e.is_swimming(host))),
        ("is_riding", b(e.is_passenger(host))),
        (
            "life_time",
            f64::from(e.tick_count(host).unwrap_or(0)) / 20.0,
        ),
        ("is_first_person", 0.0),
    ]);
    if let Some(l) = host.living(e) {
        s.insert("is_sleeping", b(l.is_sleeping(host)));
        s.insert("health", f64::from(l.health(host).unwrap_or(0.0)));
        s.insert("max_health", f64::from(l.max_health(host).unwrap_or(0.0)));
    }
    s
}

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn add_client_reload_listeners(
        &self,
        _cx: &dyn ClientReloadListenerContext,
        event: &mut AddClientReloadListenersEvent<'_>,
    ) {
        let (Ok(id), Ok(files)) = (
            Identifier::parse("player_animation_library:player_animations"),
            FileToIdConverter::json("player_animations"),
        ) else {
            return;
        };
        if let Err(e) = event.listeners.add_listener(id, files, Arc::new(Loader)) {
            log::warn!("player_animation_library: loader not registered: {e:?}");
        }
    }

    /// Gives the local player its controllers, reads the query values of every player with
    /// controllers, and plays the default sound keyframes.
    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        if *lock(&FACTORIES) > 0 {
            if let Some(me) = host.local_player() {
                drop(playeranimator::PlayerAnimationAccess::stack(me.uuid()));
            }
        }
        let players: Vec<u128> = lock(&CONTROLLERS).keys().map(|(p, _)| *p).collect();
        let mut state = BTreeMap::new();
        for uuid in players {
            if let Some(p) = host.player(uuid) {
                state.insert(uuid, read_state(&*host, p));
            }
        }
        *lock(&STATE) = state;
        for (uuid, spec) in std::mem::take(&mut *lock(&SOUNDS)) {
            let Some(pos) = host.player(uuid).and_then(|p| p.entity().position(&*host)) else {
                continue;
            };
            let (id, volume, pitch) = sound(&spec);
            let play = SoundPlay::at(id, SoundSource::Players, pos)
                .with_volume(volume)
                .with_pitch(pitch);
            if host.play_local_sound(&play, 0).is_none() {
                log::warn!("player_animation_library: cannot play sound {spec:?}");
            }
        }
    }

    fn client_level_unload(
        &self,
        _host: &mut dyn ClientHost,
        _event: &mut ClientLevelUnloadEvent<'_>,
    ) {
        lock(&CONTROLLERS).clear();
        lock(&STATE).clear();
        lock(&SOUNDS).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn load(src: &str) {
        for a in parse_file("t", "t:x", src.as_bytes()).unwrap() {
            lock(&ANIMATIONS).insert(a.id.clone(), Arc::new(a));
        }
    }

    const FILE: &str = r#"{"animations": {
      "raise": {"animation_length": 0.5, "bones": {"right_arm": {"rotation": {"0": [0, 0, 0], "0.5": [-90, 0, 0]}}}},
      "spin": {"animation_length": 1, "loop": true, "bones": {"head": {"rotation": ["q.anim_time * 360", 0, 0]}}},
      "ticker": {"animation_length": 1, "bones": {"body": {"position": [0, "v.n = (v.n ?? 0) + 1; return v.n;", 0]}},
        "sound_effects": {"0.1": {"effect": "minecraft:a"}, "0.5": {"effect": "minecraft:b|0.5|2"}}},
      "fades": {"animation_length": 1, "bones": {"left_leg": {"position": [0, 10, 0]}},
        "player_animation_library": {"beginTick": 4, "endTick": 10, "stopTick": 20}}
    }}"#;

    fn pitch(c: &mut PlayerAnimationController, part: Part) -> f32 {
        c.transform(part, Transform::default()).pitch
    }

    #[test]
    fn state_handler_queues_and_triggers() {
        load(FILE);
        let mut c = PlayerAnimationController::new(1, |c, _| {
            c.set_animation(
                RawAnimation::begin()
                    .then_play("t:raise")
                    .then_loop("t:spin"),
            );
            PlayState::Continue
        });
        c.setup_frame(0.0);
        assert_eq!(c.current_animation().unwrap().id, "t:raise");
        for _ in 0..10 {
            c.tick();
            c.setup_frame(0.0);
        }
        assert!(
            (pitch(&mut c, Part::RightArm)).abs() < 1e-5,
            "raise ended, spin started"
        );
        assert_eq!(c.current_animation().unwrap().id, "t:spin");
        c.tick();
        c.tick();
        c.tick();
        c.tick();
        c.tick();
        // 5 ticks into the spin: q.anim_time * 360 = 90 degrees.
        assert!((pitch(&mut c, Part::Head) - 90f32.to_radians()).abs() < 1e-4);
        assert!(c.trigger_animation("t:raise"));
        assert!(!c.trigger_animation("t:nope"));
        c.setup_frame(0.0);
        assert_eq!(
            c.current_animation().unwrap().id,
            "t:raise",
            "a trigger overrides the handler"
        );
        for _ in 0..10 {
            c.tick();
        }
        assert!(!c.is_triggered());
        c.setup_frame(0.0);
        assert_eq!(
            c.current_animation().unwrap().id,
            "t:raise",
            "the handler resumes"
        );
    }

    #[test]
    fn hold_x_times_wait_pause_and_speed() {
        load(FILE);
        let mut c = PlayerAnimationController::idle(2);
        c.set_animation(RawAnimation::begin().then_play_and_hold("t:raise"));
        for _ in 0..30 {
            c.tick();
        }
        assert!(c.has_animation_finished() && c.is_active());
        assert!((pitch(&mut c, Part::RightArm) + 90f32.to_radians()).abs() < 1e-4);
        c.set_animation(
            RawAnimation::begin()
                .then_play_x_times("t:raise", 2)
                .then_wait(5.0)
                .then_play("t:spin"),
        );
        for _ in 0..20 {
            c.tick();
        }
        assert!(c.current_animation().is_none(), "waiting");
        for _ in 0..5 {
            c.tick();
        }
        assert_eq!(c.current_animation().unwrap().id, "t:spin");
        c.pause();
        c.tick();
        assert_eq!(c.animation_ticks(), 0.0);
        c.unpause();
        c.set_animation_speed(2.0);
        c.tick();
        assert_eq!(c.animation_ticks(), 2.0);
        c.stop();
        assert!(!c.is_active());
        assert_eq!(
            c.transform(
                Part::Head,
                Transform {
                    pitch: 0.3,
                    ..Default::default()
                }
            )
            .pitch,
            0.3
        );
    }

    #[test]
    fn variables_persist_and_events_fire_once() {
        load(FILE);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let mut c = PlayerAnimationController::idle(3);
        c.set_sound_keyframe_handler(move |_, t, e| {
            lock(&s).push((t, e.clone()));
            if t < 5.0 {
                EventResult::Success
            } else {
                EventResult::Pass
            }
        });
        c.set_animation(RawAnimation::begin().then_loop("t:ticker"));
        let y1 = c.transform(Part::Body, Transform::default()).y;
        let y2 = c.transform(Part::Body, Transform::default()).y;
        assert_eq!((y1, y2), (1.0, 2.0), "body Y is not negated; v.n persists");
        assert_eq!(c.variable("n"), Some(2.0));
        for _ in 0..25 {
            c.tick();
        }
        let ticks: Vec<f32> = lock(&seen).iter().map(|e| e.0).collect();
        assert_eq!(
            ticks,
            [2.0, 10.0, 2.0],
            "each keyframe once per playthrough"
        );
        // The passed one at tick 10 went to the default sound queue.
        assert!(
            lock(&SOUNDS)
                .iter()
                .any(|(p, s)| *p == 3 && s == "minecraft:b|0.5|2")
        );
        assert_eq!(sound("minecraft:b|0.5|2"), ("minecraft:b", 0.5, 2.0));
        assert_eq!(sound("minecraft:a"), ("minecraft:a", 1.0, 1.0));
    }

    #[test]
    fn modifiers_mirror_adjust_and_file_fades() {
        load(FILE);
        let mut c = PlayerAnimationController::idle(4);
        c.set_animation(RawAnimation::begin().then_play_and_hold("t:raise"));
        for _ in 0..10 {
            c.tick();
        }
        c.add_modifier(MirrorModifier);
        assert!((pitch(&mut c, Part::LeftArm) + 90f32.to_radians()).abs() < 1e-4);
        assert_eq!(pitch(&mut c, Part::RightArm), 0.0);
        c.add_modifier(AdjustmentModifier(Box::new(|n, b| {
            if n == "left_arm" {
                b.rotation = Some([0.5, 0.0, 0.0]);
            }
        })));
        assert_eq!(pitch(&mut c, Part::LeftArm), 0.5);
        c.remove_all_modifiers();
        c.add_modifier(SpeedModifier(0.5));
        c.set_animation(RawAnimation::begin().then_play("t:fades"));
        // Fade-in: 2 ticks of 4 (half speed: 4 ticks), in-out sine at half is half.
        for _ in 0..4 {
            c.tick();
        }
        assert!((c.transform(Part::LeftLeg, Transform::default()).y + 5.0).abs() < 1e-4);
        c.remove_all_modifiers();
        for _ in 0..13 {
            c.tick();
        }
        // Tick 15 of a fade-out from 10 to 20: half.
        assert!((c.transform(Part::LeftLeg, Transform::default()).y + 5.0).abs() < 1e-4);
    }

    #[test]
    fn replace_with_fade_blends() {
        load(FILE);
        let mut c = PlayerAnimationController::idle(5);
        c.set_animation(RawAnimation::begin().then_play_and_hold("t:raise"));
        for _ in 0..10 {
            c.tick();
        }
        c.replace_animation_with_fade(4.0, Ease::Linear, RawAnimation::begin().then_loop("t:spin"));
        c.tick();
        c.tick();
        // Halfway from -90 degrees to the spin's 36 degrees (2 ticks in).
        let p = pitch(&mut c, Part::RightArm);
        assert!((p - (-45f32).to_radians()).abs() < 1e-4, "{p}");
        c.tick();
        c.tick();
        assert_eq!(pitch(&mut c, Part::RightArm), 0.0);
    }

    #[test]
    fn queries_register_and_refuse_dots() {
        assert!(!PlayerAnimationAccess::register_query("a.b", |_| 1.0));
        assert!(PlayerAnimationAccess::register_query("test_q", |p| p as f64));
        assert_eq!(query(7, "test_q"), Some(7.0));
        assert_eq!(query(7, "unset"), None);
    }

    #[test]
    fn legacy_emotes_play_in_vanilla_space() {
        let emote = r#"{"name": "Wave", "emote": {"degrees": true, "beginTick": 0, "stopTick": 10,
          "moves": [{"tick": 0, "rightArm": {"pitch": 0}}, {"tick": 10, "rightArm": {"pitch": -90}}]}}"#;
        load(&emote.replace("Wave", "wave"));
        let mut c = PlayerAnimationController::idle(9);
        c.set_animation(RawAnimation::begin().then_play_and_hold("t:wave"));
        for _ in 0..12 {
            c.tick();
        }
        assert!((pitch(&mut c, Part::RightArm) + 90f32.to_radians()).abs() < 1e-4);
        assert_eq!(
            pitch(&mut c, Part::LeftArm),
            0.0,
            "unanimated parts keep the vanilla pose"
        );
    }
}
