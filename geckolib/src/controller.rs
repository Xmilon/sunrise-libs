//! Animation controllers: one named track that plays queued animations, blends between them over
//! a transition time, and can be triggered from the server. A manager holds an object's
//! controllers; a global cache keeps one manager per entity, block entity or item.
use crate::anim::{Animation, BoneTransform, LoopMode, local_time};
use mod_api::Wire;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayState {
    /// Keep the controller running; any animation the predicate set is played.
    Continue,
    /// Stop the controller: its bones return to the bind pose.
    Stop,
}

/// A queue of animations to play one after another. Names are the keys of the `animations`
/// object in an `.animation.json` (`animation.gecko.walk`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawAnimation {
    stages: Vec<(String, LoopMode)>,
}

impl RawAnimation {
    pub fn begin() -> Self {
        Self::default()
    }

    fn then(mut self, name: &str, mode: LoopMode) -> Self {
        self.stages.push((name.to_owned(), mode));
        self
    }

    /// Play once, then move on to the next stage.
    pub fn then_play(self, name: &str) -> Self {
        self.then(name, LoopMode::PlayOnce)
    }

    /// Loop forever; later stages never start.
    pub fn then_loop(self, name: &str) -> Self {
        self.then(name, LoopMode::Loop)
    }

    /// Play once and stay on the last frame.
    pub fn then_play_and_hold(self, name: &str) -> Self {
        self.then(name, LoopMode::HoldOnLastFrame)
    }
}

/// What a controller's predicate sees each frame.
pub struct AnimationState {
    /// The object's age in ticks, with the partial tick.
    pub age: f64,
    pub partial: f32,
    /// A living entity's walk animation speed (0 to 1); 0 for anything else.
    pub walk_speed: f32,
    requested: Option<RawAnimation>,
}

impl AnimationState {
    pub fn is_moving(&self) -> bool {
        self.walk_speed > 0.02
    }

    /// Play `raw` on this controller (a no-op while it already plays it) and keep running.
    pub fn set_and_continue(&mut self, raw: RawAnimation) -> PlayState {
        self.requested = Some(raw);
        PlayState::Continue
    }
}

type Predicate = Box<dyn Fn(&mut AnimationState) -> PlayState + Send + Sync>;
/// Looks an animation up by name.
pub type FindAnimation<'a> = &'a dyn Fn(&str) -> Option<Arc<Animation>>;

struct Active {
    raw: RawAnimation,
    stage: usize,
    /// Tick the current stage began.
    start: f64,
    triggered: bool,
    done: bool,
}

pub struct AnimationController {
    name: String,
    transition_ticks: f64,
    predicate: Predicate,
    triggerables: HashMap<String, RawAnimation>,
    pending: Option<RawAnimation>,
    active: Option<Active>,
    last: HashMap<String, BoneTransform>,
    transition: Option<(HashMap<String, BoneTransform>, f64)>,
}

impl AnimationController {
    /// `transition_ticks` is how long the blend into a new animation takes.
    pub fn new(
        name: &str,
        transition_ticks: u32,
        predicate: impl Fn(&mut AnimationState) -> PlayState + Send + Sync + 'static,
    ) -> Self {
        Self {
            name: name.to_owned(),
            transition_ticks: f64::from(transition_ticks),
            predicate: Box::new(predicate),
            triggerables: HashMap::new(),
            pending: None,
            active: None,
            last: HashMap::new(),
            transition: None,
        }
    }

