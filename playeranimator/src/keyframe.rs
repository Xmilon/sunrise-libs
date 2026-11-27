//! Keyframe data and the Emotecraft JSON loader.
use crate::ease::Ease;
use serde_json::Value;

/// A body part an animation can move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Head,
    /// The whole model.
    Body,
    Torso,
    RightArm,
    LeftArm,
    RightLeg,
    LeftLeg,
    RightItem,
    LeftItem,
}

impl Part {
    /// Every part, in the order of `as usize`.
    pub const ALL: [Part; 9] = [
        Part::Head,
        Part::Body,
        Part::Torso,
        Part::RightArm,
        Part::LeftArm,
        Part::RightLeg,
        Part::LeftLeg,
        Part::RightItem,
        Part::LeftItem,
    ];

    /// The part's key in an Emotecraft move.
    pub fn key(self) -> &'static str {
        match self {
            Part::Head => "head",
            Part::Body => "body",
            Part::Torso => "torso",
            Part::RightArm => "rightArm",
            Part::LeftArm => "leftArm",
            Part::RightLeg => "rightLeg",
            Part::LeftLeg => "leftLeg",
            Part::RightItem => "rightItem",
            Part::LeftItem => "leftItem",
        }
    }

    /// The part on the other side; centre parts map to themselves.
    pub fn mirrored(self) -> Part {
        match self {
            Part::RightArm => Part::LeftArm,
            Part::LeftArm => Part::RightArm,
            Part::RightLeg => Part::LeftLeg,
            Part::LeftLeg => Part::RightLeg,
            Part::RightItem => Part::LeftItem,
            Part::LeftItem => Part::RightItem,
            p => p,
        }
    }
}

/// One animated value of a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
    Z,
    Pitch,
    Yaw,
    Roll,
    Bend,
    BendDirection,
}

impl Axis {
    /// Every axis, in the order of `as usize`.
    pub const ALL: [Axis; 8] = [
        Axis::X,
        Axis::Y,
        Axis::Z,
        Axis::Pitch,
        Axis::Yaw,
        Axis::Roll,
        Axis::Bend,
        Axis::BendDirection,
    ];

    fn key(self) -> &'static str {
        ["x", "y", "z", "pitch", "yaw", "roll", "bend", "axis"][self as usize]
    }
}

/// A part's pose. Positions are offsets from the vanilla position in model pixels, rotations are
/// absolute radians. `bend` and `bend_direction` are kept as data; the model cannot draw them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transform {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub pitch: f32,
    pub yaw: f32,
    pub roll: f32,
    pub bend: f32,
    pub bend_direction: f32,
}

impl Transform {
    /// The values in `Axis` order.
    pub fn array(self) -> [f32; 8] {
        [
            self.x,
            self.y,
            self.z,
            self.pitch,
            self.yaw,
            self.roll,
            self.bend,
            self.bend_direction,
        ]
    }

    pub fn from_array([x, y, z, pitch, yaw, roll, bend, bend_direction]: [f32; 8]) -> Self {
        Self {
            x,
            y,
            z,
            pitch,
            yaw,
            roll,
            bend,
            bend_direction,
        }
    }

    pub fn get(self, axis: Axis) -> f32 {
        self.array()[axis as usize]
    }

    pub fn set(&mut self, axis: Axis, value: f32) {
        let mut a = self.array();
        a[axis as usize] = value;
        *self = Self::from_array(a);
    }

    pub fn lerp(self, to: Transform, p: f32) -> Transform {
        let (a, b) = (self.array(), to.array());
        Self::from_array(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * p))
    }

    /// Left/right flip: negates x, yaw and roll.
    pub fn mirrored(mut self) -> Transform {
        (self.x, self.yaw, self.roll) = (-self.x, -self.yaw, -self.roll);
        self
    }
}

/// A value at a tick, reached from the previous keyframe with this keyframe's `ease`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    pub tick: i32,
    pub value: f32,
    pub ease: Ease,
}

