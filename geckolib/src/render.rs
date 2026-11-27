//! Turning a geo model into the SDK's `ModelPart` tree, posing it from animations, and the four
//! renderers built on that: entity, block entity, item (special model) and armour (entity layer).
//!
//! Frame: a part tree is in the model frame (+y down, as vanilla's models), drawn under
//! `scale([1, -1, -1])`. Geo (x, y, z) becomes model (x, -y, z), so a geo model's front (-z)
//! faces south (+z) at yaw 0 and geo y = 0 sits on the feet.
use crate::{
    anim::BoneTransform,
    controller::{AnimTarget, AnimationController, with_manager},
    find_animation,
    geo::{Bone, CubeUv, GeoModel},
    model,
    store::{model_for_bake, warn_once},
};
use mod_api::{
    BlockEntityDrawContext, EntityRenderLayer, EntityRenderState, EntityRenderer, FrameModel,
    ModelPart, ModelPolygon, ModelVertex, PartPose, SpecialModelBakeContext, SpecialModelCollector,
    SpecialModelContext, SpecialModelFactory, SpecialModelGeometry, SpecialModelQuad,
    SpecialModelRenderer, SpecialModelStack, SpecialModelSubmitOptions, SpecialModelTints,
    StockLayerDraw,
};
use std::{collections::HashMap, sync::Arc};

// Vertex corners of a box, and per face (in vanilla's order down, up, west, north, east, south)
// the corner indexes and the outward normal, in the model frame.
const FACES: [([usize; 4], [f32; 3]); 6] = [
    ([5, 4, 0, 1], [0.0, -1.0, 0.0]),
    ([2, 3, 7, 6], [0.0, 1.0, 0.0]),
    ([0, 4, 7, 3], [-1.0, 0.0, 0.0]),
    ([1, 0, 3, 2], [0.0, 0.0, -1.0]),
    ([5, 1, 2, 6], [1.0, 0.0, 0.0]),
    ([4, 5, 6, 7], [0.0, 0.0, 1.0]),
];

/// One box's faces. `rects` are `[u0, v0, u1, v1]` in texels per face in the order of `FACES`
/// (`None` leaves the face out); a mirrored box swaps its sides and reverses its faces.
fn cube_polygons(
    origin: [f32; 3],
    size: [f32; 3],
    grow: f32,
    mirror: bool,
    rects: [Option<[f32; 4]>; 6],
    texture: [f32; 2],
) -> Vec<ModelPolygon> {
    let [mut x0, y0, z0] = origin.map(|v| v - grow);
    let [mut x1, y1, z1] = [0, 1, 2].map(|i| origin[i] + size[i] + grow);
    if mirror {
        std::mem::swap(&mut x0, &mut x1);
    }
    let corner = [
        [x0, y0, z0],
        [x1, y0, z0],
        [x1, y1, z0],
        [x0, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x1, y1, z1],
        [x0, y1, z1],
    ];
    let mut out = Vec::new();
    for ((corners, normal), rect) in FACES.iter().zip(rects) {
        let Some([ua, va, ub, vb]) = rect else {
            continue;
        };
        let uv = [(ub, va), (ua, va), (ua, vb), (ub, vb)];
        let mut vertices = std::array::from_fn(|k| {
            ModelVertex::new(
                corner[corners[k]],
                uv[k].0 / texture[0],
                uv[k].1 / texture[1],
            )
        });
        let mut normal = *normal;
        if mirror {
            vertices.reverse();
            normal[0] = -normal[0];
        }
        out.push(ModelPolygon::new(vertices, normal));
    }
    out
}

/// The six faces' texture rectangles in `FACES` order. A geo "down" face is the model frame's
/// up and the reverse, and "east" is its west: the geo frame is y-up with +x to the entity's left.
fn face_rects(uv: &CubeUv, size: [f32; 3]) -> [Option<[f32; 4]>; 6] {
    let [w, h, d] = size;
    match uv {
        CubeUv::Box([u, v]) => {
            let (u1, u2, u3, u4, u5) = (
                u + d,
                u + d + w,
                u + d + w + w,
                u + d + w + d,
                u + d + w + d + w,
            );
            let (v1, v2) = (v + d, v + d + h);
            [
                [u1, *v, u2, v1],
                [u2, v1, u3, *v],
                [*u, v1, u1, v2],
                [u1, v1, u2, v2],
                [u2, v1, u4, v2],
                [u4, v1, u5, v2],
            ]
            .map(Some)
        }
        CubeUv::Faces(faces) => {
            // geo order: north, south, east, west, up, down
            let natural = [[w, h], [w, h], [d, h], [d, h], [w, d], [w, d]];
            let rect = |i: usize| {
                faces[i].map(|f| {
                    let s = f.size.unwrap_or(natural[i]);
                    [f.uv[0], f.uv[1], f.uv[0] + s[0], f.uv[1] + s[1]]
                })
            };
            [rect(4), rect(5), rect(2), rect(0), rect(3), rect(1)]
        }
    }
}