    /// A controller that loops `animation` for good.
    pub fn looping(animation: &str) -> Self {
        let raw = RawAnimation::begin().then_loop(animation);
        Self::new("main", 0, move |s| s.set_and_continue(raw.clone()))
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Name an animation the server (or code) can start with [`AnimatableManager::trigger`].
    /// While it runs the predicate is not asked; afterwards the predicate takes over again.
    pub fn triggerable(mut self, name: &str, raw: RawAnimation) -> Self {
        self.triggerables.insert(name.to_owned(), raw);
        self
    }

    fn switch(&mut self, raw: RawAnimation, triggered: bool, now: f64) {
        self.transition = Some((self.last.clone(), now));
        self.active = Some(Active {
            raw,
            stage: 0,
            start: now,
            triggered,
            done: false,
        });
    }

    fn sample(
        &mut self,
        now: f64,
        vars: &HashMap<String, f64>,
        find: FindAnimation,
    ) -> HashMap<String, BoneTransform> {
        let Some(a) = self.active.as_mut() else {
            return HashMap::new();
        };
        while let Some((name, mode)) = a.raw.stages.get(a.stage) {
            let Some(anim) = find(name) else { break };
            let (t, ended) = local_time(*mode, anim.length, (now - a.start) / 20.0);
            if ended && a.stage + 1 < a.raw.stages.len() {
                a.start += anim.length * 20.0;
                a.stage += 1;
                continue;
            }
            a.done = ended;
            return anim.sample(t, (now / 20.0).max(0.0), vars);
        }
        HashMap::new()
    }

    /// Advance to tick `now` and return the bone transforms this controller wants.
    pub fn update(
        &mut self,
        now: f64,
        state: &mut AnimationState,
        vars: &HashMap<String, f64>,
        find: FindAnimation,
    ) -> HashMap<String, BoneTransform> {
        if let Some(raw) = self.pending.take() {
            self.switch(raw, true, now);
        }
        if self.active.as_ref().is_some_and(|a| a.triggered && a.done) {
            self.active = None;
        }
        if !self.active.as_ref().is_some_and(|a| a.triggered) {
            state.requested = None;
            match (self.predicate)(state) {
                PlayState::Stop => {
                    self.active = None;
                    self.transition = None;
                }
                PlayState::Continue => {
                    if let Some(raw) = state.requested.take() {
                        if self.active.as_ref().map(|a| &a.raw) != Some(&raw) {
                            self.switch(raw, false, now);
                        }
                    }
                }
            }
        }
        let target = self.sample(now, vars, find);
        let blend = match &self.transition {
            Some((from, start)) if self.transition_ticks > 0.0 => {
                let t = ((now - start) / self.transition_ticks).clamp(0.0, 1.0) as f32;
                (t < 1.0).then(|| {
                    let bones = from.keys().chain(target.keys());
                    bones
                        .map(|b| {
                            let a = from.get(b).copied().unwrap_or_default();
                            let z = target.get(b).copied().unwrap_or_default();
                            (b.clone(), BoneTransform::lerp(&a, &z, t))
                        })
                        .collect::<HashMap<_, _>>()
                })
            }
            _ => None,
        };
        if blend.is_none() {
            self.transition = None;
        }
        let out = blend.unwrap_or(target);
        self.last = out.clone();
        out
    }
}

/// An object's controllers and its `variable.*` values for Molang.
pub struct AnimatableManager {
    controllers: Vec<AnimationController>,
    pub variables: HashMap<String, f64>,
}

impl AnimatableManager {
    pub fn new(controllers: Vec<AnimationController>) -> Self {
        Self {
            controllers,
            variables: HashMap::new(),
        }
    }

    /// Start the triggerable `anim` of `controller`. False when either name is unknown.
    pub fn trigger(&mut self, controller: &str, anim: &str) -> bool {
        let Some(c) = self.controllers.iter_mut().find(|c| c.name == controller) else {
            return false;
        };
        let Some(raw) = c.triggerables.get(anim).cloned() else {
            return false;
        };
        c.pending = Some(raw);
        true
    }

