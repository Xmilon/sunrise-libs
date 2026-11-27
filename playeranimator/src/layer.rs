//! Animations, modifiers, layers and the per-player stack.
use crate::ease::Ease;
use crate::keyframe::{Axis, KeyframeAnimation, Part, Transform};
use std::sync::Arc;

/// What the first-person view does while an animation plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FirstPersonMode {
    /// Vanilla first person, untouched.
    #[default]
    None,
    /// Wants the animated third-person model drawn in first person. The API cannot draw it, so
    /// the vanilla hands are hidden instead.
    ThirdPersonModel,
    /// Vanilla hands, each shown or hidden by `FirstPersonConfiguration`.
    VanillaHands,
    /// No hands and no held items.
    Disabled,
}

/// Which vanilla first-person arms and items `FirstPersonMode::VanillaHands` keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstPersonConfiguration {
    pub show_right_arm: bool,
    pub show_left_arm: bool,
    pub show_right_item: bool,
    pub show_left_item: bool,
}

impl Default for FirstPersonConfiguration {
    fn default() -> Self {
        Self {
            show_right_arm: true,
            show_left_arm: true,
            show_right_item: true,
            show_left_item: true,
        }
    }
}

/// Something that poses a player.
pub trait Animation: Send {
    /// Advances one game tick.
    fn tick(&mut self);
    fn is_active(&self) -> bool;
    /// The part's pose: `base` with the axes this animation drives replaced. `tick_delta` is the
    /// fraction of the current tick, 0 to 1.
    fn transform(&self, part: Part, base: Transform, tick_delta: f32) -> Transform;
    /// Called once per frame before `transform`.
    fn setup_frame(&mut self, _tick_delta: f32) {}
    fn first_person_mode(&self) -> FirstPersonMode {
        FirstPersonMode::None
    }
    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        FirstPersonConfiguration::default()
    }
}

/// Plays one `KeyframeAnimation`, looping at `return_tick` when it is infinite.
pub struct KeyframeAnimationPlayer {
    animation: Arc<KeyframeAnimation>,
    tick: i32,
    pub first_person_mode: FirstPersonMode,
    pub first_person_configuration: FirstPersonConfiguration,
}

impl KeyframeAnimationPlayer {
    pub fn new(animation: Arc<KeyframeAnimation>) -> Self {
        Self {
            tick: animation.begin_tick,
            animation,
            first_person_mode: FirstPersonMode::None,
            first_person_configuration: FirstPersonConfiguration::default(),
        }
    }

    pub fn current_tick(&self) -> i32 {
        self.tick
    }
}

impl Animation for KeyframeAnimationPlayer {
    fn tick(&mut self) {
        self.tick += 1;
        if self.animation.is_infinite && self.tick >= self.animation.end_tick {
            self.tick = self.animation.return_tick;
        }
    }

    fn is_active(&self) -> bool {
        self.animation.is_infinite || self.tick < self.animation.stop_tick
    }

    fn transform(&self, part: Part, mut base: Transform, tick_delta: f32) -> Transform {
        let t = self.tick as f32 + tick_delta;
        for axis in Axis::ALL {
            if let Some(v) = self.animation.value_at(part, axis, t) {
                base.set(axis, v);
            }
        }
        base
    }

    fn first_person_mode(&self) -> FirstPersonMode {
        self.first_person_mode
    }

    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        self.first_person_configuration
    }
}

/// Wraps an animation; a layer applies its modifiers to each animation it is given.
pub trait Modifier: Send + Sync {
    fn wrap(&self, inner: Box<dyn Animation>) -> Box<dyn Animation>;
}

/// Plays the wrapped animation at this multiple of normal speed.
pub struct SpeedModifier(pub f32);

struct Speed {
    speed: f32,
    carry: f32,
    inner: Box<dyn Animation>,
}

impl Modifier for SpeedModifier {
    fn wrap(&self, inner: Box<dyn Animation>) -> Box<dyn Animation> {
        // The clamp bounds the work per tick.
        Box::new(Speed {
            speed: self.0.clamp(0.0, 64.0),
            carry: 0.0,
            inner,
        })
    }
}

