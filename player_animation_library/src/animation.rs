//! PAL's animation files: `assets/<ns>/player_animations/*.json`, either Blockbench / GeckoLib
//! (`"animations"`, read here; Molang by geckolib's evaluator) or legacy Emotecraft (`"emote"`, parsed by
//! playeranimator), plus PAL's extras, easing, bend, pivot bones and effect keyframes.
use geckolib::{Expr, MolangCtx, MolangEnv};
use mod_api::serde_json::{self, Map, Value};
use playeranimator::{Ease, KeyframeAnimation};
use std::collections::BTreeMap;
use std::sync::Arc;

/// How an animation goes on once it reaches its end.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LoopType {
    /// The animation file's own loop setting.
    #[default]
    Default,
    PlayOnce,
    Loop,
    HoldOnLastFrame,
    /// Loops back to this tick.
    ReturnToTick(f32),
}

/// How a keyframe reaches the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Lerp {
    #[default]
    Linear,
    CatmullRom,
    Step,
}

/// A keyframe: `pre` is the value arriving at `time`, `post` the value leaving it (the same unless
/// the file gives both). `easing` shapes the segment that ends at this keyframe.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub time: f64,
    pub pre: [Expr; 3],
    pub post: [Expr; 3],
    pub lerp: Lerp,
    pub easing: Option<Ease>,
}

/// One keyframe channel, sorted by time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub frames: Vec<Frame>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoneChannels {
    pub rotation: Channel,
    pub position: Channel,
    pub scale: Channel,
    pub bend: Channel,
}

/// The `player_animation_library` object of an animation. Ticks are game ticks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extras {
    pub name: Option<String>,
    pub description: Option<String>,
    pub author: Option<String>,
    pub apply_bend_to_other_bones: bool,
    /// Fade-in length (in-out sine).
    pub begin_tick: f32,
    /// Where the fade-out starts.
    pub end_tick: Option<f32>,
    /// Where the fade-out ends.
    pub stop_tick: Option<f32>,
}

/// A keyframe effect: `sound_effects`, `particle_effects` or `timeline`.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Sound {
        effect: String,
    },
    Particle {
        effect: String,
        locator: Option<String>,
        pre_effect_script: Option<String>,
    },
    Instruction {
        lines: Vec<String>,
    },
}

/// A loaded animation, by id `<namespace>:<name in the file>`.
#[derive(Clone, Debug, Default)]
pub struct Animation {
    pub id: String,
    pub length_ticks: f32,
    /// Never `LoopType::Default`.
    pub loop_type: LoopType,
    pub extras: Extras,
    /// Normalised names: `leftArm` is `left_arm`.
    pub bones: BTreeMap<String, BoneChannels>,
    /// `model` pivot bones (pixels) and their `parents`.
    pub pivots: BTreeMap<String, [f32; 3]>,
    pub parents: BTreeMap<String, String>,
    /// By tick, sorted.
    pub effects: Vec<(f32, Effect)>,
    /// A legacy `emote` file, played in playeranimator's (vanilla model) space.
    pub legacy: Option<Arc<KeyframeAnimation>>,
}

/// A bone's animated values in PAL's space: pixels (Y up), radians, scale factor. `None`: the
/// animation does not drive that channel, the vanilla pose stays.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bone {
    pub position: Option<[f32; 3]>,
    pub rotation: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
    pub bend: Option<f32>,
}

