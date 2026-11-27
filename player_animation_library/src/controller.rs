//! The per-player controller: a state handler run every frame, triggered and queued animations,
//! loop types, speed, pause, fades, modifiers, Molang variables and keyframe events.
use crate::animation::{Animation, Bone, Effect, LoopType};
use geckolib::{MolangCtx, MolangEnv, PlayState};
use playeranimator::{Axis, Ease, FirstPersonConfiguration, FirstPersonMode, Part, Transform};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationState {
    Running,
    Paused,
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Play(String, LoopType),
    Wait(f32),
}

/// A queue of animations by id (`ns:name`), played one after another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawAnimation {
    stages: Vec<Stage>,
}

impl RawAnimation {
    pub fn begin() -> Self {
        Self::default()
    }
    pub fn then(mut self, id: &str, loop_type: LoopType) -> Self {
        self.stages.push(Stage::Play(id.into(), loop_type));
        self
    }
    /// With the file's own loop setting.
    pub fn then_play(self, id: &str) -> Self {
        self.then(id, LoopType::Default)
    }
    pub fn then_loop(self, id: &str) -> Self {
        self.then(id, LoopType::Loop)
    }
    pub fn then_play_and_hold(self, id: &str) -> Self {
        self.then(id, LoopType::HoldOnLastFrame)
    }
    pub fn then_play_x_times(self, id: &str, times: u32) -> Self {
        (0..times).fold(self, |r, _| r.then(id, LoopType::PlayOnce))
    }
    /// Poses nothing for `ticks`.
    pub fn then_wait(mut self, ticks: f32) -> Self {
        self.stages.push(Stage::Wait(ticks));
        self
    }
}

/// What a state handler sees each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnimationData {
    pub partial_tick: f32,
    /// Blocks per tick.
    pub velocity: [f64; 3],
    pub is_moving: bool,
    /// Always false: the animated model is not drawn in first person.
    pub is_first_person_pass: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventResult {
    /// Not handled: the next handler (then the global ones, then the default) runs.
    Pass,
    Success,
    Fail,
}

/// `(player, animation tick, effect)`.
pub type EventHandler = Box<dyn FnMut(u128, f32, &Effect) -> EventResult + Send>;
type StateHandler =
    Box<dyn FnMut(&mut PlayerAnimationController, &AnimationData) -> PlayState + Send>;

/// Changes what the controller poses. The first modifier added is the outermost.
pub trait Modifier: Send {
    fn tick(&mut self) {}
    /// Bone `name`, given `inner`, which reads any bone from the modifiers below and the animation.
    fn bone(&self, name: &str, inner: &mut dyn FnMut(&str) -> Bone) -> Bone {
        inner(name)
    }
    /// A multiple of the animation's pace.
    fn speed(&self) -> f32 {
        1.0
    }
    /// How much of the animation shows, 0 to 1.
    fn weight(&self) -> f32 {
        1.0
    }
    /// Removed once true.
    fn can_remove(&self) -> bool {
        false
    }
}

/// Fades the animation in from the vanilla pose, or out to it (then removes itself).
pub struct FadeModifier {
    length: f32,
    ease: Ease,
    out: bool,
    elapsed: f32,
}

impl FadeModifier {
    pub fn fade_in(ticks: f32, ease: Ease) -> Self {
        Self {
            length: ticks,
            ease,
            out: false,
            elapsed: 0.0,
        }
    }
    pub fn fade_out(ticks: f32, ease: Ease) -> Self {
        Self {
            length: ticks,
            ease,
            out: true,
            elapsed: 0.0,
        }
    }
}