    /// Run every controller; a later controller overrides an earlier one on the bones both move.
    pub fn update(
        &mut self,
        age: f64,
        partial: f32,
        walk_speed: f32,
        find: FindAnimation,
    ) -> HashMap<String, BoneTransform> {
        let mut state = AnimationState {
            age,
            partial,
            walk_speed,
            requested: None,
        };
        let mut out = HashMap::new();
        for c in &mut self.controllers {
            out.extend(c.update(age, &mut state, &self.variables, find));
        }
        out
    }
}

/// Who an animation instance belongs to; also what a server trigger names.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Wire)]
pub enum AnimTarget {
    /// An entity by network id (`EntityRef::id`).
    Entity(u32),
    Block([i32; 3]),
    /// An item type by registry id (`ItemKey::registry_id`): every stack of it shares one.
    Item(u32),
}

struct Entry {
    manager: AnimatableManager,
    used: Instant,
}

static CACHE: Mutex<Option<HashMap<AnimTarget, Entry>>> = Mutex::new(None);

const IDLE: Duration = Duration::from_secs(30);
const PRUNE_ABOVE: usize = 64;

/// Run `f` on `target`'s manager, making it from `make` the first time. Managers unused for 30
/// seconds are dropped once the cache holds more than 64, so the cache never grows without bound.
pub fn with_manager<R>(
    target: &AnimTarget,
    make: impl FnOnce() -> Vec<AnimationController>,
    f: impl FnOnce(&mut AnimatableManager) -> R,
) -> R {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(HashMap::new);
    if cache.len() > PRUNE_ABOVE {
        cache.retain(|_, e| e.used.elapsed() < IDLE);
    }
    let entry = cache.entry(target.clone()).or_insert_with(|| Entry {
        manager: AnimatableManager::new(make()),
        used: Instant::now(),
    });
    entry.used = Instant::now();
    f(&mut entry.manager)
}

/// Start `anim` on `controller` of `target`'s cached manager, if one exists. The client-side half
/// of [`crate::trigger_anim`]; a target never drawn has nothing to trigger.
pub fn trigger_cached(target: &AnimTarget, controller: &str, anim: &str) -> bool {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let entry = guard.as_mut().and_then(|c| c.get_mut(target));
    entry.is_some_and(|e| e.manager.trigger(controller, anim))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::parse_animations;

    fn lib() -> HashMap<String, Arc<Animation>> {
        let src = r#"{"animations": {
          "idle": {"loop": true, "animation_length": 1.0, "bones": {"b": {"position": {"0": [0,0,0], "1": [0,0,0]}}}},
          "walk": {"loop": true, "animation_length": 1.0, "bones": {"b": {"position": {"0": [10,0,0], "1": [10,0,0]}}}},
          "attack": {"animation_length": 0.5, "bones": {"b": {"position": {"0": [0,50,0], "0.5": [0,50,0]}}}},
          "a": {"animation_length": 0.5, "bones": {"b": {"position": {"0": [1,0,0], "0.5": [1,0,0]}}}},
          "b": {"animation_length": 0.5, "bones": {"b": {"position": {"0": [2,0,0], "0.5": [2,0,0]}}}}
        }}"#;
        let file = parse_animations("t", src.as_bytes()).unwrap();
        file.animations.into_iter().collect()
    }

    fn x(m: &HashMap<String, BoneTransform>) -> f32 {
        m["b"].position[0]
    }

    fn y(m: &HashMap<String, BoneTransform>) -> f32 {
        m["b"].position[1]
    }

    fn walking(s: &mut AnimationState) -> PlayState {
        let anim = if s.is_moving() { "walk" } else { "idle" };
        s.set_and_continue(RawAnimation::begin().then_loop(anim))
    }

    #[test]
    fn predicate_picks_animation_and_transition_blends() {
        let lib = lib();
        let find = |n: &str| lib.get(n).cloned();
        let mut m = AnimatableManager::new(vec![AnimationController::new("move", 10, walking)]);
        assert_eq!(x(&m.update(0.0, 0.0, 0.0, &find)), 0.0);
        // Start walking: blends from idle (0) to walk (10) over 10 ticks, halfway at 5.
        m.update(100.0, 0.0, 1.0, &find);
        assert!((x(&m.update(105.0, 0.0, 1.0, &find)) - 5.0).abs() < 1e-4);
        assert_eq!(x(&m.update(120.0, 0.0, 1.0, &find)), 10.0);
    }

    #[test]
    fn queued_stages_play_in_order() {
        let lib = lib();
        let find = |n: &str| lib.get(n).cloned();
        let seq = |s: &mut AnimationState| {
            s.set_and_continue(
                RawAnimation::begin()
                    .then_play("a")
                    .then_play("b")
                    .then_loop("idle"),
            )
        };
        let mut m = AnimatableManager::new(vec![AnimationController::new("seq", 0, seq)]);
        assert_eq!(x(&m.update(0.0, 0.0, 0.0, &find)), 1.0);
        assert_eq!(x(&m.update(9.0, 0.0, 0.0, &find)), 1.0); // 0.45 s: still "a"
        assert_eq!(x(&m.update(15.0, 0.0, 0.0, &find)), 2.0); // 0.75 s: "b"
        assert_eq!(x(&m.update(25.0, 0.0, 0.0, &find)), 0.0); // 1.25 s: "idle"
    }

    #[test]
    fn triggered_animation_overrides_then_predicate_resumes() {
        let lib = lib();
        let find = |n: &str| lib.get(n).cloned();
        let c = AnimationController::new("move", 0, walking)
            .triggerable("attack", RawAnimation::begin().then_play("attack"));
        let mut m = AnimatableManager::new(vec![c]);
        m.update(0.0, 0.0, 0.0, &find);
        assert!(!m.trigger("move", "nope") && !m.trigger("nope", "attack"));
        assert!(m.trigger("move", "attack"));
        assert_eq!(y(&m.update(10.0, 0.0, 0.0, &find)), 50.0);
        assert_eq!(y(&m.update(15.0, 0.0, 0.0, &find)), 50.0); // 0.25 s in
        assert_eq!(y(&m.update(21.0, 0.0, 0.0, &find)), 50.0); // ended: holds its last frame
        assert_eq!(y(&m.update(22.0, 0.0, 0.0, &find)), 0.0); // idle again
    }

    #[test]
    fn stop_returns_to_bind_pose() {
        let lib = lib();
        let find = |n: &str| lib.get(n).cloned();
        let c = AnimationController::new("c", 0, |s| {
            if s.age < 5.0 {
                s.set_and_continue(RawAnimation::begin().then_loop("walk"))
            } else {
                PlayState::Stop
            }
        });
        let mut m = AnimatableManager::new(vec![c]);
        assert_eq!(x(&m.update(1.0, 0.0, 0.0, &find)), 10.0);
        assert!(m.update(6.0, 0.0, 0.0, &find).is_empty());
    }

    #[test]
    fn cache_keeps_one_manager_per_target_and_triggers_it() {
        let t = AnimTarget::Entity(424242);
        assert!(!trigger_cached(&t, "c", "x"));
        let make = || {
            vec![
                AnimationController::new("c", 0, |_| PlayState::Stop)
                    .triggerable("x", RawAnimation::begin()),
            ]
        };
        with_manager(&t, make, |m| m.variables.insert("v".into(), 1.0));
        let kept = with_manager(&t, Vec::new, |m| m.variables.get("v").copied());
        assert_eq!(kept, Some(1.0));
        assert!(trigger_cached(&t, "c", "x"));
    }
}