/// A parsed keyframe animation.
#[derive(Clone, Debug, Default)]
pub struct KeyframeAnimation {
    pub name: String,
    pub description: String,
    pub begin_tick: i32,
    pub end_tick: i32,
    /// The tick the animation is over; after `end_tick` the last pose is held until here.
    pub stop_tick: i32,
    pub is_infinite: bool,
    /// Where a looping animation jumps back to at `end_tick`.
    pub return_tick: i32,
    /// Keyframes sorted by tick, `tracks[part as usize][axis as usize]`. An axis with no keyframes
    /// is not enabled: the animation leaves it alone.
    pub tracks: [[Vec<Keyframe>; 8]; 9],
}

impl KeyframeAnimation {
    pub fn keyframes(&self, part: Part, axis: Axis) -> &[Keyframe] {
        &self.tracks[part as usize][axis as usize]
    }

    pub fn enabled(&self, part: Part, axis: Axis) -> bool {
        !self.keyframes(part, axis).is_empty()
    }

    /// The axis' value at tick `t` (fractional), `None` if the axis is not enabled. Before the
    /// first keyframe and after the last the value is held.
    pub fn value_at(&self, part: Part, axis: Axis, t: f32) -> Option<f32> {
        let keys = self.keyframes(part, axis);
        let Some(i) = keys.iter().position(|k| k.tick as f32 > t) else {
            return keys.last().map(|k| k.value);
        };
        if i == 0 {
            return Some(keys[0].value);
        }
        let (a, b) = (keys[i - 1], keys[i]);
        let p = (t - a.tick as f32) / (b.tick - a.tick) as f32;
        Some(a.value + (b.value - a.value) * b.ease.apply(p))
    }

    /// Parses an Emotecraft JSON file (`version` 1 to 3). `file` names it in the error. Angles
    /// are radians unless the file says `"degrees": true`; a move's `turn` is ignored.
    pub fn from_json(file: &str, text: &str) -> Result<Self, String> {
        parse(file, text).map_err(|e| format!("{file}: {e}"))
    }
}