impl Modifier for FadeModifier {
    fn tick(&mut self) {
        self.elapsed += 1.0;
    }
    fn weight(&self) -> f32 {
        let p = if self.length > 0.0 {
            (self.elapsed / self.length).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let w = self.ease.apply(p);
        if self.out { 1.0 - w } else { w }
    }
    fn can_remove(&self) -> bool {
        self.out && self.elapsed >= self.length
    }
}

pub struct SpeedModifier(pub f32);

impl Modifier for SpeedModifier {
    fn speed(&self) -> f32 {
        self.0
    }
}

/// Left and right swapped.
pub struct MirrorModifier;

fn mirror_name(name: &str) -> String {
    if let Some(r) = name.strip_prefix("left") {
        format!("right{r}")
    } else if let Some(r) = name.strip_prefix("right") {
        format!("left{r}")
    } else {
        name.into()
    }
}

impl Modifier for MirrorModifier {
    fn bone(&self, name: &str, inner: &mut dyn FnMut(&str) -> Bone) -> Bone {
        let mut b = inner(&mirror_name(name));
        b.position = b.position.map(|[x, y, z]| [-x, y, z]);
        b.rotation = b.rotation.map(|[x, y, z]| [x, -y, -z]);
        b
    }
}

/// Edits any bone after the animation.
pub struct AdjustmentModifier(pub Box<dyn Fn(&str, &mut Bone) + Send>);

impl Modifier for AdjustmentModifier {
    fn bone(&self, name: &str, inner: &mut dyn FnMut(&str) -> Bone) -> Bone {
        let mut b = inner(name);
        (self.0)(name, &mut b);
        b
    }
}

/// Where in an animation the controller is.
#[derive(Clone)]
struct Cursor {
    anim: Arc<Animation>,
    tick: f32,
    loop_type: LoopType,
    /// Effects before this index have fired this playthrough.
    fired: usize,
}

struct Fade {
    from: Option<Cursor>,
    elapsed: f32,
    length: f32,
    ease: Ease,
}

pub(crate) fn bone_name(part: Part) -> &'static str {
    match part {
        Part::Head => "head",
        Part::Torso => "torso",
        Part::Body => "body",
        Part::RightArm => "right_arm",
        Part::LeftArm => "left_arm",
        Part::RightLeg => "right_leg",
        Part::LeftLeg => "left_leg",
        Part::RightItem => "right_item",
        Part::LeftItem => "left_item",
    }
}

fn part_of(name: &str) -> Option<Part> {
    Part::ALL.into_iter().find(|p| bone_name(*p) == name)
}

/// A PAL-space bone on the vanilla pose `base` (playeranimator's space: model pixels, Y down,
/// radians). PAL's Y is up except on `body`, whose rotation X and Y are mirrored instead.
fn apply(part: Part, mut t: Transform, b: Bone) -> Transform {
    let body = part == Part::Body;
    if let Some([x, y, z]) = b.position {
        (t.x, t.y, t.z) = (x, if body { y } else { -y }, z);
    }
    if let Some([x, y, z]) = b.rotation {
        (t.pitch, t.yaw, t.roll) = if body { (-x, -y, z) } else { (x, y, z) };
    }
    if let Some(bend) = b.bend {
        t.bend = bend;
    }
    t
}

/// The inverse of [`apply`] for a legacy (playeranimator-space) emote.
// shortcut: an axis the emote leaves alone reads 0 when another axis of the channel moves; per-axis
// bones would keep vanilla there.
fn legacy_bone(anim: &playeranimator::KeyframeAnimation, part: Part, tick: f32) -> Bone {
    let v = |a: Axis| anim.value_at(part, a, tick);
    let three = |a: [Axis; 3]| {
        let [x, y, z] = a.map(v);
        (x.is_some() || y.is_some() || z.is_some()).then(|| [x, y, z].map(|n| n.unwrap_or(0.0)))
    };
    let body = part == Part::Body;
    Bone {
        position: three([Axis::X, Axis::Y, Axis::Z])
            .map(|[x, y, z]| [x, if body { y } else { -y }, z]),
        rotation: three([Axis::Pitch, Axis::Yaw, Axis::Roll])
            .map(|[x, y, z]| if body { [-x, -y, z] } else { [x, y, z] }),
        scale: None,
        bend: v(Axis::Bend),
    }
}

struct Env<'a> {
    vars: &'a mut HashMap<String, f64>,
    speed: f32,
    player: u128,
}

