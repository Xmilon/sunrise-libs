//! Bedrock / Blockbench `.animation.json`: keyframes for rotation, position and scale per bone,
//! linear, catmullrom and step interpolation, Molang values, and the three loop modes.
use crate::{
    geo::ParseError,
    molang::{Expr, MolangCtx},
};
use mod_api::serde_json::{self, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoopMode {
    #[default]
    PlayOnce,
    Loop,
    HoldOnLastFrame,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lerp {
    #[default]
    Linear,
    Catmullrom,
    Step,
}

/// A value at a time. `pre` is what a segment ending here arrives at, `post` what one starting
/// here leaves from; they differ only for a keyframe written with both.
#[derive(Clone, Debug, PartialEq)]
pub struct Keyframe {
    pub time: f64,
    pub pre: [Expr; 3],
    pub post: [Expr; 3],
    pub lerp: Lerp,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoneAnimation {
    pub rotation: Vec<Keyframe>,
    pub position: Vec<Keyframe>,
    pub scale: Vec<Keyframe>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub name: String,
    /// Seconds.
    pub length: f64,
    pub loop_mode: LoopMode,
    pub bones: BTreeMap<String, BoneAnimation>,
}

#[derive(Clone, Debug, Default)]
pub struct AnimationFile {
    pub animations: BTreeMap<String, Arc<Animation>>,
}

/// What an animation does to a bone: degrees, model pixels, and a scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoneTransform {
    pub rotation: [f32; 3],
    pub position: [f32; 3],
    pub scale: [f32; 3],
}

impl Default for BoneTransform {
    fn default() -> Self {
        Self {
            rotation: [0.0; 3],
            position: [0.0; 3],
            scale: [1.0; 3],
        }
    }
}

impl BoneTransform {
    pub fn lerp(a: &Self, b: &Self, t: f32) -> Self {
        let mix = |x: [f32; 3], y: [f32; 3]| std::array::from_fn(|i| x[i] + (y[i] - x[i]) * t);
        Self {
            rotation: mix(a.rotation, b.rotation),
            position: mix(a.position, b.position),
            scale: mix(a.scale, b.scale),
        }
    }
}

fn parse_expr(v: &Value) -> Result<Expr, String> {
    match v {
        Value::Number(n) => Ok(Expr::Num(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => Expr::parse(s),
        _ => Err("a keyframe value must be a number or a Molang string".into()),
    }
}

/// `[x, y, z]`, or one number or string for all three axes.
fn parse_vec3(v: &Value) -> Result<[Expr; 3], String> {
    match v {
        Value::Array(items) if items.len() == 3 => Ok([
            parse_expr(&items[0])?,
            parse_expr(&items[1])?,
            parse_expr(&items[2])?,
        ]),
        Value::Array(_) => Err("a keyframe vector needs 3 values".into()),
        scalar => {
            let e = parse_expr(scalar)?;
            Ok([e.clone(), e.clone(), e])
        }
    }
}

fn parse_keyframe(time: f64, v: &Value) -> Result<Keyframe, String> {
    let Value::Object(o) = v else {
        let both = parse_vec3(v)?;
        return Ok(Keyframe {
            time,
            pre: both.clone(),
            post: both,
            lerp: Lerp::Linear,
        });
    };
    let lerp = match o.get("lerp_mode").and_then(Value::as_str) {
        None | Some("linear") => Lerp::Linear,
        Some("catmullrom") => Lerp::Catmullrom,
        Some("step") => Lerp::Step,
        Some(other) => return Err(format!("unknown lerp_mode {other:?}")),
    };
    let (pre, post) = match (o.get("pre"), o.get("post")) {
        (Some(pre), Some(post)) => (parse_vec3(pre)?, parse_vec3(post)?),
        (Some(one), None) | (None, Some(one)) => (parse_vec3(one)?, parse_vec3(one)?),
        (None, None) => return Err("a keyframe object needs pre or post".into()),
    };
    Ok(Keyframe {
        time,
        pre,
        post,
        lerp,
    })
}

fn parse_channel(v: &Value) -> Result<Vec<Keyframe>, String> {
    let Value::Object(times) = v else {
        // A bare value is one keyframe at time 0.
        return Ok(vec![parse_keyframe(0.0, v)?]);
    };
    let mut frames = Vec::new();
    for (key, value) in times {
        let time: f64 = key
            .parse()
            .map_err(|_| format!("keyframe time {key:?} is not a number"))?;
        if !time.is_finite() {
            return Err(format!("keyframe time {key:?} is not finite"));
        }
        frames.push(parse_keyframe(time, value).map_err(|e| format!("keyframe {key}: {e}"))?);
    }
    frames.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(frames)
}

fn parse_animation(name: &str, v: &Value) -> Result<Animation, String> {
    let o = v.as_object().ok_or("an animation must be an object")?;
    let loop_mode = match o.get("loop") {
        None | Some(Value::Bool(false)) => LoopMode::PlayOnce,
        Some(Value::Bool(true)) => LoopMode::Loop,
        Some(Value::String(s)) if s == "hold_on_last_frame" => LoopMode::HoldOnLastFrame,
        Some(_) => return Err("loop must be true, false or \"hold_on_last_frame\"".into()),
    };
    let mut bones = BTreeMap::new();
    for (bone, channels) in o
        .get("bones")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let channels = channels
            .as_object()
            .ok_or_else(|| format!("bone {bone:?} must be an object"))?;
        let mut anim = BoneAnimation::default();
        for (key, slot) in [
            ("rotation", &mut anim.rotation),
            ("position", &mut anim.position),
            ("scale", &mut anim.scale),
        ] {
            if let Some(c) = channels.get(key) {
                *slot = parse_channel(c).map_err(|e| format!("bone {bone:?} {key}: {e}"))?;
            }
        }
        bones.insert(bone.clone(), anim);
    }
    let last = bones
        .values()
        .flat_map(|b| [&b.rotation, &b.position, &b.scale])
        .filter_map(|f| f.last())
        .fold(0.0, |m: f64, k| m.max(k.time));
    let length = match o.get("animation_length") {
        None => last,
        Some(n) => n
            .as_f64()
            .filter(|n| *n >= 0.0)
            .ok_or("animation_length must be a non-negative number")?,
    };
    Ok(Animation {
        name: name.to_owned(),
        length,
        loop_mode,
        bones,
    })
}

/// Parse one animation file. `file` names it in the error.
pub fn parse_animations(file: &str, bytes: &[u8]) -> Result<AnimationFile, ParseError> {
    let fail = |e: String| ParseError(format!("{file}: {e}"));
    let root: Value = serde_json::from_slice(bytes).map_err(|e| fail(format!("not JSON: {e}")))?;
    let list = root.get("animations").and_then(Value::as_object);
    let list = list.ok_or_else(|| fail("no animations object".into()))?;
    let mut out = AnimationFile::default();
    for (name, value) in list {
        let anim =
            parse_animation(name, value).map_err(|e| fail(format!("animation {name:?}: {e}")))?;
        out.animations.insert(name.clone(), Arc::new(anim));
    }
    Ok(out)
}

/// Where an animation is `elapsed` seconds after it started: its local time and whether it ended.
pub fn local_time(mode: LoopMode, length: f64, elapsed: f64) -> (f64, bool) {
    let elapsed = elapsed.max(0.0);
    match mode {
        LoopMode::Loop if length > 0.0 => (elapsed % length, false),
        LoopMode::Loop => (0.0, false),
        LoopMode::PlayOnce => (elapsed.min(length), elapsed >= length),
        LoopMode::HoldOnLastFrame => (elapsed.min(length), false),
    }
}

fn eval3(e: &[Expr; 3], ctx: &MolangCtx) -> [f64; 3] {
    [e[0].eval(ctx), e[1].eval(ctx), e[2].eval(ctx)]
}

fn catmull_rom(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * (2.0 * p1
        + (p2 - p0) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3)
}

/// The value of a channel at `t` seconds. Before the first keyframe and after the last it holds
/// that keyframe. A segment steps when it starts on a step keyframe, curves when either end is
/// catmullrom (the neighbours beyond the ends repeat the end), and is linear otherwise.
pub fn sample_channel(frames: &[Keyframe], t: f64, ctx: &MolangCtx) -> Option<[f64; 3]> {
    let (first, last) = (frames.first()?, frames.last()?);
    if t <= first.time {
        return Some(eval3(&first.post, ctx));
    }
    if t >= last.time {
        return Some(eval3(&last.pre, ctx));
    }
    let i = frames.iter().rposition(|k| k.time <= t)?;
    let (a, b) = (&frames[i], &frames[i + 1]);
    let (va, vb) = (eval3(&a.post, ctx), eval3(&b.pre, ctx));
    let alpha = (t - a.time) / (b.time - a.time);
    Some(match (a.lerp, b.lerp) {
        (Lerp::Step, _) => va,
        (Lerp::Catmullrom, _) | (_, Lerp::Catmullrom) => {
            let before = if i > 0 {
                eval3(&frames[i - 1].post, ctx)
            } else {
                va
            };
            let after = frames.get(i + 2).map_or(vb, |k| eval3(&k.pre, ctx));
            std::array::from_fn(|n| catmull_rom(before[n], va[n], vb[n], after[n], alpha))
        }
        _ => std::array::from_fn(|n| va[n] + (vb[n] - va[n]) * alpha),
    })
}

impl Animation {
    /// Every animated bone's transform `t` seconds into the animation (already loop-wrapped, see
    /// [`local_time`]). `life_time` is seconds the object has lived; `vars` are `variable.*`.
    pub fn sample(
        &self,
        t: f64,
        life_time: f64,
        vars: &HashMap<String, f64>,
    ) -> HashMap<String, BoneTransform> {
        let ctx = MolangCtx {
            anim_time: t,
            life_time,
            vars,
        };
        let mut out = HashMap::new();
        for (bone, anim) in &self.bones {
            let mut tr = BoneTransform::default();
            let apply = |frames: &[Keyframe], slot: &mut [f32; 3]| {
                if let Some(v) = sample_channel(frames, t, &ctx) {
                    *slot = v.map(|n| n as f32);
                }
            };
            apply(&anim.rotation, &mut tr.rotation);
            apply(&anim.position, &mut tr.position);
            apply(&anim.scale, &mut tr.scale);
            out.insert(bone.clone(), tr);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(lerp: &[(f64, f64, Lerp)]) -> Vec<Keyframe> {
        lerp.iter()
            .map(|&(time, v, lerp)| {
                let e = [Expr::Num(v), Expr::Num(0.0), Expr::Num(0.0)];
                Keyframe {
                    time,
                    pre: e.clone(),
                    post: e,
                    lerp,
                }
            })
            .collect()
    }

    fn at(frames: &[Keyframe], t: f64) -> f64 {
        let vars = HashMap::new();
        let ctx = MolangCtx {
            anim_time: t,
            life_time: 0.0,
            vars: &vars,
        };
        sample_channel(frames, t, &ctx).unwrap()[0]
    }

    #[test]
    fn linear_interpolates_and_holds_the_ends() {
        let f = frames(&[(0.0, 0.0, Lerp::Linear), (1.0, 10.0, Lerp::Linear)]);
        assert_eq!(at(&f, 0.25), 2.5);
        assert_eq!(at(&f, -1.0), 0.0);
        assert_eq!(at(&f, 5.0), 10.0);
    }

    #[test]
    fn step_holds_the_earlier_keyframe() {
        let f = frames(&[(0.0, 1.0, Lerp::Step), (1.0, 9.0, Lerp::Linear)]);
        assert_eq!(at(&f, 0.99), 1.0);
        assert_eq!(at(&f, 1.0), 9.0);
    }

    #[test]
    fn catmullrom_passes_through_keys_and_curves_between() {
        let c = Lerp::Catmullrom;
        let f = frames(&[(0.0, 0.0, c), (1.0, 10.0, c), (2.0, 10.0, c), (3.0, 0.0, c)]);
        assert!((at(&f, 1.0) - 10.0).abs() < 1e-9);
        assert!((at(&f, 2.0) - 10.0).abs() < 1e-9);
        // Between two equal keys flanked by lower ones the curve bulges above them.
        assert!(at(&f, 1.5) > 10.0);
        // On the first segment it differs from the straight line (2.5 at a quarter).
        assert!((at(&f, 0.25) - 2.5).abs() > 0.1);
    }

    #[test]
    fn loop_modes() {
        assert_eq!(local_time(LoopMode::PlayOnce, 2.0, 1.0), (1.0, false));
        assert_eq!(local_time(LoopMode::PlayOnce, 2.0, 3.0), (2.0, true));
        assert_eq!(local_time(LoopMode::Loop, 2.0, 5.0), (1.0, false));
        assert_eq!(local_time(LoopMode::Loop, 0.0, 5.0), (0.0, false));
        assert_eq!(
            local_time(LoopMode::HoldOnLastFrame, 2.0, 9.0),
            (2.0, false)
        );
    }

    const ANIM: &str = r#"{
      "format_version": "1.8.0",
      "animations": {
        "animation.gecko.walk": {
          "loop": true, "animation_length": 2.0,
          "bones": {
            "head": {
              "rotation": {"0.0": [0, 0, 0], "1.0": {"post": [10, "math.sin(query.anim_time * 90) * 5", 0], "lerp_mode": "catmullrom"}},
              "position": [0, "variable.bob", 0],
              "scale": 2
            }
          }
        },
        "animation.gecko.pose": {"loop": "hold_on_last_frame", "bones": {"tail": {"rotation": {"0.5": [1,2,3]}}}},
        "animation.gecko.once": {}
      }
    }"#;

    #[test]
    fn parses_animation_files() {
        let file = parse_animations("ns:gecko", ANIM.as_bytes()).unwrap();
        let walk = &file.animations["animation.gecko.walk"];
        assert_eq!((walk.loop_mode, walk.length), (LoopMode::Loop, 2.0));
        let head = &walk.bones["head"];
        assert_eq!(head.rotation.len(), 2);
        assert_eq!(head.rotation[1].lerp, Lerp::Catmullrom);
        assert_eq!(head.scale[0].post[2], Expr::Num(2.0));
        let pose = &file.animations["animation.gecko.pose"];
        assert_eq!(pose.loop_mode, LoopMode::HoldOnLastFrame);
        assert_eq!(pose.length, 0.5); // from the last keyframe
        assert_eq!(
            file.animations["animation.gecko.once"].loop_mode,
            LoopMode::PlayOnce
        );
    }

    #[test]
    fn sampling_evaluates_molang() {
        let file = parse_animations("ns:gecko", ANIM.as_bytes()).unwrap();
        let walk = &file.animations["animation.gecko.walk"];
        let vars = HashMap::from([("bob".to_string(), 3.0)]);
        let t = walk.sample(1.0, 0.0, &vars)["head"];
        assert_eq!(t.rotation, [10.0, 5.0, 0.0]);
        assert_eq!(t.position, [0.0, 3.0, 0.0]);
        assert_eq!(t.scale, [2.0; 3]);
    }

    #[test]
    fn malformed_files_are_refused_by_name() {
        let cases = [
            "{",
            "[]",
            r#"{"animations": 5}"#,
            r#"{"animations": {"a": {"loop": "sideways"}}}"#,
            r#"{"animations": {"a": {"bones": {"b": {"rotation": {"x": [0,0,0]}}}}}}"#,
            r#"{"animations": {"a": {"bones": {"b": {"rotation": [1, 2]}}}}}"#,
            r#"{"animations": {"a": {"bones": {"b": {"rotation": {"0": {"post": [0,0,0], "lerp_mode": "bounce"}}}}}}}"#,
            r#"{"animations": {"a": {"bones": {"b": {"rotation": ["query.nope", 0, 0]}}}}}"#,
            r#"{"animations": {"a": {"animation_length": -1}}}"#,
        ];
        for src in cases {
            let err = parse_animations("ns:bad", src.as_bytes()).expect_err(src);
            assert!(err.to_string().starts_with("ns:bad: "), "{err}");
        }
    }
}