fn parse(file: &str, text: &str) -> Result<KeyframeAnimation, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if let Some(v) = root.get("version") {
        if !matches!(v.as_i64(), Some(1..=3)) {
            return Err(format!("unsupported version {v}"));
        }
    }
    let emote = root
        .get("emote")
        .and_then(Value::as_object)
        .ok_or("missing \"emote\" object")?;
    let tick = |v: &Value| {
        v.as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .filter(|n| *n >= 0)
    };
    let int = |key: &str, default: i32| match emote.get(key) {
        None => Ok(default),
        Some(v) => tick(v).ok_or_else(|| format!("\"{key}\" must be a non-negative integer")),
    };
    let degrees = emote
        .get("degrees")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let moves = emote
        .get("moves")
        .and_then(Value::as_array)
        .ok_or("missing \"moves\" array")?;

    let mut anim = KeyframeAnimation {
        name: root
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(file)
            .into(),
        description: root
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        ..Default::default()
    };
    for (i, m) in moves.iter().enumerate() {
        let at = m
            .get("tick")
            .and_then(tick)
            .ok_or(format!("move {i}: bad \"tick\""))?;
        let ease = match m.get("easing") {
            None => Ease::Linear,
            Some(v) => v
                .as_str()
                .and_then(Ease::parse)
                .ok_or(format!("move {i}: unknown easing {v}"))?,
        };
        for part in Part::ALL {
            let Some(obj) = m.get(part.key()) else {
                continue;
            };
            let obj = obj
                .as_object()
                .ok_or(format!("move {i}: \"{}\" must be an object", part.key()))?;
            for axis in Axis::ALL {
                let Some(v) = obj.get(axis.key()) else {
                    continue;
                };
                let n = v.as_f64().filter(|n| n.is_finite()).ok_or(format!(
                    "move {i}: {}.{} must be a number",
                    part.key(),
                    axis.key()
                ))? as f32;
                let angle = axis as usize >= Axis::Pitch as usize;
                let value = if degrees && angle { n.to_radians() } else { n };
                anim.tracks[part as usize][axis as usize].push(Keyframe {
                    tick: at,
                    value,
                    ease,
                });
            }
        }
        anim.end_tick = anim.end_tick.max(at);
    }
    anim.tracks
        .iter_mut()
        .flatten()
        .for_each(|k| k.sort_by_key(|k| k.tick));
    anim.begin_tick = int("beginTick", 0)?;
    anim.end_tick = int("endTick", anim.end_tick)?;
    if anim.end_tick < anim.begin_tick {
        return Err("\"endTick\" is before \"beginTick\"".into());
    }
    anim.stop_tick = int("stopTick", anim.end_tick)?.max(anim.end_tick);
    anim.is_infinite = emote
        .get("isLoop")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    anim.return_tick = int("returnTick", anim.begin_tick)?;
    if anim.return_tick > anim.end_tick {
        return Err("\"returnTick\" is after \"endTick\"".into());
    }
    Ok(anim)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V3: &str = r#"{
        "version": 3, "name": "wave", "description": "hi",
        "emote": { "beginTick": 0, "endTick": 20, "stopTick": 25, "isLoop": false, "returnTick": 0,
          "degrees": true,
          "moves": [
            { "tick": 0, "easing": "LINEAR", "rightArm": { "pitch": 0, "x": 1 } },
            { "tick": 10, "easing": "EASEINOUTQUAD", "rightArm": { "pitch": 90, "bend": 45 }, "head": { "yaw": 10 } },
            { "tick": 20, "rightArm": { "pitch": 0 } }
          ] } }"#;

    #[test]
    fn loads_a_v3_file() {
        let a = KeyframeAnimation::from_json("pa:wave", V3).unwrap();
        assert_eq!((a.name.as_str(), a.description.as_str()), ("wave", "hi"));
        assert_eq!(
            (a.begin_tick, a.end_tick, a.stop_tick, a.is_infinite),
            (0, 20, 25, false)
        );
        assert_eq!(a.keyframes(Part::RightArm, Axis::Pitch).len(), 3);
        let k = a.keyframes(Part::RightArm, Axis::Pitch)[1];
        assert_eq!(
            (k.tick, k.ease),
            (10, Ease::parse("easeInOutQuad").unwrap())
        );
        assert!(
            (k.value - std::f32::consts::FRAC_PI_2).abs() < 1e-6,
            "degrees become radians"
        );
        assert!(a.enabled(Part::Head, Axis::Yaw) && !a.enabled(Part::Head, Axis::Pitch));
        assert!(a.enabled(Part::RightArm, Axis::Bend));
    }

    #[test]
    fn loads_a_looping_file() {
        let a = KeyframeAnimation::from_json(
            "pa:spin",
            r#"{"emote":{"endTick":8,"isLoop":true,"returnTick":4,"moves":[{"tick":8,"torso":{"yaw":1.5}}]}}"#,
        )
        .unwrap();
        assert_eq!(
            (a.is_infinite, a.return_tick, a.end_tick, a.stop_tick),
            (true, 4, 8, 8)
        );
        assert_eq!(a.name, "pa:spin");
    }

    #[test]
    fn refuses_malformed_files_naming_the_file() {
        for bad in [
            "not json",
            "{}",
            r#"{"version":9,"emote":{"moves":[]}}"#,
            r#"{"emote":{"moves":[{"tick":-1}]}}"#,
            r#"{"emote":{"moves":[{"tick":1,"easing":"wobble"}]}}"#,
            r#"{"emote":{"moves":[{"tick":1,"head":{"x":"a"}}]}}"#,
            r#"{"emote":{"endTick":2,"returnTick":5,"moves":[]}}"#,
        ] {
            let e = KeyframeAnimation::from_json("pa:broken", bad).unwrap_err();
            assert!(e.starts_with("pa:broken: "), "{e}");
        }
    }
}