impl MolangEnv for Env<'_> {
    fn query(&self, name: &str) -> Option<f64> {
        match name {
            "controller_speed" => Some(f64::from(self.speed)),
            _ => crate::query(self.player, name),
        }
    }
    fn get_var(&self, name: &str) -> Option<f64> {
        self.vars.get(name).copied()
    }
    fn set_var(&mut self, name: &str, value: f64) {
        self.vars.insert(name.into(), value);
    }
}

/// One layer's animation player for one player. Made by a factory given to
/// [`crate::PlayerAnimationAccess::register_factory`]; usable alone with `tick` and `transform`.
pub struct PlayerAnimationController {
    player: u128,
    handler: Option<StateHandler>,
    raw: Option<RawAnimation>,
    triggered: bool,
    stage: usize,
    cursor: Option<Cursor>,
    wait_left: f32,
    finished: bool,
    state: AnimationState,
    speed: f32,
    fade: Option<Fade>,
    modifiers: Vec<Box<dyn Modifier>>,
    pub first_person_mode: FirstPersonMode,
    pub first_person_configuration: FirstPersonConfiguration,
    vars: HashMap<String, f64>,
    sound_handler: Option<EventHandler>,
    particle_handler: Option<EventHandler>,
    instruction_handler: Option<EventHandler>,
    partial: f32,
}

impl PlayerAnimationController {
    /// `handler(controller, data)` runs every frame unless a triggered animation plays; it calls
    /// [`Self::set_animation`] and returns whether to keep going. Do not lock this controller
    /// through [`crate::PlayerAnimationAccess::layer`] from inside it.
    pub fn new(
        player: u128,
        handler: impl FnMut(&mut PlayerAnimationController, &AnimationData) -> PlayState
        + Send
        + 'static,
    ) -> Self {
        Self {
            handler: Some(Box::new(handler)),
            ..Self::idle(player)
        }
    }

    /// A controller without a state handler: it plays only what is set or triggered.
    pub fn idle(player: u128) -> Self {
        Self {
            player,
            handler: None,
            raw: None,
            triggered: false,
            stage: 0,
            cursor: None,
            wait_left: 0.0,
            finished: false,
            state: AnimationState::Stopped,
            speed: 1.0,
            fade: None,
            modifiers: Vec::new(),
            first_person_mode: FirstPersonMode::None,
            first_person_configuration: FirstPersonConfiguration::default(),
            vars: HashMap::new(),
            sound_handler: None,
            particle_handler: None,
            instruction_handler: None,
            partial: 0.0,
        }
    }

    pub fn player(&self) -> u128 {
        self.player
    }

    /// Plays `raw` from its start, unless it is already what plays.
    pub fn set_animation(&mut self, raw: RawAnimation) {
        if self.raw.as_ref() != Some(&raw) {
            self.start(raw, 0.0);
        }
    }

    /// Plays `raw` from `start_tick` into its first animation, even if it already plays.
    pub fn start(&mut self, raw: RawAnimation, start_tick: f32) {
        self.raw = Some(raw);
        self.finished = false;
        if self.state == AnimationState::Stopped {
            self.state = AnimationState::Running;
        }
        self.start_stage(0, start_tick);
    }

    fn start_stage(&mut self, i: usize, tick: f32) {
        self.stage = i;
        self.cursor = None;
        let stage = self.raw.as_ref().and_then(|r| r.stages.get(i)).cloned();
        match stage {
            None => {
                self.finished = true;
                if self.triggered {
                    self.triggered = false;
                    self.raw = None;
                }
            }
            Some(Stage::Wait(t)) => self.wait_left = t - tick,
            Some(Stage::Play(id, lt)) => match crate::PlayerAnimationAccess::animation(&id) {
                Some(anim) => {
                    let fired = anim.effects.partition_point(|e| e.0 < tick);
                    let loop_type = if lt == LoopType::Default {
                        anim.loop_type
                    } else {
                        lt
                    };
                    self.cursor = Some(Cursor {
                        anim,
                        tick,
                        loop_type,
                        fired,
                    });
                }
                None => {
                    log::warn!("player_animation_library: unknown animation {id:?}");
                    self.start_stage(i + 1, 0.0);
                }
            },
        }
    }