fn pose_of(pivot: [f32; 3], parent: [f32; 3], rotation: [f32; 3]) -> PartPose {
    PartPose::offset_and_rotation(
        pivot[0] - parent[0],
        parent[1] - pivot[1],
        pivot[2] - parent[2],
        -rotation[0].to_radians(),
        rotation[1].to_radians(),
        -rotation[2].to_radians(),
    )
}

fn bake_bone(model: &GeoModel, bone: &Bone, parent: [f32; 3]) -> (String, ModelPart) {
    let [px, py, pz] = bone.pivot;
    let mut polygons = Vec::new();
    let mut children = Vec::new();
    for (i, cube) in bone.cubes.iter().enumerate() {
        let spun = cube.rotation != [0.0; 3];
        // A turned cube is its own child part, pivoting where the cube says.
        let [cx, cy, cz] = if spun { cube.pivot } else { bone.pivot };
        let origin = [
            cube.origin[0] - cx,
            cy - cube.origin[1] - cube.size[1],
            cube.origin[2] - cz,
        ];
        let faces = cube_polygons(
            origin,
            cube.size,
            cube.inflate.unwrap_or(bone.inflate),
            cube.mirror.unwrap_or(bone.mirror),
            face_rects(&cube.uv, cube.size),
            model.texture_size,
        );
        if spun {
            let pose = pose_of(cube.pivot, bone.pivot, cube.rotation);
            children.push((
                format!("{}#{i}", bone.name),
                ModelPart::new(faces, vec![], pose),
            ));
        } else {
            polygons.extend(faces);
        }
    }
    for child in model
        .bones
        .iter()
        .filter(|b| b.parent.as_deref() == Some(&bone.name))
    {
        children.push(bake_bone(model, child, bone.pivot));
    }
    let mut part = ModelPart::new(
        polygons,
        children,
        pose_of([px, py, pz], parent, bone.rotation),
    );
    part.skip_draw = bone.never_render;
    (bone.name.clone(), part)
}

/// The model's part tree at rest: a root with no faces, then each bone under its parent.
pub fn bake(model: &GeoModel) -> ModelPart {
    let roots = model.bones.iter().filter(|b| b.parent.is_none());
    let roots = roots.map(|b| bake_bone(model, b, [0.0; 3])).collect();
    ModelPart::new(vec![], roots, PartPose::ZERO)
}

impl GeoModel {
    /// The baked part tree, built on first use.
    pub fn part(&self) -> &ModelPart {
        self.baked.get_or_init(|| bake(self))
    }
}

/// Put every part back at rest, then move the animated bones. Rotations add to the bone's own,
/// positions move it, scales multiply.
pub fn pose(root: &mut ModelPart, bones: &HashMap<String, BoneTransform>) {
    root.reset_all_poses();
    let mut lookup = root.part_lookup_mut();
    for (name, t) in bones {
        let Some(p) = lookup.get_mut(name) else {
            continue;
        };
        p.offset_pos([t.position[0], -t.position[1], t.position[2]]);
        p.offset_rotation([
            -t.rotation[0].to_radians(),
            t.rotation[1].to_radians(),
            -t.rotation[2].to_radians(),
        ]);
        p.x_scale *= t.scale[0];
        p.y_scale *= t.scale[1];
        p.z_scale *= t.scale[2];
    }
}

/// An extra pass over the same posed model with another texture.
#[derive(Clone, Debug)]
pub struct GeoLayer {
    /// A sprite as `model_part` takes it: `mymod:entity/golem_glow`.
    pub texture: String,
    /// Draw full bright, ignoring light: a glowmask.
    pub unlit: bool,
    /// 0xRRGGBB tint.
    pub tint: u32,
}