/// `leftArm`, `LEFT_ARM` and `left_arm` are the same bone.
pub fn normalise_bone(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase()
            && i > 0
            && !name[..i].ends_with('_')
            && !name[..i]
                .chars()
                .all(|c| c.is_ascii_uppercase() || c == '_')
        {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn ticks(v: &Value) -> Option<f32> {
    v.as_f64().map(|s| s as f32)
}

fn text(o: &Map<String, Value>, k: &str) -> Option<String> {
    o.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// One axis (or all three, for a bare number) as Molang.
fn expr(v: &Value) -> Result<Expr, String> {
    match v {
        Value::Number(n) => Ok(Expr::Num(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => Expr::parse_open(s).map_err(|e| format!("{s:?}: {e}")),
        v => Err(format!("{v} is not a number or Molang string")),
    }
}

fn vec3(v: &Value) -> Result<[Expr; 3], String> {
    match v {
        Value::Array(a) if a.len() == 3 => Ok([expr(&a[0])?, expr(&a[1])?, expr(&a[2])?]),
        Value::Array(a) => Err(format!("a vector needs 3 values, not {}", a.len())),
        Value::Object(o) => match o.get("vector") {
            Some(v) => vec3(v),
            None => Err("an object value needs a \"vector\"".into()),
        },
        v => expr(v).map(|e| [e.clone(), e.clone(), e]),
    }
}

fn keyframe(time: f64, v: &Value) -> Result<Frame, String> {
    let o = v.as_object();
    let side = |k: &str| o.and_then(|o| o.get(k)).map(vec3).transpose();
    let (pre, post) = match (side("pre")?, side("post")?) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) | (None, Some(a)) => (a.clone(), a),
        (None, None) => {
            let a = vec3(v)?;
            (a.clone(), a)
        }
    };
    let text = |k: &str| o.and_then(|o| o.get(k)).and_then(Value::as_str);
    Ok(Frame {
        time,
        pre,
        post,
        lerp: match text("lerp_mode") {
            Some("catmullrom") => Lerp::CatmullRom,
            Some("step") => Lerp::Step,
            _ => Lerp::Linear,
        },
        easing: text("easing").and_then(Ease::parse),
    })
}

/// A number, a Molang string, a vector, `{"vector": ..}`, or a map from seconds to any of those
/// (or to `{"pre", "post", "vector", "easing", "lerp_mode"}` objects).
fn channel(v: &Value) -> Result<Channel, String> {
    let mut frames = Vec::new();
    match v {
        Value::Object(m) if !m.contains_key("vector") => {
            for (k, kv) in m {
                let t: f64 = k
                    .parse()
                    .map_err(|_| format!("keyframe time {k:?} is not a number"))?;
                frames.push(keyframe(t, kv)?);
            }
            frames.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
        v => frames.push(keyframe(0.0, v)?),
    }
    Ok(Channel { frames })
}

fn effects(o: &Map<String, Value>) -> Vec<(f32, Effect)> {
    let mut out = Vec::new();
    let times = |k: &str| {
        o.get(k)
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(t, v)| Some((t.parse::<f32>().ok()? * 20.0, v)))
    };
    let one_or_many = |v: &Value| -> Vec<Value> {
        match v {
            Value::Array(a) => a.clone(),
            v => vec![v.clone()],
        }
    };
    for (t, v) in times("sound_effects") {
        for e in one_or_many(v) {
            if let Some(effect) = e.get("effect").and_then(Value::as_str) {
                out.push((
                    t,
                    Effect::Sound {
                        effect: effect.into(),
                    },
                ));
            }
        }
    }
    for (t, v) in times("particle_effects") {
        for e in one_or_many(v) {
            if let Some(effect) = e.get("effect").and_then(Value::as_str) {
                out.push((
                    t,
                    Effect::Particle {
                        effect: effect.into(),
                        locator: e.get("locator").and_then(Value::as_str).map(Into::into),
                        pre_effect_script: e
                            .get("pre_effect_script")
                            .and_then(Value::as_str)
                            .map(Into::into),
                    },
                ));
            }
        }
    }
    for (t, v) in times("timeline") {
        let lines = one_or_many(v)
            .iter()
            .filter_map(|l| l.as_str().map(Into::into))
            .collect();
        out.push((t, Effect::Instruction { lines }));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// `model` and `parents` of `o` into `pivots` and `parents`.
fn pivot_bones(
    o: &Map<String, Value>,
    pivots: &mut BTreeMap<String, [f32; 3]>,
    parents: &mut BTreeMap<String, String>,
) {
    for (bone, v) in o
        .get("model")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if let Some([x, y, z]) = v
            .get("pivot")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|n| n.as_f64().unwrap_or(0.0) as f32)
                    .collect::<Vec<_>>()
            })
            .and_then(|a| <[f32; 3]>::try_from(a).ok())
        {
            pivots.insert(normalise_bone(bone), [x, y, z]);
        }
    }
    for (child, p) in o
        .get("parents")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        if let Some(p) = p.as_str() {
            parents.insert(normalise_bone(child), normalise_bone(p));
        }
    }
}