impl Animation for Speed {
    fn tick(&mut self) {
        self.carry += self.speed;
        while self.carry >= 1.0 {
            self.inner.tick();
            self.carry -= 1.0;
        }
    }
    fn is_active(&self) -> bool {
        self.inner.is_active()
    }
    fn transform(&self, part: Part, base: Transform, td: f32) -> Transform {
        self.inner
            .transform(part, base, self.carry + td * self.speed)
    }
    fn setup_frame(&mut self, td: f32) {
        self.inner.setup_frame(self.carry + td * self.speed);
    }
    fn first_person_mode(&self) -> FirstPersonMode {
        self.inner.first_person_mode()
    }
    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        self.inner.first_person_configuration()
    }
}

/// Plays the wrapped animation flipped left to right.
pub struct MirrorModifier;

struct Mirror(Box<dyn Animation>);

impl Modifier for MirrorModifier {
    fn wrap(&self, inner: Box<dyn Animation>) -> Box<dyn Animation> {
        Box::new(Mirror(inner))
    }
}

impl Animation for Mirror {
    fn tick(&mut self) {
        self.0.tick();
    }
    fn is_active(&self) -> bool {
        self.0.is_active()
    }
    fn transform(&self, part: Part, base: Transform, td: f32) -> Transform {
        self.0
            .transform(part.mirrored(), base.mirrored(), td)
            .mirrored()
    }
    fn setup_frame(&mut self, td: f32) {
        self.0.setup_frame(td);
    }
    fn first_person_mode(&self) -> FirstPersonMode {
        self.0.first_person_mode()
    }
    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        let c = self.0.first_person_configuration();
        FirstPersonConfiguration {
            show_right_arm: c.show_left_arm,
            show_left_arm: c.show_right_arm,
            show_right_item: c.show_left_item,
            show_left_item: c.show_right_item,
        }
    }
}

/// Cross-fades from the animation a layer was playing to its replacement.
pub struct FadeModifier {
    pub length_ticks: u32,
    pub ease: Ease,
}

struct Fade {
    from: Option<Box<dyn Animation>>,
    to: Box<dyn Animation>,
    length: f32,
    ease: Ease,
    elapsed: u32,
}

impl FadeModifier {
    fn blend(&self, from: Box<dyn Animation>, to: Box<dyn Animation>) -> Box<dyn Animation> {
        if self.length_ticks == 0 {
            return to;
        }
        Box::new(Fade {
            from: Some(from),
            to,
            length: self.length_ticks as f32,
            ease: self.ease,
            elapsed: 0,
        })
    }
}

impl Animation for Fade {
    fn tick(&mut self) {
        self.to.tick();
        if let Some(from) = &mut self.from {
            from.tick();
            self.elapsed += 1;
            if self.elapsed as f32 >= self.length {
                self.from = None;
            }
        }
    }
    fn is_active(&self) -> bool {
        self.from.is_some() || self.to.is_active()
    }
    fn transform(&self, part: Part, base: Transform, td: f32) -> Transform {
        let to = self.to.transform(part, base, td);
        let Some(from) = &self.from else { return to };
        let p = ((self.elapsed as f32 + td) / self.length).clamp(0.0, 1.0);
        from.transform(part, base, td).lerp(to, self.ease.apply(p))
    }
    fn setup_frame(&mut self, td: f32) {
        self.to.setup_frame(td);
        if let Some(from) = &mut self.from {
            from.setup_frame(td);
        }
    }
    fn first_person_mode(&self) -> FirstPersonMode {
        self.to.first_person_mode()
    }
    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        self.to.first_person_configuration()
    }
}

/// Holds at most one animation, wrapped in the layer's modifiers, and drops it once it ends.
#[derive(Default)]
pub struct ModifierLayer {
    animation: Option<Box<dyn Animation>>,
    modifiers: Vec<Box<dyn Modifier>>,
}

impl ModifierLayer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies to animations set from now on, first added innermost.
    pub fn add_modifier(&mut self, modifier: impl Modifier + 'static) {
        self.modifiers.push(Box::new(modifier));
    }

    fn wrapped(&self, animation: Box<dyn Animation>) -> Box<dyn Animation> {
        self.modifiers.iter().fold(animation, |a, m| m.wrap(a))
    }

    pub fn set_animation(&mut self, animation: Option<Box<dyn Animation>>) {
        self.animation = animation.map(|a| self.wrapped(a));
    }

    /// Replaces the animation, easing from the old one when there is one still playing.
    pub fn replace_with_fade(&mut self, fade: FadeModifier, animation: Box<dyn Animation>) {
        let new = self.wrapped(animation);
        self.animation = Some(match self.animation.take() {
            Some(old) if old.is_active() => fade.blend(old, new),
            _ => new,
        });
    }
}

