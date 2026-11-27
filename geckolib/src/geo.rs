//! Bedrock `.geo.json` geometry (`format_version` 1.8, 1.12 and 1.16+): bones, cubes with box or
//! per-face UV, inflate, mirror, and locators. Units are model pixels (16 to a block), +y up.
use mod_api::ModelPart;
use mod_api::serde_json::{self, Map, Value};
use std::{fmt, sync::OnceLock};

/// A refused file: the message starts with the file's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ParseError {}

/// One face's place on the texture, in texels. `size` defaults to the face's own size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceUv {
    pub uv: [f32; 2],
    pub size: Option<[f32; 2]>,
}

/// Faces in the order `north, south, east, west, up, down`.
#[derive(Clone, Debug, PartialEq)]
pub enum CubeUv {
    /// `[u, v]`: the classic box layout.
    Box([f32; 2]),
    Faces([Option<FaceUv>; 6]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cube {
    /// The corner with the least x, y and z.
    pub origin: [f32; 3],
    pub size: [f32; 3],
    /// A cube may turn about its own pivot.
    pub pivot: [f32; 3],
    pub rotation: [f32; 3],
    pub inflate: Option<f32>,
    pub mirror: Option<bool>,
    pub uv: CubeUv,
}

/// A named attachment point on a bone.
#[derive(Clone, Debug, PartialEq)]
pub struct Locator {
    pub name: String,
    pub offset: [f32; 3],
    pub rotation: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bone {
    pub name: String,
    pub parent: Option<String>,
    pub pivot: [f32; 3],
    /// Degrees about x, y, z.
    pub rotation: [f32; 3],
    pub mirror: bool,
    pub inflate: f32,
    pub never_render: bool,
    pub cubes: Vec<Cube>,
    pub locators: Vec<Locator>,
}

#[derive(Clone, Debug)]
pub struct GeoModel {
    /// The geometry's own identifier (`geometry.dragon`).
    pub identifier: String,
    pub texture_size: [f32; 2],
    pub bones: Vec<Bone>,
    // The baked part tree, built on first draw; a reload makes a new model and so a new cache.
    pub(crate) baked: OnceLock<ModelPart>,
}

impl GeoModel {
    pub fn bone(&self, name: &str) -> Option<&Bone> {
        self.bones.iter().find(|b| b.name == name)
    }

    /// A locator's offset from its bone's pivot, in model pixels, at rest.
    pub fn locator(&self, bone: &str, name: &str) -> Option<[f32; 3]> {
        self.bone(bone)?
            .locators
            .iter()
            .find(|l| l.name == name)
            .map(|l| l.offset)
    }
}

fn vec_n<const N: usize>(v: &Value, what: &str) -> Result<[f32; N], String> {
    let items = v.as_array().filter(|a| a.len() == N);
    let items = items.ok_or_else(|| format!("{what} must be an array of {N} numbers"))?;
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item
            .as_f64()
            .ok_or_else(|| format!("{what} must be an array of {N} numbers"))?
            as f32;
    }
    Ok(out)
}

fn opt_vec3(m: &Map<String, Value>, key: &str) -> Result<[f32; 3], String> {
    m.get(key).map_or(Ok([0.0; 3]), |v| vec_n(v, key))
}

fn opt_f32(m: &Map<String, Value>, key: &str) -> Result<Option<f32>, String> {
    m.get(key)
        .map(|v| {
            v.as_f64()
                .map(|n| n as f32)
                .ok_or_else(|| format!("{key} must be a number"))
        })
        .transpose()
}

fn opt_bool(m: &Map<String, Value>, key: &str) -> Result<Option<bool>, String> {
    m.get(key)
        .map(|v| {
            v.as_bool()
                .ok_or_else(|| format!("{key} must be true or false"))
        })
        .transpose()
}

const FACE_NAMES: [&str; 6] = ["north", "south", "east", "west", "up", "down"];

fn parse_cube(v: &Value) -> Result<Cube, String> {
    let m = v.as_object().ok_or("a cube must be an object")?;
    let origin = vec_n(m.get("origin").ok_or("a cube needs an origin")?, "origin")?;
    let size = vec_n(m.get("size").ok_or("a cube needs a size")?, "size")?;
    let uv = match m.get("uv") {
        Some(Value::Array(_)) => CubeUv::Box(vec_n(&m["uv"], "uv")?),
        Some(Value::Object(faces)) => {
            let mut out = [None; 6];
            for (slot, name) in out.iter_mut().zip(FACE_NAMES) {
                let Some(face) = faces.get(name) else {
                    continue;
                };
                let face = face.as_object().ok_or("a face uv must be an object")?;
                *slot = Some(FaceUv {
                    uv: vec_n(face.get("uv").ok_or("a face needs a uv")?, "uv")?,
                    size: face
                        .get("uv_size")
                        .map(|s| vec_n(s, "uv_size"))
                        .transpose()?,
                });
            }
            CubeUv::Faces(out)
        }
        _ => return Err("a cube needs a uv (an array or per-face object)".into()),
    };
    Ok(Cube {
        origin,
        size,
        pivot: opt_vec3(m, "pivot")?,
        rotation: opt_vec3(m, "rotation")?,
        inflate: opt_f32(m, "inflate")?,
        mirror: opt_bool(m, "mirror")?,
        uv,
    })
}

fn parse_bone(v: &Value) -> Result<Bone, String> {
    let m = v.as_object().ok_or("a bone must be an object")?;
    let name = m
        .get("name")
        .and_then(Value::as_str)
        .ok_or("a bone needs a name")?
        .to_owned();
    let in_bone = |e: String| format!("bone {name:?}: {e}");
    let mut cubes = Vec::new();
    for cube in m
        .get("cubes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        cubes.push(parse_cube(cube).map_err(in_bone)?);
    }
    let mut locators = Vec::new();
    for (key, loc) in m
        .get("locators")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let (offset, rotation) = match loc {
            Value::Object(o) => (opt_vec3(o, "offset"), opt_vec3(o, "rotation")),
            other => (vec_n(other, "locator"), Ok([0.0; 3])),
        };
        locators.push(Locator {
            name: key.clone(),
            offset: offset.map_err(in_bone)?,
            rotation: rotation.map_err(in_bone)?,
        });
    }
    Ok(Bone {
        parent: m.get("parent").and_then(Value::as_str).map(str::to_owned),
        pivot: opt_vec3(m, "pivot").map_err(in_bone)?,
        rotation: opt_vec3(m, "rotation").map_err(in_bone)?,
        mirror: opt_bool(m, "mirror").map_err(in_bone)?.unwrap_or(false),
        inflate: opt_f32(m, "inflate").map_err(in_bone)?.unwrap_or(0.0),
        never_render: opt_bool(m, "neverRender")
            .map_err(in_bone)?
            .unwrap_or(false),
        cubes,
        locators,
        name,
    })
}

fn parse_geometry(
    geometry: &Map<String, Value>,
    desc: &Map<String, Value>,
) -> Result<GeoModel, String> {
    let size = |long: &str, short: &str| {
        desc.get(long)
            .or_else(|| desc.get(short))
            .and_then(Value::as_f64)
            .unwrap_or(64.0) as f32
    };
    let bones = geometry
        .get("bones")
        .and_then(Value::as_array)
        .ok_or("the geometry has no bones array")?;
    let bones = bones
        .iter()
        .map(parse_bone)
        .collect::<Result<Vec<_>, _>>()?;
    for (i, bone) in bones.iter().enumerate() {
        if bones[..i].iter().any(|b| b.name == bone.name) {
            return Err(format!("bone {:?} is defined twice", bone.name));
        }
        // Walk up: a parent chain longer than the bone count is a cycle.
        let mut at = bone;
        for _ in 0..=bones.len() {
            let Some(parent) = &at.parent else { break };
            at = bones
                .iter()
                .find(|b| &b.name == parent)
                .ok_or_else(|| format!("bone {:?} has unknown parent {parent:?}", at.name))?;
            if std::ptr::eq(at, bone) {
                return Err(format!("bone {:?} is its own ancestor", bone.name));
            }
        }
    }
    Ok(GeoModel {
        identifier: desc
            .get("identifier")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        texture_size: [
            size("texture_width", "texturewidth"),
            size("texture_height", "textureheight"),
        ],
        bones,
        baked: OnceLock::new(),
    })
}

/// Parse one geo file (the first geometry in it). `file` names it in the error.
pub fn parse_geo(file: &str, bytes: &[u8]) -> Result<GeoModel, ParseError> {
    let fail = |e: String| ParseError(format!("{file}: {e}"));
    let root: Value = serde_json::from_slice(bytes).map_err(|e| fail(format!("not JSON: {e}")))?;
    let root = root
        .as_object()
        .ok_or_else(|| fail("the file is not an object".into()))?;
    // 1.12+: "minecraft:geometry": [{description, bones}]; 1.8: "geometry.name": {bones, texturewidth}.
    let empty = Map::new();
    let (geometry, desc) = if let Some(list) = root.get("minecraft:geometry") {
        let first = list
            .as_array()
            .and_then(|l| l.first())
            .and_then(Value::as_object);
        let first = first.ok_or_else(|| fail("minecraft:geometry is empty".into()))?;
        let desc = first
            .get("description")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        (first, desc)
    } else {
        let old = root
            .iter()
            .find(|(k, v)| k.starts_with("geometry.") && v.is_object());
        let (key, value) = old.ok_or_else(|| fail("no geometry found".into()))?;
        let geometry = value.as_object().unwrap();
        let mut model = parse_geometry(geometry, geometry).map_err(fail)?;
        model.identifier = key.clone();
        return Ok(model);
    };
    parse_geometry(geometry, desc).map_err(fail)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GEO: &str = r#"{
      "format_version": "1.12.0",
      "minecraft:geometry": [{
        "description": {"identifier": "geometry.gecko", "texture_width": 32, "texture_height": 16},
        "bones": [
          {"name": "root", "pivot": [0, 0, 0]},
          {"name": "head", "parent": "root", "pivot": [0, 12, 0], "rotation": [10, 0, 0], "mirror": true,
           "inflate": 0.25, "neverRender": false,
           "cubes": [
             {"origin": [-4, 12, -4], "size": [8, 8, 8], "uv": [0, 0]},
             {"origin": [-1, 14, -6], "size": [2, 2, 2], "inflate": 0.1, "mirror": false, "pivot": [0, 15, -5],
              "rotation": [0, 45, 0],
              "uv": {"north": {"uv": [16, 0], "uv_size": [2, 2]}, "up": {"uv": [18, 0]}}}
           ],
           "locators": {"mouth": [0, 13, -5], "eye": {"offset": [1, 2, 3], "rotation": [4, 5, 6]}}}
        ]
      }]
    }"#;