/// Every animation in one file; `namespace` makes the ids. `file` names it in errors.
pub fn parse_file(namespace: &str, file: &str, bytes: &[u8]) -> Result<Vec<Animation>, String> {
    let root: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("{file}: not JSON: {e}"))?;
    if root.get("emote").is_some() {
        let text = std::str::from_utf8(bytes).map_err(|e| format!("{file}: {e}"))?;
        let legacy = KeyframeAnimation::from_json(file, text)?;
        let name = match root.get("name").and_then(Value::as_str) {
            Some(n) => n.to_lowercase(),
            None => file
                .rsplit(['/', ':'])
                .next()
                .unwrap_or(file)
                .trim_end_matches(".json")
                .to_owned(),
        };
        return Ok(vec![Animation {
            id: format!("{namespace}:{name}"),
            length_ticks: legacy.stop_tick.max(legacy.end_tick) as f32,
            loop_type: if legacy.is_infinite {
                LoopType::ReturnToTick(legacy.return_tick as f32)
            } else {
                LoopType::PlayOnce
            },
            legacy: Some(Arc::new(legacy)),
            ..Default::default()
        }]);
    }
    let list = root
        .get("animations")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{file}: no animations object"))?;
    let (mut pivots, mut parents) = (BTreeMap::new(), BTreeMap::new());
    if let Some(o) = root.as_object() {
        pivot_bones(o, &mut pivots, &mut parents);
    }
    let mut out = Vec::new();
    for (name, o) in list {
        let fail = |e: String| format!("{file}: animation {name:?}: {e}");
        let o = o.as_object().ok_or_else(|| fail("not an object".into()))?;
        let mut bones = BTreeMap::new();
        for (bone, channels) in o
            .get("bones")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let get = |k: &str| {
                channels
                    .get(k)
                    .map(channel)
                    .transpose()
                    .map(Option::unwrap_or_default)
            };
            let c = BoneChannels {
                rotation: get("rotation").map_err(fail)?,
                position: get("position").map_err(fail)?,
                scale: get("scale").map_err(fail)?,
                bend: get("bend").map_err(fail)?,
            };
            bones.insert(normalise_bone(bone), c);
        }
        let x = o.get("player_animation_library").and_then(Value::as_object);
        let extras = x
            .map(|x| Extras {
                name: text(x, "name"),
                description: text(x, "description"),
                author: text(x, "author"),
                apply_bend_to_other_bones: x
                    .get("applyBendToOtherBones")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                begin_tick: x.get("beginTick").and_then(ticks).unwrap_or(0.0),
                end_tick: x.get("endTick").and_then(ticks),
                stop_tick: x.get("stopTick").and_then(ticks),
            })
            .unwrap_or_default();
        let loop_type = match (o.get("loopTick").and_then(Value::as_f64), o.get("loop")) {
            (Some(s), _) => LoopType::ReturnToTick(s as f32 * 20.0),
            (_, Some(Value::Bool(true))) => LoopType::Loop,
            (_, Some(Value::String(s))) if s == "hold_on_last_frame" => LoopType::HoldOnLastFrame,
            _ => LoopType::PlayOnce,
        };
        let length = match o.get("animation_length").and_then(Value::as_f64) {
            Some(l) if l >= 0.0 => l,
            Some(l) => return Err(fail(format!("animation_length {l} is negative"))),
            // The last keyframe, like Bedrock.
            None => bones
                .values()
                .flat_map(|b| [&b.rotation, &b.position, &b.scale, &b.bend])
                .filter_map(|c| c.frames.last())
                .fold(0.0, |m, k| f64::max(m, k.time)),
        };
        let (mut pivots, mut parents) = (pivots.clone(), parents.clone());
        pivot_bones(o, &mut pivots, &mut parents);
        out.push(Animation {
            id: format!("{namespace}:{name}"),
            length_ticks: length as f32 * 20.0,
            loop_type,
            extras,
            bones,
            pivots,
            parents,
            effects: effects(o),
            legacy: None,
        });
    }
    Ok(out)
}