impl GeoLayer {
    pub fn glowmask(texture: &str) -> Self {
        Self {
            texture: texture.to_owned(),
            unlit: true,
            tint: 0xFFFFFF,
        }
    }

    /// A lit pass, for overlays such as eyes, armour trim or a second skin.
    pub fn extra(texture: &str) -> Self {
        Self {
            unlit: false,
            ..Self::glowmask(texture)
        }
    }
}

fn draw_part(
    draw: &mut dyn BlockEntityDrawContext,
    part: &ModelPart,
    texture: &str,
    layers: &[GeoLayer],
) {
    draw.push();
    draw.scale([1.0, -1.0, -1.0]);
    if !draw.model_part(part, texture, 0xFFFFFF) {
        warn_once(texture, || format!("texture {texture} is unknown"));
    }
    for layer in layers {
        draw.unlit(layer.unlit);
        draw.model_part(part, &layer.texture, layer.tint);
    }
    draw.unlit(false);
    draw.pop();
}

fn animate(
    target: AnimTarget,
    make: fn() -> Vec<AnimationController>,
    age: f64,
    partial: f32,
    walk: f32,
) -> HashMap<String, BoneTransform> {
    with_manager(&target, make, |m| {
        m.update(age, partial, walk, &find_animation)
    })
}

fn loaded(id: &str) -> Option<Arc<GeoModel>> {
    let found = model(id);
    if found.is_none() {
        warn_once(id, || format!("model {id} is not loaded"));
    }
    found
}

/// Draws every entity of a type from a geo model. Register it with
/// `event.renderers.register("mymod:gecko".into(), Arc::new(GeoEntityRenderer::new(..)))`.
pub struct GeoEntityRenderer {
    model: String,
    texture: String,
    controllers: fn() -> Vec<AnimationController>,
    layers: Vec<GeoLayer>,
    scale: f32,
    custom: Option<fn(&mut ModelPart, &EntityRenderState)>,
}

impl GeoEntityRenderer {
    /// `model` is a geo file id (`mymod:gecko`), `texture` a sprite (`mymod:entity/gecko`),
    /// `controllers` makes one entity's controllers.
    pub fn new(model: &str, texture: &str, controllers: fn() -> Vec<AnimationController>) -> Self {
        Self {
            model: model.to_owned(),
            texture: texture.to_owned(),
            controllers,
            layers: Vec::new(),
            scale: 1.0,
            custom: None,
        }
    }

    pub fn layer(mut self, layer: GeoLayer) -> Self {
        self.layers.push(layer);
        self
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Adjust the posed bones each frame, after the animations: head tracking, say, from
    /// `state.living`'s `y_rot` and `x_rot`.
    pub fn custom_pose(mut self, f: fn(&mut ModelPart, &EntityRenderState)) -> Self {
        self.custom = Some(f);
        self
    }
}

impl EntityRenderer for GeoEntityRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> Result<(), String> {
        let Some(model) = loaded(&self.model) else {
            return Ok(());
        };
        let walk = entity.living.map_or(0.0, |l| l.walk_animation_speed);
        let bones = animate(
            AnimTarget::Entity(entity.id),
            self.controllers,
            f64::from(entity.age),
            entity.partial,
            walk,
        );
        let mut part = model.part().clone();
        pose(&mut part, &bones);
        if let Some(custom) = self.custom {
            custom(&mut part, entity);
        }
        let (yaw, scale) = entity
            .living
            .map_or((entity.yaw, 1.0), |l| (l.body_rot, l.scale * l.age_scale));
        draw.push();
        draw.rotate_about([0.0, 1.0, 0.0], -yaw, [0.0; 3]);
        draw.scale([self.scale * scale; 3]);
        draw_part(draw, &part, &self.texture, &self.layers);
        draw.pop();
        Ok(())
    }
}

/// Draws a block entity from a geo model: call [`GeoBlockRenderer::draw`] from `block_entity_submit`.
pub struct GeoBlockRenderer {
    model: String,
    texture: String,
    controllers: fn() -> Vec<AnimationController>,
    layers: Vec<GeoLayer>,
}