impl Animation for ModifierLayer {
    fn tick(&mut self) {
        if let Some(a) = &mut self.animation {
            a.tick();
            if !a.is_active() {
                self.animation = None;
            }
        }
    }
    fn is_active(&self) -> bool {
        self.animation.as_ref().is_some_and(|a| a.is_active())
    }
    fn transform(&self, part: Part, base: Transform, td: f32) -> Transform {
        self.animation
            .as_ref()
            .map_or(base, |a| a.transform(part, base, td))
    }
    fn setup_frame(&mut self, td: f32) {
        if let Some(a) = &mut self.animation {
            a.setup_frame(td);
        }
    }
    fn first_person_mode(&self) -> FirstPersonMode {
        self.animation
            .as_ref()
            .map_or_else(Default::default, |a| a.first_person_mode())
    }
    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        self.animation
            .as_ref()
            .map_or_else(Default::default, |a| a.first_person_configuration())
    }
}

/// A player's layers by priority. Lower layers pose first; a higher one replaces the axes it
/// drives, so it wins wherever it is enabled.
#[derive(Default)]
pub struct AnimationStack {
    layers: Vec<(String, i32, ModifierLayer)>,
}

impl AnimationStack {
    /// Adds a layer; among equal priorities the later one is higher. A repeated `id` is ignored.
    pub fn add_layer(&mut self, id: &str, priority: i32, layer: ModifierLayer) {
        if self.layers.iter().any(|(i, ..)| i == id) {
            return;
        }
        let at = self.layers.partition_point(|(_, p, _)| *p <= priority);
        self.layers.insert(at, (id.into(), priority, layer));
    }

    pub fn layer(&mut self, id: &str) -> Option<&mut ModifierLayer> {
        self.layers
            .iter_mut()
            .find(|(i, ..)| i == id)
            .map(|(.., l)| l)
    }

    fn top_active(&self) -> Option<&ModifierLayer> {
        self.layers
            .iter()
            .rev()
            .map(|(.., l)| l)
            .find(|l| l.is_active())
    }
}