fn eval3(e: &[Expr; 3], ctx: &MolangCtx, env: &mut dyn MolangEnv) -> [f64; 3] {
    [
        e[0].eval_in(ctx, env),
        e[1].eval_in(ctx, env),
        e[2].eval_in(ctx, env),
    ]
}

fn catmull(p: [f64; 4], t: f64) -> f64 {
    let (t2, t3) = (t * t, t * t * t);
    0.5 * (2.0 * p[1]
        + (p[2] - p[0]) * t
        + (2.0 * p[0] - 5.0 * p[1] + 4.0 * p[2] - p[3]) * t2
        + (3.0 * p[1] - p[0] - 3.0 * p[2] + p[3]) * t3)
}

impl Channel {
    /// The value at `secs`; `None` for an empty channel. Held before the first and after the
    /// last keyframe.
    pub fn sample(&self, secs: f64, ctx: &MolangCtx, env: &mut dyn MolangEnv) -> Option<[f64; 3]> {
        let f = &self.frames;
        let first = f.first()?;
        let Some(i) = f.iter().rposition(|k| k.time <= secs) else {
            return Some(eval3(&first.pre, ctx, env));
        };
        let a = &f[i];
        let Some(b) = f.get(i + 1) else {
            return Some(eval3(&a.post, ctx, env));
        };
        let va = eval3(&a.post, ctx, env);
        if a.lerp == Lerp::Step || b.time <= a.time {
            return Some(va);
        }
        let mut t = (secs - a.time) / (b.time - a.time);
        if let Some(e) = b.easing {
            t = f64::from(e.apply(t as f32));
        }
        let vb = eval3(&b.pre, ctx, env);
        if a.lerp == Lerp::CatmullRom || b.lerp == Lerp::CatmullRom {
            let p0 = eval3(&f[i.saturating_sub(1)].post, ctx, env);
            let p3 = eval3(&f[(i + 2).min(f.len() - 1)].pre, ctx, env);
            return Some(std::array::from_fn(|n| {
                catmull([p0[n], va[n], vb[n], p3[n]], t)
            }));
        }
        Some(std::array::from_fn(|n| va[n] + (vb[n] - va[n]) * t))
    }
}