impl GeoBlockRenderer {
    pub fn new(model: &str, texture: &str, controllers: fn() -> Vec<AnimationController>) -> Self {
        Self {
            model: model.to_owned(),
            texture: texture.to_owned(),
            controllers,
            layers: Vec::new(),
        }
    }

    pub fn layer(mut self, layer: GeoLayer) -> Self {
        self.layers.push(layer);
        self
    }

    /// Draw the block entity at `pos`, its model centred on the block and turned `yaw` degrees.
    /// False when the model is not loaded.
    pub fn draw(&self, pos: [i32; 3], yaw: f32, draw: &mut dyn BlockEntityDrawContext) -> bool {
        let Some(model) = loaded(&self.model) else {
            return false;
        };
        let bones = animate(
            AnimTarget::Block(pos),
            self.controllers,
            draw.animation_time(),
            draw.partial(),
            0.0,
        );
        let mut part = model.part().clone();
        pose(&mut part, &bones);
        draw.push();
        draw.translate([0.5, 0.0, 0.5]);
        draw.rotate_about([0.0, 1.0, 0.0], -yaw, [0.0; 3]);
        draw_part(draw, &part, &self.texture, &self.layers);
        draw.pop();
        true
    }
}

/// A quad's UVs as `SpecialModelQuad` takes them: fractions (0 to 1) of the sprite, which is what
/// `ModelVertex` already holds. (Read as 0 to 16 in a first draft, an item showed the whole atlas.)
fn item_uv(poly: &ModelPolygon) -> [[f32; 2]; 4] {
    poly.vertices.map(|v| [v.u, v.v])
}

/// One baked bone of an item model: its faces, in blocks from the bone's pivot, and its children.
struct ItemNode {
    geometry: Option<SpecialModelGeometry>,
    children: Vec<ItemNode>,
}

fn bake_item_node(
    part: &ModelPart,
    sprite: &str,
    ctx: &dyn SpecialModelBakeContext,
) -> Result<ItemNode, String> {
    let quads: Vec<_> = part
        .polygons
        .iter()
        .map(|poly| {
            // Model frame to item space: (x, y, z) -> (x, -y, -z), texels to blocks.
            let positions = poly
                .vertices
                .map(|v| [v.pos[0] / 16.0, -v.pos[1] / 16.0, -v.pos[2] / 16.0]);
            SpecialModelQuad::new(positions, item_uv(poly), sprite)
        })
        .collect();
    Ok(ItemNode {
        geometry: if quads.is_empty() {
            None
        } else {
            Some(ctx.bake_geometry(&quads)?)
        },
        children: part
            .children()
            .map(|(_, child)| bake_item_node(child, sprite, ctx))
            .collect::<Result<_, _>>()?,
    })
}

/// A bone's local transform in item space as a row-major 3x4: the model-frame pose
/// (translate, then rotate about z, y, x, then scale), conjugated by the frame flip (1, -1, -1).
fn item_transform(p: &ModelPart) -> [f32; 12] {
    let (sx, cx) = p.x_rot.sin_cos();
    let (sy, cy) = p.y_rot.sin_cos();
    let (sz, cz) = p.z_rot.sin_cos();
    // R = Rz * Ry * Rx
    let r = [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ];
    let scale = [p.x_scale, p.y_scale, p.z_scale];
    let t = [p.x / 16.0, p.y / 16.0, p.z / 16.0];
    let flip = [1.0, -1.0, -1.0];
    let mut out = [0.0; 12];
    for i in 0..3 {
        for j in 0..3 {
            out[i * 4 + j] = flip[i] * r[i][j] * scale[j] * flip[j];
        }
        out[i * 4 + 3] = flip[i] * t[i];
    }
    out
}

fn submit_item_node(
    node: &ItemNode,
    posed: &ModelPart,
    collector: &mut SpecialModelCollector<'_>,
) -> Result<(), String> {
    collector.with_pose(item_transform(posed), |c| {
        if let Some(g) = &node.geometry {
            c.submit_model(
                g,
                SpecialModelTints::Untinted,
                SpecialModelSubmitOptions::default(),
            )?;
        }
        for (child, (_, posed)) in node.children.iter().zip(posed.children()) {
            submit_item_node(child, posed, c)?;
        }
        Ok(())
    })
}

struct GeoItem {
    model: Arc<GeoModel>,
    root: ItemNode,
    controllers: fn() -> Vec<AnimationController>,
}