    #[test]
    fn parses_modern_geometry() {
        let m = parse_geo("ns:gecko", GEO.as_bytes()).unwrap();
        assert_eq!(m.identifier, "geometry.gecko");
        assert_eq!(m.texture_size, [32.0, 16.0]);
        assert_eq!(m.bones.len(), 2);
        let head = m.bone("head").unwrap();
        assert_eq!(head.parent.as_deref(), Some("root"));
        assert_eq!(head.rotation, [10.0, 0.0, 0.0]);
        assert!(head.mirror);
        assert_eq!(head.inflate, 0.25);
        assert_eq!(head.cubes[0].uv, CubeUv::Box([0.0, 0.0]));
        let CubeUv::Faces(faces) = &head.cubes[1].uv else {
            panic!("per-face uv")
        };
        assert_eq!(
            faces[0],
            Some(FaceUv {
                uv: [16.0, 0.0],
                size: Some([2.0, 2.0])
            })
        );
        assert_eq!(
            faces[4],
            Some(FaceUv {
                uv: [18.0, 0.0],
                size: None
            })
        );
        assert_eq!(faces[1], None);
        assert_eq!(head.cubes[1].rotation, [0.0, 45.0, 0.0]);
        assert_eq!(head.cubes[1].mirror, Some(false));
        assert_eq!(m.locator("head", "mouth"), Some([0.0, 13.0, -5.0]));
        assert_eq!(m.locator("head", "eye"), Some([1.0, 2.0, 3.0]));
        assert_eq!(m.locator("head", "nose"), None);
    }