impl Animation {
    /// `bone` at `tick` (already loop-wrapped), file units converted: rotation and bend in radians.
    pub fn bone(&self, bone: &str, tick: f32, ctx: &MolangCtx, env: &mut dyn MolangEnv) -> Bone {
        let Some(c) = self.bones.get(bone) else {
            return Bone::default();
        };
        let secs = f64::from(tick) / 20.0;
        let f = |v: [f64; 3]| v.map(|n| n as f32);
        Bone {
            position: c.position.sample(secs, ctx, env).map(f),
            rotation: c
                .rotation
                .sample(secs, ctx, env)
                .map(|v| f(v.map(f64::to_radians))),
            scale: c.scale.sample(secs, ctx, env).map(f),
            bend: c
                .bend
                .sample(secs, ctx, env)
                .map(|v| v[0].to_radians() as f32),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct NoEnv;
    impl MolangEnv for NoEnv {
        fn get_var(&self, _: &str) -> Option<f64> {
            None
        }
        fn set_var(&mut self, _: &str, _: f64) {}
    }

    pub(crate) const FILE: &str = r#"{
      "format_version": "1.8.0",
      "model": {"antenna": {"pivot": [0, 32, 0]}},
      "parents": {"antenna": "head"},
      "animations": {
        "wave": {
          "animation_length": 1.0, "loop": true,
          "bones": {
            "rightArm": {
              "rotation": {"0": {"vector": [0, 0, 0]}, "0.5": {"vector": [0, 0, 90], "easing": "easeInOutSine"}, "1": {"vector": [0, 0, 0]}},
              "bend": {"0": {"vector": [45, 0, 0]}}
            },
            "head": {"rotation": {"vector": [0, "math.sin(q.anim_time * 180) * 30", 0]}},
            "body": {"position": [0, "q.is_moving * 2", 0]}
          },
          "player_animation_library": {"name": "Wave", "author": "me", "beginTick": 4, "endTick": 16, "stopTick": 20},
          "sound_effects": {"0.25": {"effect": "minecraft:entity.player.levelup|0.5|1.2"}},
          "timeline": {"0.5": ["hello", "world"]}
        },
        "pose": {"loop": "hold_on_last_frame", "loopTick": 0.5, "bones": {"head": {"scale": 2}}}
      }
    }"#;

    #[test]
    fn parses_pal_files_with_extras_easing_and_effects() {
        let all = parse_file("ns", "ns:player_animations/a.json", FILE.as_bytes()).unwrap();
        let wave = all.iter().find(|a| a.id == "ns:wave").unwrap();
        assert_eq!((wave.length_ticks, wave.loop_type), (20.0, LoopType::Loop));
        assert_eq!(wave.extras.begin_tick, 4.0);
        assert_eq!(wave.extras.stop_tick, Some(20.0));
        assert_eq!(wave.extras.author.as_deref(), Some("me"));
        let arm = &wave.bones["right_arm"];
        assert_eq!(
            arm.rotation.frames[1].easing,
            Some(Ease::InOut(playeranimator::Curve::Sine))
        );
        assert_eq!(arm.bend.frames.len(), 1);
        assert_eq!(wave.pivots["antenna"], [0.0, 32.0, 0.0]);
        assert_eq!(wave.parents["antenna"], "head");
        assert_eq!(wave.effects.len(), 2);
        assert_eq!(wave.effects[0].0, 5.0);
        let pose = all.iter().find(|a| a.id == "ns:pose").unwrap();
        assert_eq!(
            pose.loop_type,
            LoopType::ReturnToTick(10.0),
            "loopTick overrides loop"
        );
    }

    #[test]
    fn easing_shapes_the_segment_and_molang_reads_queries() {
        let all = parse_file("ns", "a", FILE.as_bytes()).unwrap();
        let wave = &all[1];
        let vars = HashMap::new();
        let ctx = MolangCtx {
            anim_time: 0.5,
            life_time: 0.0,
            vars: &vars,
        };
        // In-out sine at the segment's middle is the middle; at a quarter it lags the line.
        let mid = wave
            .bone("right_arm", 5.0, &ctx, &mut NoEnv)
            .rotation
            .unwrap()[2];
        assert!((mid - 45f32.to_radians()).abs() < 1e-4, "{mid}");
        let quarter = wave
            .bone("right_arm", 2.5, &ctx, &mut NoEnv)
            .rotation
            .unwrap()[2];
        assert!(quarter < 22.5f32.to_radians());
        let head = wave.bone("head", 5.0, &ctx, &mut NoEnv).rotation.unwrap();
        assert!((head[1] - 30f32.to_radians()).abs() < 1e-4);
        assert!(
            wave.bone("left_arm", 0.0, &ctx, &mut NoEnv)
                .rotation
                .is_none()
        );
        assert!(
            (wave.bone("right_arm", 0.0, &ctx, &mut NoEnv).bend.unwrap() - 45f32.to_radians())
                .abs()
                < 1e-5
        );
    }

    #[test]
    fn legacy_emotes_and_bad_files() {
        let emote = r#"{"name": "Clap", "emote": {"beginTick": 0, "endTick": 10, "stopTick": 10, "isLoop": false, "moves": []}}"#;
        let a = parse_file("ns", "ns:player_animations/clap.json", emote.as_bytes()).unwrap();
        assert_eq!(a[0].id, "ns:clap");
        assert!(a[0].legacy.is_some());
        assert!(parse_file("ns", "bad", b"{").is_err());
        assert!(
            parse_file(
                "ns",
                "bad",
                br#"{"animations": {"a": {"bones": {"b": {"rotation": ["foo.bar", 0, 0]}}}}}"#
            )
            .is_err()
        );
        assert_eq!(normalise_bone("leftArm"), "left_arm");
        assert_eq!(normalise_bone("right_item"), "right_item");
    }

    #[test]
    fn step_catmullrom_pre_post_and_bad_values() {
        let src = r#"{"animations": {"a": {"animation_length": 4, "bones": {
          "head": {"position": {
            "0": {"vector": [0, 0, 0], "lerp_mode": "step"},
            "1": [10, 0, 0],
            "2": {"pre": [20, 0, 0], "post": [100, 0, 0]},
            "3": [0, 0, 0]}},
          "body": {"position": {"0": [0, 0, 0], "1": [0, 10, 0], "2": [0, 0, 0], "3": [0, 10, 0]}},
          "left_leg": {"position": {"0": [0, 0, 0], "1": {"vector": [0, 10, 0], "lerp_mode": "catmullrom"},
            "2": [0, 0, 0], "3": [0, 10, 0]}}
        }}}}"#;
        let a = &parse_file("ns", "f", src.as_bytes()).unwrap()[0];
        assert_eq!(a.length_ticks, 80.0);
        let vars = HashMap::new();
        let ctx = |s| MolangCtx {
            anim_time: s,
            life_time: 0.0,
            vars: &vars,
        };
        let pos = |bone: &str, tick: f32| {
            a.bone(bone, tick, &ctx(f64::from(tick) / 20.0), &mut NoEnv)
                .position
                .unwrap()
        };
        assert_eq!(pos("head", 10.0)[0], 0.0, "step holds the earlier keyframe");
        assert_eq!(
            pos("head", 30.0)[0],
            15.0,
            "linear between 10 and the pre value 20"
        );
        assert_eq!(pos("head", 50.0)[0], 50.0, "post value leaves keyframe 2");
        assert_eq!(pos("head", 400.0)[0], 0.0, "held after the last keyframe");
        // Linear is 5 at the middle.
        assert_eq!(pos("body", 30.0)[1], 5.0);
        assert!(
            pos("left_leg", 25.0)[1] > 7.5,
            "catmull-rom bulges past the line (7.5)"
        );
        assert!(
            parse_file(
                "ns",
                "f",
                br#"{"animations": {"a": {"bones": {"b": {"rotation": {"x": [0,0,0]}}}}}}"#
            )
            .is_err()
        );
        assert!(
            parse_file(
                "ns",
                "f",
                br#"{"animations": {"a": {"bones": {"b": {"rotation": [1, 2]}}}}}"#
            )
            .is_err()
        );
        // No animation_length: the last keyframe.
        let b = &parse_file(
            "ns",
            "f",
            br#"{"animations": {"a": {"bones": {"h": {"scale": {"0": 1, "1.5": 2}}}}}}"#,
        )
        .unwrap()[0];
        assert_eq!(b.length_ticks, 30.0);
    }
}