    /// Plays animation `id` over the state handler until it ends. False (and a log line) for an
    /// unknown id.
    pub fn trigger_animation(&mut self, id: &str) -> bool {
        if crate::PlayerAnimationAccess::animation(id).is_none() {
            log::warn!("player_animation_library: cannot trigger unknown animation {id:?}");
            return false;
        }
        self.trigger_raw(RawAnimation::begin().then_play(id));
        true
    }

    pub fn trigger_raw(&mut self, raw: RawAnimation) {
        self.triggered = true;
        self.start(raw, 0.0);
    }

    pub fn stop_triggered_animation(&mut self) {
        if self.triggered {
            self.triggered = false;
            self.raw = None;
            self.cursor = None;
        }
    }

    pub fn stop(&mut self) {
        self.triggered = false;
        self.raw = None;
        self.cursor = None;
        self.state = AnimationState::Stopped;
    }

    pub fn pause(&mut self) {
        if self.state == AnimationState::Running {
            self.state = AnimationState::Paused;
        }
    }

    pub fn unpause(&mut self) {
        if self.state == AnimationState::Paused {
            self.state = AnimationState::Running;
        }
    }

    /// Restarts what plays from its first stage.
    pub fn force_animation_reset(&mut self) {
        if let Some(raw) = self.raw.clone() {
            self.start(raw, 0.0);
        }
    }

    /// Cross-fades over `ticks` from what plays now to `raw`.
    pub fn replace_animation_with_fade(&mut self, ticks: f32, ease: Ease, raw: RawAnimation) {
        let from = self.cursor.take();
        self.start(raw, 0.0);
        self.fade = (ticks > 0.0).then_some(Fade {
            from,
            elapsed: 0.0,
            length: ticks,
            ease,
        });
    }

    pub fn is_active(&self) -> bool {
        self.state != AnimationState::Stopped && (self.cursor.is_some() || self.fade.is_some())
    }

    pub fn animation_state(&self) -> AnimationState {
        self.state
    }

    pub fn has_animation_finished(&self) -> bool {
        self.finished
    }

    pub fn is_triggered(&self) -> bool {
        self.triggered
    }

    /// Ticks into the current animation.
    pub fn animation_ticks(&self) -> f32 {
        self.cursor.as_ref().map_or(0.0, |c| c.tick)
    }

    /// Seconds into the current animation.
    pub fn animation_time(&self) -> f32 {
        self.animation_ticks() / 20.0
    }

    pub fn current_animation(&self) -> Option<Arc<Animation>> {
        self.cursor.as_ref().map(|c| c.anim.clone())
    }

    pub fn current_raw_animation(&self) -> Option<&RawAnimation> {
        self.raw.as_ref()
    }

    pub fn animation_speed(&self) -> f32 {
        self.speed
    }

    pub fn set_animation_speed(&mut self, speed: f32) {
        self.speed = speed.max(0.0);
    }

    /// Outermost of the existing ones.
    pub fn add_modifier(&mut self, m: impl Modifier + 'static) {
        self.modifiers.insert(0, Box::new(m));
    }

    /// Innermost: closest to the animation.
    pub fn add_modifier_last(&mut self, m: impl Modifier + 'static) {
        self.modifiers.push(Box::new(m));
    }

    pub fn add_modifier_before(&mut self, index: usize, m: impl Modifier + 'static) {
        self.modifiers
            .insert(index.min(self.modifiers.len()), Box::new(m));
    }

    pub fn remove_modifier(&mut self, index: usize) {
        if index < self.modifiers.len() {
            self.modifiers.remove(index);
        }
    }

    pub fn remove_all_modifiers(&mut self) {
        self.modifiers.clear();
    }

    pub fn modifier_count(&self) -> usize {
        self.modifiers.len()
    }

    pub fn set_sound_keyframe_handler(
        &mut self,
        h: impl FnMut(u128, f32, &Effect) -> EventResult + Send + 'static,
    ) {
        self.sound_handler = Some(Box::new(h));
    }