impl Animation for AnimationStack {
    fn tick(&mut self) {
        self.layers.iter_mut().for_each(|(.., l)| l.tick());
    }
    fn is_active(&self) -> bool {
        self.layers.iter().any(|(.., l)| l.is_active())
    }
    fn transform(&self, part: Part, base: Transform, td: f32) -> Transform {
        self.layers
            .iter()
            .fold(base, |b, (.., l)| l.transform(part, b, td))
    }
    fn setup_frame(&mut self, td: f32) {
        self.layers.iter_mut().for_each(|(.., l)| l.setup_frame(td));
    }
    /// The highest active layer's.
    fn first_person_mode(&self) -> FirstPersonMode {
        self.top_active()
            .map_or_else(Default::default, |l| l.first_person_mode())
    }
    fn first_person_configuration(&self) -> FirstPersonConfiguration {
        self.top_active()
            .map_or_else(Default::default, |l| l.first_person_configuration())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyframe::Keyframe;

    /// An animation with the given keyframes on RightArm pitch and yaw.
    fn anim(
        pitch: &[(i32, f32)],
        yaw: &[(i32, f32)],
        end: i32,
        looping: bool,
        ret: i32,
    ) -> Arc<KeyframeAnimation> {
        let mut a = KeyframeAnimation {
            end_tick: end,
            stop_tick: end,
            is_infinite: looping,
            return_tick: ret,
            ..Default::default()
        };
        for (axis, keys) in [(Axis::Pitch, pitch), (Axis::Yaw, yaw)] {
            a.tracks[Part::RightArm as usize][axis as usize] = keys
                .iter()
                .map(|&(tick, value)| Keyframe {
                    tick,
                    value,
                    ease: Ease::Linear,
                })
                .collect();
        }
        Arc::new(a)
    }

    fn pitch(a: &dyn Animation, td: f32) -> f32 {
        a.transform(Part::RightArm, Transform::default(), td).pitch
    }

    #[test]
    fn player_hits_keyframes_and_interpolates() {
        let mut p = KeyframeAnimationPlayer::new(anim(&[(0, 0.0), (10, 10.0)], &[], 10, false, 0));
        assert_eq!(pitch(&p, 0.0), 0.0);
        assert_eq!(pitch(&p, 0.5), 0.5);
        for _ in 0..4 {
            p.tick();
        }
        assert!((pitch(&p, 0.5) - 4.5).abs() < 1e-5);
        for _ in 0..6 {
            p.tick();
        }
        assert_eq!(pitch(&p, 0.0), 10.0);
        assert!(!p.is_active(), "stops at stop_tick");
        // Axes without keyframes keep the base.
        assert_eq!(
            p.transform(
                Part::Head,
                Transform {
                    yaw: 3.0,
                    ..Default::default()
                },
                0.0
            )
            .yaw,
            3.0
        );
    }

    #[test]
    fn loop_wraps_at_return_tick() {
        let mut p = KeyframeAnimationPlayer::new(anim(&[(0, 0.0), (8, 8.0)], &[], 8, true, 2));
        for _ in 0..7 {
            p.tick();
        }
        assert_eq!(p.current_tick(), 7);
        p.tick();
        assert_eq!(p.current_tick(), 2);
        assert!(p.is_active());
    }

    fn layer_with(a: Arc<KeyframeAnimation>) -> ModifierLayer {
        let mut l = ModifierLayer::new();
        l.set_animation(Some(Box::new(KeyframeAnimationPlayer::new(a))));
        l
    }

    #[test]
    fn stack_priority_and_enabled_masks() {
        let mut s = AnimationStack::default();
        // Added high first: priority, not insertion order, decides.
        s.add_layer("high", 10, layer_with(anim(&[(0, 5.0)], &[], 100, true, 0)));
        s.add_layer(
            "low",
            1,
            layer_with(anim(&[(0, 1.0)], &[(0, 2.0)], 100, true, 0)),
        );
        let t = s.transform(Part::RightArm, Transform::default(), 0.0);
        assert_eq!(
            (t.pitch, t.yaw),
            (5.0, 2.0),
            "high wins pitch, low keeps the yaw high leaves alone"
        );
        s.layer("high").unwrap().set_animation(None);
        assert_eq!(
            s.transform(Part::RightArm, Transform::default(), 0.0).pitch,
            1.0
        );
        assert!(s.is_active());
        s.layer("low").unwrap().set_animation(None);
        assert!(!s.is_active());
    }

    #[test]
    fn mirror_swaps_sides_and_negates() {
        let mut l = ModifierLayer::new();
        l.add_modifier(MirrorModifier);
        l.set_animation(Some(Box::new(KeyframeAnimationPlayer::new(anim(
            &[(0, 1.0)],
            &[(0, 2.0)],
            10,
            true,
            0,
        )))));
        let left = l.transform(Part::LeftArm, Transform::default(), 0.0);
        assert_eq!((left.pitch, left.yaw), (1.0, -2.0));
        assert_eq!(
            l.transform(Part::RightArm, Transform::default(), 0.0),
            Transform::default()
        );
    }

    #[test]
    fn speed_doubles_the_pace() {
        let mut l = ModifierLayer::new();
        l.add_modifier(SpeedModifier(2.0));
        l.set_animation(Some(Box::new(KeyframeAnimationPlayer::new(anim(
            &[(0, 0.0), (10, 10.0)],
            &[],
            10,
            false,
            0,
        )))));
        l.tick();
        assert!((pitch(&l, 0.5) - 3.0).abs() < 1e-5);
    }

    #[test]
    fn fade_is_halfway_at_half_the_length() {
        let mut l = layer_with(anim(&[(0, 0.0)], &[], 100, true, 0));
        l.replace_with_fade(
            FadeModifier {
                length_ticks: 4,
                ease: Ease::Linear,
            },
            Box::new(KeyframeAnimationPlayer::new(anim(
                &[(0, 10.0)],
                &[],
                100,
                true,
                0,
            ))),
        );
        assert_eq!(pitch(&l, 0.0), 0.0);
        l.tick();
        l.tick();
        assert!((pitch(&l, 0.0) - 5.0).abs() < 1e-5);
        l.tick();
        l.tick();
        assert_eq!(pitch(&l, 0.0), 10.0);
    }
}