    #[test]
    fn parses_legacy_geometry() {
        let src = r#"{"format_version":"1.8.0","geometry.old":{"texturewidth":128,"textureheight":64,
          "bones":[{"name":"body","pivot":[0,24,0],"cubes":[{"origin":[-4,12,-2],"size":[8,12,4],"uv":[16,16]}]}]}}"#;
        let m = parse_geo("old", src.as_bytes()).unwrap();
        assert_eq!(m.identifier, "geometry.old");
        assert_eq!(m.texture_size, [128.0, 64.0]);
        assert_eq!(m.bones[0].cubes.len(), 1);
    }

    #[test]
    fn malformed_files_are_refused_by_name() {
        let cases = [
            ("not json", "{"),
            ("array", "[]"),
            ("no geometry", r#"{"a":1}"#),
            ("empty list", r#"{"minecraft:geometry":[]}"#),
            ("no bones", r#"{"minecraft:geometry":[{"description":{}}]}"#),
            (
                "dup",
                r#"{"minecraft:geometry":[{"bones":[{"name":"a"},{"name":"a"}]}]}"#,
            ),
            (
                "no parent",
                r#"{"minecraft:geometry":[{"bones":[{"name":"a","parent":"zz"}]}]}"#,
            ),
            (
                "cycle",
                r#"{"minecraft:geometry":[{"bones":[{"name":"a","parent":"b"},{"name":"b","parent":"a"}]}]}"#,
            ),
            (
                "self",
                r#"{"minecraft:geometry":[{"bones":[{"name":"a","parent":"a"}]}]}"#,
            ),
            (
                "bad size",
                r#"{"minecraft:geometry":[{"bones":[{"name":"a","cubes":[{"origin":[0,0,0],"size":[1,1],"uv":[0,0]}]}]}]}"#,
            ),
            (
                "no uv",
                r#"{"minecraft:geometry":[{"bones":[{"name":"a","cubes":[{"origin":[0,0,0],"size":[1,1,1]}]}]}]}"#,
            ),
            ("no name", r#"{"minecraft:geometry":[{"bones":[{}]}]}"#),
        ];
        for (label, src) in cases {
            let err = parse_geo("ns:broken", src.as_bytes()).expect_err(label);
            assert!(err.to_string().starts_with("ns:broken: "), "{label}: {err}");
        }
    }
}