impl SpecialModelRenderer for GeoItem {
    type Argument = u32;

    fn extract_argument(
        &self,
        host: &dyn mod_api::ClientHost,
        stack: &SpecialModelStack<'_>,
    ) -> u32 {
        stack.item().registry_id(host).unwrap_or(0)
    }

    fn submit(
        &self,
        item: &u32,
        context: &SpecialModelContext,
        collector: &mut SpecialModelCollector<'_>,
    ) -> Result<(), String> {
        let age = context.game_time.unwrap_or(0) as f64 + f64::from(context.partial_tick);
        let bones = animate(
            AnimTarget::Item(*item),
            self.controllers,
            age,
            context.partial_tick,
            0.0,
        );
        let mut part = self.model.part().clone();
        pose(&mut part, &bones);
        // Centre the model on the block's x and z; the root part itself has no pose.
        let centre = [1.0, 0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.5];
        collector.with_pose(centre, |c| {
            for (node, (_, posed)) in self.root.children.iter().zip(part.children()) {
                submit_item_node(node, posed, c)?;
            }
            Ok(())
        })
    }
}

/// The factory for a `minecraft:special` item model of `type` your mod picks. Register it with
/// `event.renderers.register(Identifier::parse("mymod:geo").unwrap(), geckolib::geo_item_factory(controllers))`
/// and point the item definition at it with `{"type": "mymod:geo", "model": "mymod:gecko",
/// "texture": "mymod:item/gecko"}`. The texture must be in the item or block atlas.
pub fn geo_item_factory(controllers: fn() -> Vec<AnimationController>) -> SpecialModelFactory {
    SpecialModelFactory::new(
        |fields| {
            let config: mod_api::serde_json::Value = fields.decode()?;
            let field = |name: &str| {
                config
                    .get(name)
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
                    .ok_or(format!("missing {name:?}"))
            };
            Ok((field("model")?, field("texture")?))
        },
        move |(id, texture): (String, String), ctx| {
            let model =
                model_for_bake(&id).ok_or_else(|| format!("geo model {id} is not loaded"))?;
            let tree = model.part();
            // The tree's root has no faces and no pose: submit does its children directly.
            let root = bake_item_node(tree, &texture, ctx)?;
            Ok(GeoItem {
                model: model.clone(),
                root,
                controllers,
            })
        },
    )
}

/// An armour model worn over a living entity: an entity layer for the player or a mob type.
/// Bones named `head`, `body`, `right_arm`, `left_arm`, `right_leg` and `left_leg` copy the
/// rotation of the same-named part of the body they sit on.
pub struct GeoArmorRenderer {
    model: String,
    texture: String,
    worn: fn(&EntityRenderState) -> bool,
}

impl GeoArmorRenderer {
    /// `worn` says whether this entity wears the armour: a layer sees no equipment, so keep
    /// what you need in a hook (by `EntityRenderState::id`).
    pub fn new(model: &str, texture: &str, worn: fn(&EntityRenderState) -> bool) -> Self {
        Self {
            model: model.to_owned(),
            texture: texture.to_owned(),
            worn,
        }
    }
}