    pub fn set_particle_keyframe_handler(
        &mut self,
        h: impl FnMut(u128, f32, &Effect) -> EventResult + Send + 'static,
    ) {
        self.particle_handler = Some(Box::new(h));
    }

    pub fn set_custom_instruction_keyframe_handler(
        &mut self,
        h: impl FnMut(u128, f32, &Effect) -> EventResult + Send + 'static,
    ) {
        self.instruction_handler = Some(Box::new(h));
    }

    /// A Molang `variable.*` of this controller.
    pub fn variable(&self, name: &str) -> Option<f64> {
        self.vars.get(name).copied()
    }

    fn fire(&mut self, tick: f32, effect: &Effect) {
        let handler = match effect {
            Effect::Sound { .. } => &mut self.sound_handler,
            Effect::Particle { .. } => &mut self.particle_handler,
            Effect::Instruction { .. } => &mut self.instruction_handler,
        };
        let own = handler
            .as_mut()
            .map_or(EventResult::Pass, |h| h(self.player, tick, effect));
        if own == EventResult::Pass {
            crate::global_event(self.player, tick, effect);
        }
    }

    /// One game tick.
    pub fn tick(&mut self) {
        for m in &mut self.modifiers {
            m.tick();
        }
        self.modifiers.retain(|m| !m.can_remove());
        let step = self.speed * self.modifiers.iter().map(|m| m.speed()).product::<f32>();
        if let Some(f) = &mut self.fade {
            f.elapsed += 1.0;
            if let Some(c) = &mut f.from {
                c.tick = (c.tick + step).min(c.anim.length_ticks);
            }
            if f.elapsed >= f.length {
                self.fade = None;
            }
        }
        if self.state != AnimationState::Running || self.raw.is_none() || self.finished {
            return;
        }
        let Some(c) = &mut self.cursor else {
            self.wait_left -= step;
            if self.wait_left <= 0.0 {
                self.start_stage(self.stage + 1, 0.0);
            }
            return;
        };
        c.tick += step;
        let anim = c.anim.clone();
        let due: Vec<(f32, Effect)> = anim.effects[c.fired..]
            .iter()
            .take_while(|e| e.0 <= c.tick)
            .cloned()
            .collect();
        c.fired += due.len();
        let len = anim.length_ticks;
        let (tick, loop_type) = (c.tick, c.loop_type);
        if tick >= len {
            match loop_type {
                LoopType::Loop | LoopType::ReturnToTick(_) => {
                    let back = match loop_type {
                        LoopType::ReturnToTick(t) => t.clamp(0.0, len),
                        _ => 0.0,
                    };
                    let span = len - back;
                    c.tick = if span > 0.0 {
                        back + (tick - len) % span
                    } else {
                        back
                    };
                    c.fired = anim.effects.partition_point(|e| e.0 < back);
                }
                LoopType::HoldOnLastFrame => {
                    c.tick = len;
                    self.finished = true;
                }
                LoopType::PlayOnce | LoopType::Default => self.start_stage(self.stage + 1, 0.0),
            }
        }
        for (t, e) in due {
            self.fire(t, &e);
        }
    }

    /// Once per frame before `transform`: runs the state handler.
    pub fn setup_frame(&mut self, partial: f32) {
        self.partial = partial;
        if self.triggered || self.state == AnimationState::Paused {
            return;
        }
        let Some(mut handler) = self.handler.take() else {
            return;
        };
        let data = crate::animation_data(self.player, partial);
        if handler(self, &data) == PlayState::Stop && !self.triggered {
            self.raw = None;
            self.cursor = None;
        }
        self.handler = Some(handler);
    }

    /// How much of the animation shows: the file's fade-in and, playing once, its fade-out.
    fn weight(c: &Cursor, t: f32) -> f32 {
        let x = &c.anim.extras;
        let mut w = 1.0;
        if x.begin_tick > 0.0 {
            w = Ease::InOut(playeranimator::Curve::Sine).apply((t / x.begin_tick).clamp(0.0, 1.0));
        }
        if let (Some(end), LoopType::PlayOnce) = (x.end_tick, c.loop_type) {
            let stop = x.stop_tick.unwrap_or(c.anim.length_ticks);
            if t > end && stop > end {
                w *= 1.0 - ((t - end) / (stop - end)).clamp(0.0, 1.0);
            }
        }
        w
    }