impl EntityRenderLayer for GeoArmorRenderer {
    fn submit(
        &self,
        entity: &EntityRenderState,
        body: Option<&dyn FrameModel>,
        draw: &mut dyn BlockEntityDrawContext,
        _stock: &mut dyn StockLayerDraw,
    ) -> Result<(), String> {
        if !(self.worn)(entity) {
            return Ok(());
        }
        let Some(model) = loaded(&self.model) else {
            return Ok(());
        };
        let mut part = model.part().clone();
        part.reset_all_poses();
        if let Some(body) = body {
            let mut lookup = part.part_lookup_mut();
            for name in [
                "head",
                "body",
                "right_arm",
                "left_arm",
                "right_leg",
                "left_leg",
            ] {
                if let (Some(from), Some(to)) = (body.part(name), lookup.get_mut(name)) {
                    to.offset_rotation([
                        from.local_pose[3],
                        from.local_pose[4],
                        from.local_pose[5],
                    ]);
                    to.visible = from.visible;
                }
            }
        }
        draw_part(draw, &part, &self.texture, &[]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::parse_geo;

    const GEO: &str = r#"{"minecraft:geometry":[{"description":{"texture_width":64,"texture_height":32},"bones":[
      {"name":"root","pivot":[0,0,0]},
      {"name":"arm","parent":"root","pivot":[5,22,0],"rotation":[90,0,0],"mirror":true,
       "cubes":[{"origin":[5,12,-2],"size":[4,12,4],"uv":[40,16]},
                {"origin":[0,0,0],"size":[1,1,1],"pivot":[0,1,0],"rotation":[0,0,45],
                 "uv":{"north":{"uv":[0,0]},"up":{"uv":[2,0],"uv_size":[1,1]}}}]}]}]}"#;

    fn part() -> ModelPart {
        bake(&parse_geo("t", GEO.as_bytes()).unwrap())
    }

    #[test]
    fn bakes_a_tree_with_converted_poses() {
        let root = part();
        let arm = root.get_child("root").unwrap().get_child("arm").unwrap();
        // pivot (5, 22, 0) -> model (5, -22, 0); rotation x flips sign.
        assert_eq!(
            (
                arm.initial_pose().x,
                arm.initial_pose().y,
                arm.initial_pose().z
            ),
            (5.0, -22.0, 0.0)
        );
        assert!((arm.initial_pose().x_rot + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(arm.polygons.len(), 6); // the box cube; the turned cube is its own child
        let spun = arm.get_child("arm#1").unwrap();
        assert_eq!(spun.polygons.len(), 2); // only north and up have uv
        // pivot (0, 1, 0) under bone pivot (5, 22, 0): offset (-5, 21, 0).
        assert_eq!((spun.initial_pose().x, spun.initial_pose().y), (-5.0, 21.0));
    }

    #[test]
    fn box_uv_matches_vanilla_layout_and_mirror_swaps_sides() {
        let arm = part()
            .get_child("root")
            .unwrap()
            .get_child("arm")
            .unwrap()
            .clone();
        let top = &arm.polygons[0]; // model-frame down face = geo top
        // The box is mirrored, so its corners run in reverse: index 1 is the unmirrored corner 2.
        let [u, v] = [top.vertices[1].u * 64.0, top.vertices[1].v * 32.0];
        assert_eq!((u, v), (44.0, 20.0)); // (u + d, v + d)
        assert_eq!(top.normal, [0.0, -1.0, 0.0]);
        // Mirrored: the west face (index 2) points +x and its corners are reversed.
        assert_eq!(arm.polygons[2].normal, [1.0, 0.0, 0.0]);
    }

    #[test]
    fn pose_adds_animation_to_rest_pose() {
        let mut root = part();
        let t = BoneTransform {
            rotation: [90.0, 0.0, 0.0],
            position: [1.0, 2.0, 3.0],
            scale: [2.0, 1.0, 1.0],
        };
        pose(
            &mut root,
            &HashMap::from([("arm".to_string(), t), ("nope".to_string(), t)]),
        );
        let arm = root.get_child("root").unwrap().get_child("arm").unwrap();
        // Rest is -90 degrees (the x sign flips in the model frame); +90 more animated is -90 more.
        assert!((arm.x_rot + std::f32::consts::PI).abs() < 1e-5);
        assert_eq!((arm.x, arm.y, arm.z, arm.x_scale), (6.0, -24.0, 3.0, 2.0));
        pose(&mut root, &HashMap::new());
        let arm = root.get_child("root").unwrap().get_child("arm").unwrap();
        assert_eq!((arm.x, arm.y, arm.x_scale), (5.0, -22.0, 1.0));
    }

    #[test]
    fn item_quads_use_sprite_fractions_not_sixteenths() {
        let arm = part()
            .get_child("root")
            .unwrap()
            .get_child("arm")
            .unwrap()
            .clone();
        let uv = item_uv(&arm.polygons[0]); // the box's top face: u 44..52 of 64, v 16..20 of 32
        assert!(uv.iter().flatten().all(|c| (0.0..=1.0).contains(c)));
        assert!(uv.contains(&[44.0 / 64.0, 20.0 / 32.0]));
    }

    #[test]
    fn item_transform_is_identity_for_the_rest_pose_without_rotation() {
        let p = ModelPart::new(vec![], vec![], PartPose::offset(16.0, 32.0, 0.0));
        let t = item_transform(&p);
        assert_eq!(
            t,
            [1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -2.0, 0.0, 0.0, 1.0, 0.0]
        );
    }
}