    fn raw_bone(&mut self, c: &Cursor, name: &str, t: f32) -> Bone {
        if let Some(legacy) = &c.anim.legacy {
            return part_of(name).map_or_else(Bone::default, |p| legacy_bone(legacy, p, t));
        }
        let life = crate::query(self.player, "life_time").unwrap_or(0.0);
        let none = HashMap::new();
        let ctx = MolangCtx {
            anim_time: f64::from(t) / 20.0,
            life_time: life,
            vars: &none,
        };
        let mut env = Env {
            vars: &mut self.vars,
            speed: self.speed,
            player: self.player,
        };
        c.anim.bone(name, t, &ctx, &mut env)
    }

    fn chain(&mut self, i: usize, c: &Cursor, name: &str, t: f32) -> Bone {
        if i == self.modifiers.len() {
            return self.raw_bone(c, name, t);
        }
        let m = std::mem::replace(&mut self.modifiers[i], Box::new(SpeedModifier(1.0)));
        let b = m.bone(name, &mut |n| self.chain(i + 1, c, n, t));
        self.modifiers[i] = m;
        b
    }

    /// Bone `name` as posed now (after modifiers), in PAL's space. Unanimated: all `None`.
    pub fn bone(&mut self, name: &str) -> Bone {
        let Some(c) = self.cursor.clone() else {
            return Bone::default();
        };
        let t = self.frame_tick(&c);
        self.chain(0, &c, name, t)
    }

    fn frame_tick(&self, c: &Cursor) -> f32 {
        let running = self.state == AnimationState::Running && !self.finished;
        let t = c.tick
            + if running {
                self.partial * self.speed
            } else {
                0.0
            };
        if matches!(c.loop_type, LoopType::Loop) && c.anim.length_ticks > 0.0 {
            t % c.anim.length_ticks
        } else {
            t.min(c.anim.length_ticks)
        }
    }

    fn pose(&mut self, c: Option<Cursor>, part: Part, base: Transform) -> Transform {
        let Some(c) = c else { return base };
        let t = self.frame_tick(&c);
        let b = self.chain(0, &c, bone_name(part), t);
        let w = Self::weight(&c, t) * self.modifiers.iter().map(|m| m.weight()).product::<f32>();
        base.lerp(apply(part, base, b), w)
    }

    /// `part`'s pose on the vanilla `base`, for playeranimator's stack.
    pub fn transform(&mut self, part: Part, base: Transform) -> Transform {
        if self.state == AnimationState::Stopped {
            return base;
        }
        let to = self.pose(self.cursor.clone(), part, base);
        let Some(f) = &self.fade else { return to };
        let (p, ease, from) = (
            ((f.elapsed + self.partial) / f.length).clamp(0.0, 1.0),
            f.ease,
            f.from.clone(),
        );
        self.pose(from, part, base).lerp(to, ease.apply(p))
    }
}

/// Puts a controller in a playeranimator layer. Always active, so the state handler keeps running.
pub(crate) struct Proxy(pub Arc<std::sync::Mutex<PlayerAnimationController>>);

impl Proxy {
    fn lock(&self) -> std::sync::MutexGuard<'_, PlayerAnimationController> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl playeranimator::Animation for Proxy {
    fn tick(&mut self) {
        self.lock().tick();
    }
    fn is_active(&self) -> bool {
        true
    }
    fn transform(&self, part: Part, base: Transform, _td: f32) -> Transform {
        self.lock().transform(part, base)
    }
    fn setup_frame(&mut self, td: f32) {
        self.lock().setup_frame(td);
    }
    fn first_person_mode(&self) -> FirstPersonMode {
        let c = self.lock();
        if c.is_active() {
            c.first_person_mode
        } else {
            FirstPersonMode::None
        }
    }
    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        self.lock().first_person_configuration
    }
}
