// Based on EA's W3DModelDraw.cpp, W3DAssetManager.cpp, assetmgr.cpp,
// htree.cpp, hlod.cpp, animobj.cpp, rendobj.cpp, matrix3d.cpp and .h,
// quat.h and W3DBridgeBuffer.cpp; see reference/w3d.json and
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The art's pristine bones: where a model's named bones sit in its base
//! pose, which game logic reads for spawn points, exits, parking places
//! and riders; and the width of bridges' models.
//!
//! The original computes them with the x87 unit at 24-bit precision
//! (`setFPMode`), so each operation rounds to single precision and the
//! single-precision arithmetic here, in the same order, matches it.
pub mod object_crc;

use crate::module::ModuleState;
use crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION;
use crate::object::{NewObjectContext, ObjectList};

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
use iron_dunes_data::module::{
    ModelConditionInfo, ModuleData, W3DModelDrawModuleData, MODEL_CONDITION_NAMES,
};
use iron_dunes_data::thing::WEAPON_SET_NAMES;
use iron_dunes_formats::w3d::{self, HLod, Hierarchy, Item, MotionChannel, Pivot, W3D_VERSION_3_0};
use std::collections::HashMap;
use std::io;

/// `Matrix3D`: three rows of a 3x4 transform, the last column the
/// translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix3D(pub [[f32; 4]; 3]);

impl Matrix3D {
    pub const IDENTITY: Self = Self([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);

    /// `Matrix3D::Multiply` (its x87 assembly) and `Matrix3D::mul`: each
    /// element sums the row's products left to right, then the
    /// translation.
    pub fn multiply(a: &Self, b: &Self) -> Self {
        let (a, b) = (&a.0, &b.0);
        let mut out = [[0.0; 4]; 3];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
                if j == 3 {
                    *cell += a[i][3];
                }
            }
        }
        Self(out)
    }

    /// `Matrix3D::Transform_Vector`: a point through the rotation, summed
    /// left to right, then the translation.
    pub fn transform_vector(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2] + m[i][3])
    }

    /// `Build_Matrix3D` of a quaternion, x, y, z, w; no translation.
    pub fn from_quaternion(q: [f32; 4]) -> Self {
        Self([
            [
                1.0 - 2.0 * (q[1] * q[1] + q[2] * q[2]),
                2.0 * (q[0] * q[1] - q[2] * q[3]),
                2.0 * (q[2] * q[0] + q[1] * q[3]),
                0.0,
            ],
            [
                2.0 * (q[0] * q[1] + q[2] * q[3]),
                1.0 - 2.0 * (q[2] * q[2] + q[0] * q[0]),
                2.0 * (q[1] * q[2] - q[0] * q[3]),
                0.0,
            ],
            [
                2.0 * (q[2] * q[0] - q[1] * q[3]),
                2.0 * (q[1] * q[2] + q[0] * q[3]),
                1.0 - 2.0 * (q[1] * q[1] + q[0] * q[0]),
                0.0,
            ],
        ])
    }

    /// `Matrix3D::Translate`: post-multiplies by a translation.
    pub fn translate(&mut self, t: [f32; 3]) {
        for row in &mut self.0 {
            row[3] += row[0] * t[0] + row[1] * t[1] + row[2] * t[2];
        }
    }

    /// `Matrix3D::postMul` (without a temporary matrix).
    pub fn post_mul(&mut self, that: &Self) {
        let b = &that.0;
        for row in &mut self.0 {
            let sub = |j: usize| row[0] * b[0][j] + row[1] * b[1][j] + row[2] * b[2][j];
            let (x, y, z, w) = (sub(0), sub(1), sub(2), sub(3));
            row[0] = x;
            row[1] = y;
            row[2] = z;
            row[3] += w;
        }
    }

    /// `Matrix3D::Scale` of the rotation, uniformly.
    pub fn scale(&mut self, s: f32) {
        for row in &mut self.0 {
            for cell in &mut row[..3] {
                *cell *= s;
            }
        }
    }

    /// `In_Place_Pre_Rotate_X`, `_Y` and `_Z`: the rotation part
    /// pre-multiplied by a rotation about the axis (single precision
    /// `cosf` and `sinf`); the translation stays.
    pub fn pre_rotate_x(&mut self, theta: f32) {
        let (c, s) = (theta.cos(), theta.sin());
        for j in 0..3 {
            let (a, b) = (self.0[1][j], self.0[2][j]);
            self.0[1][j] = c * a - s * b;
            self.0[2][j] = s * a + c * b;
        }
    }

    /// `Matrix3D::Pre_Rotate_Y`, the translation rotated with the rest.
    pub fn pre_rotate_y_all(&mut self, theta: f32) {
        let (c, s) = (theta.cos(), theta.sin());
        for j in 0..4 {
            let (a, b) = (self.0[0][j], self.0[2][j]);
            self.0[0][j] = c * a + s * b;
            self.0[2][j] = -s * a + c * b;
        }
    }

    /// `Matrix3D::Pre_Rotate_Z`, the translation rotated with the rest.
    pub fn pre_rotate_z_all(&mut self, theta: f32) {
        let (c, s) = (theta.cos(), theta.sin());
        for j in 0..4 {
            let (a, b) = (self.0[0][j], self.0[1][j]);
            self.0[0][j] = c * a - s * b;
            self.0[1][j] = s * a + c * b;
        }
    }

    pub fn pre_rotate_y(&mut self, theta: f32) {
        let (c, s) = (theta.cos(), theta.sin());
        for j in 0..3 {
            let (a, b) = (self.0[0][j], self.0[2][j]);
            self.0[0][j] = c * a + s * b;
            self.0[2][j] = -s * a + c * b;
        }
    }

    pub fn pre_rotate_z(&mut self, theta: f32) {
        let (c, s) = (theta.cos(), theta.sin());
        for j in 0..3 {
            let (a, b) = (self.0[0][j], self.0[1][j]);
            self.0[0][j] = c * a - s * b;
            self.0[1][j] = s * a + c * b;
        }
    }

    pub fn translation(&self) -> [f32; 3] {
        [self.0[0][3], self.0[1][3], self.0[2][3]]
    }

    /// `Get_Z_Rotation`: a double `atan2`, rounded to single precision.
    pub fn z_rotation(&self) -> f32 {
        f64::from(self.0[1][0]).atan2(f64::from(self.0[0][0])) as f32
    }
}

/// `HTreeClass::read_pivots`' base transform: the translation, then the
/// rotation.
fn base_transform(pivot: &Pivot) -> Matrix3D {
    let mut m = Matrix3D::IDENTITY;
    m.translate(pivot.translation);
    m.post_mul(&Matrix3D::from_quaternion(pivot.rotation));
    m
}

/// `HTreeClass::Base_Update`: the root pivot takes the root transform,
/// each other its parent's times its base transform, in pivot order.
/// `scale`, unless 1, is `HTreeClass::Scale` of a scaled copy: each
/// translation times it.
pub fn base_pose(
    tree: &Hierarchy,
    root: &Matrix3D,
    scale: Option<f32>,
) -> io::Result<Vec<Matrix3D>> {
    pose(tree, root, scale, None)
}

/// `HTreeClass::Anim_Update` at a whole frame: as the base pose, then
/// each pivot the animation covers (below its hierarchy's pivot count)
/// translated by its motion (times the scaled copy's scale) and turned
/// by its orientation.
pub fn anim_pose(
    tree: &Hierarchy,
    root: &Matrix3D,
    scale: Option<f32>,
    anim: &Animation,
    frame: i32,
) -> io::Result<Vec<Matrix3D>> {
    pose(tree, root, scale, Some((anim, frame)))
}

fn pose(
    tree: &Hierarchy,
    root: &Matrix3D,
    scale: Option<f32>,
    anim: Option<(&Animation, i32)>,
) -> io::Result<Vec<Matrix3D>> {
    let mut out: Vec<Matrix3D> = Vec::with_capacity(tree.pivots.len());
    for (i, pivot) in tree.pivots.iter().enumerate() {
        let mut base = base_transform(pivot);
        if let Some(s) = scale {
            for row in &mut base.0 {
                row[3] *= s;
            }
        }
        if i == 0 {
            out.push(*root);
            continue;
        }
        let parent = pivot.parent.filter(|&p| p < i).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "a pivot before its parent")
        })?;
        let mut m = Matrix3D::multiply(&out[parent], &base);
        if let Some((anim, frame)) = anim.filter(|(a, _)| i < a.num_pivots) {
            let motion = &anim.motion[i];
            let factor = scale.unwrap_or(1.0);
            m.translate(motion.translation(frame).map(|t| t * factor));
            m.post_mul(&Matrix3D::from_quaternion(motion.orientation(frame)?));
        }
        out.push(m);
    }
    Ok(out)
}

/// The `PRISTINE_BONE_POS_IN_FINAL_FRAME` state flag.
const PRISTINE_BONE_POS_IN_FINAL_FRAME: u32 = 1 << 4;

/// `ANIM_CHANNEL_X`, `Y` and `Z`.
const ANIM_CHANNEL_X: u16 = 0;
const ANIM_CHANNEL_Y: u16 = 1;
const ANIM_CHANNEL_Z: u16 = 2;

/// An `HRawAnimClass` registered: its frames and its hierarchy's pivot
/// count (`Get_Num_Pivots`), and each pivot's motion channels.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub num_frames: u32,
    pub num_pivots: usize,
    pub motion: Vec<NodeMotion>,
}

/// `NodeMotionStruct`'s translation and orientation channels, the last
/// of each type for the pivot (`add_channel`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeMotion {
    pub x: Option<MotionChannel>,
    pub y: Option<MotionChannel>,
    pub z: Option<MotionChannel>,
    pub q: Option<MotionChannel>,
}

/// `MotionChannelClass::Get_Vector`'s first value: outside its frames, 0.
fn channel_value(channel: &MotionChannel, frame: i32) -> f32 {
    let (first, last) = (
        i32::from(channel.first_frame),
        i32::from(channel.last_frame),
    );
    if frame < first || frame > last {
        return 0.0;
    }
    channel.data[(frame - first) as usize * usize::from(channel.vector_len)]
}

impl NodeMotion {
    /// `HRawAnimClass::Get_Translation` at a whole frame (no blend): none
    /// without channels, else each channel's value.
    fn translation(&self, frame: i32) -> [f32; 3] {
        [&self.x, &self.y, &self.z].map(|c| c.as_ref().map_or(0.0, |c| channel_value(c, frame)))
    }

    /// `HRawAnimClass::Get_Orientation` at a whole frame (no blend), with
    /// `Get_Vector_As_Quat`: the identity without a channel or outside its
    /// frames. A channel of fewer than four values is not ported.
    fn orientation(&self, frame: i32) -> io::Result<[f32; 4]> {
        let Some(q) = &self.q else {
            return Ok([0.0, 0.0, 0.0, 1.0]);
        };
        if q.vector_len < 4 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "an orientation channel of fewer than four values is not ported",
            ));
        }
        let (first, last) = (i32::from(q.first_frame), i32::from(q.last_frame));
        if frame < first || frame > last {
            return Ok([0.0, 0.0, 0.0, 1.0]);
        }
        let at = (frame - first) as usize * usize::from(q.vector_len);
        Ok([q.data[at], q.data[at + 1], q.data[at + 2], q.data[at + 3]])
    }
}

/// Reads a file by name from the game's file system, if it is there.
pub type Loader = dyn FnMut(&[u8]) -> io::Result<Option<Vec<u8>>>;

/// What the asset manager has loaded: HLods and hierarchy trees by name
/// (its prototypes; the first of a name wins), and the files it has
/// tried. `load` reads `Art\W3D\<name>` from the file system, if there.
pub struct ArtLibrary {
    load: Box<Loader>,
    /// Raw animations by their upper-case `hierarchy.animation` names;
    /// compressed and morph ones' names map to `None` (not ported).
    anims: HashMap<Vec<u8>, Option<Animation>>,
    /// `GlobalData`'s `StandardPublicBone`s.
    pub standard_public_bones: Vec<Vec<u8>>,
    /// The `NIGHT` and `SNOW` model conditions a new drawable takes:
    /// `GlobalData`'s time of day (the map's lighting sets it) and weather
    /// (the map's world dictionary may), each if models are forced to
    /// follow it. See [`time_and_weather`].
    pub time_and_weather: u128,
    tried: HashMap<Vec<u8>, ()>,
    hlods: HashMap<Vec<u8>, HLod>,
    trees: HashMap<Vec<u8>, Hierarchy>,
    /// Meshes' vertices by their upper-case full names.
    meshes: HashMap<Vec<u8>, Vec<[f32; 3]>>,
    /// Each model's pristine bones by its upper-case name, scale and
    /// public bone names.
    bones: HashMap<BonesKey, PristineBones>,
    /// The bones cached from a sub-object on the root bone, by model's
    /// upper-case name: `findPristineBone` finds them with an index of 0.
    root_sub_objects: HashMap<Vec<u8>, Vec<Vec<u8>>>,
}

/// A model's pristine bones, lower-case names in the order they were
/// found, each in the model's space.
pub type PristineBones = Vec<(Vec<u8>, Matrix3D)>;

/// A model's upper-case name, its scale's bits, its pose's animation
/// (upper-case) and whether in its final frame, and its public bone
/// names.
type BonesKey = (Vec<u8>, u32, Option<(Vec<u8>, bool)>, Vec<Vec<u8>>);

impl ArtLibrary {
    pub fn new(load: impl FnMut(&[u8]) -> io::Result<Option<Vec<u8>>> + 'static) -> Self {
        Self {
            load: Box::new(load),
            anims: HashMap::new(),
            standard_public_bones: Vec::new(),
            time_and_weather: 0,
            tried: HashMap::new(),
            hlods: HashMap::new(),
            trees: HashMap::new(),
            meshes: HashMap::new(),
            bones: HashMap::new(),
            root_sub_objects: HashMap::new(),
        }
    }

    /// No art at all: every model is missing, so has no bones.
    pub fn empty() -> Self {
        Self::new(|_| Ok(None))
    }

    /// `Load_3D_Assets` of `<name>.w3d` (a name with a period loads the
    /// file before it), once.
    fn load_file(&mut self, name: &[u8]) -> io::Result<()> {
        let stem = name.split(|&b| b == b'.').next().unwrap_or(name);
        self.load_stem(stem)
    }

    /// `Load_3D_Assets` of `<stem>.w3d`, once: its hierarchies, HLods and
    /// animations in file order, the first of a name kept. A raw
    /// animation (`HRawAnimClass::Load_W3D`) needs its hierarchy, loaded
    /// on demand, for its pivot count; channels for pivots past it are
    /// dropped, and before version 3.0 each channel's pivot is one more.
    fn load_stem(&mut self, stem: &[u8]) -> io::Result<()> {
        let mut file = b"Art\\W3D\\".to_vec();
        file.extend(stem);
        file.extend(b".w3d");
        let key = file.to_ascii_lowercase();
        if self.tried.insert(key, ()).is_some() {
            return Ok(());
        }
        let Some(data) = (self.load)(&file)? else {
            return Ok(());
        };
        let parsed = w3d::read(&data)?;
        for item in parsed.items {
            match item {
                Item::Hierarchy(tree) => {
                    self.trees
                        .entry(tree.name.to_ascii_uppercase())
                        .or_insert(tree);
                }
                Item::HLod(hlod) => {
                    self.hlods
                        .entry(hlod.name.to_ascii_uppercase())
                        .or_insert(hlod);
                }
                Item::RawAnimation(raw) => {
                    let Some(tree) = self.tree(&raw.hierarchy_name)? else {
                        continue;
                    };
                    let num_pivots = tree.pivots.len();
                    let mut motion = vec![NodeMotion::default(); num_pivots];
                    for mut channel in raw.channels.iter().cloned() {
                        if raw.version < W3D_VERSION_3_0 {
                            channel.pivot = channel.pivot.wrapping_add(1);
                        }
                        let Some(node) = motion.get_mut(usize::from(channel.pivot)) else {
                            continue;
                        };
                        match channel.kind {
                            ANIM_CHANNEL_X => node.x = Some(channel),
                            ANIM_CHANNEL_Y => node.y = Some(channel),
                            ANIM_CHANNEL_Z => node.z = Some(channel),
                            w3d::ANIM_CHANNEL_Q => node.q = Some(channel),
                            _ => {}
                        }
                    }
                    let anim = Animation {
                        num_frames: raw.num_frames,
                        num_pivots,
                        motion,
                    };
                    self.anims
                        .entry(raw.full_name().to_ascii_uppercase())
                        .or_insert(Some(anim));
                }
                Item::OtherAnimation(name) => {
                    self.anims.entry(name.to_ascii_uppercase()).or_insert(None);
                }
                Item::Mesh(mesh) => {
                    self.meshes
                        .entry(mesh.name.to_ascii_uppercase())
                        .or_insert(mesh.vertices);
                }
            }
        }
        Ok(())
    }

    /// `WW3DAssetManager::Get_HAnim`, loading `<after the period>.w3d` on
    /// demand; a name without a period has none. A compressed or morph
    /// animation is not ported.
    fn anim(&mut self, name: &[u8]) -> io::Result<Option<&Animation>> {
        let key = name.to_ascii_uppercase();
        if !self.anims.contains_key(&key) {
            let Some(dot) = name.iter().position(|&b| b == b'.') else {
                return Ok(None);
            };
            self.load_stem(&name[dot + 1..])?;
        }
        match self.anims.get(&key) {
            Some(Some(anim)) => Ok(Some(anim)),
            Some(None) => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a compressed or morph animation's pristine bones are not ported",
            )),
            None => Ok(None),
        }
    }

    /// `WW3DAssetManager::Get_HTree`, loading on demand.
    fn tree(&mut self, name: &[u8]) -> io::Result<Option<&Hierarchy>> {
        let key = name.to_ascii_uppercase();
        if !self.trees.contains_key(&key) {
            self.load_file(name)?;
        }
        Ok(self.trees.get(&key))
    }

    /// Whether `Create_Render_Obj` finds a prototype of the name, an HLod
    /// or a mesh, loading its file on demand.
    fn has_render_obj(&mut self, name: &[u8]) -> io::Result<bool> {
        let key = name.to_ascii_uppercase();
        if !self.hlods.contains_key(&key) && !self.meshes.contains_key(&key) {
            self.load_file(name)?;
        }
        Ok(self.hlods.contains_key(&key) || self.meshes.contains_key(&key))
    }

    /// `W3DBridge::load`'s width of a bridge's model, its lowest and
    /// highest y: the model's sub-objects (each level of detail's, then
    /// the aggregates', those that are made) whose names begin with
    /// `<model>.BRIDGE_LEFT`, ignoring case, are matched in turn, each
    /// match then the name to begin with, and the last gives the left
    /// mesh's name and its bone's transform in the base pose; without
    /// one the name is used as is, untransformed. The left mesh's
    /// vertices, transformed, give the extent. `None` if the model or
    /// its left mesh is missing, as the original then has no bridge.
    pub fn bridge_width(&mut self, model: &[u8]) -> io::Result<Option<[f32; 2]>> {
        if !self.has_render_obj(model)? {
            return Ok(None);
        }
        let mut left = model.to_vec();
        left.extend(b".BRIDGE_LEFT");
        let mut transform = Matrix3D::IDENTITY;
        if let Some(hlod) = self.hlods.get(&model.to_ascii_uppercase()).cloned() {
            let tree = match hlod.hierarchy_name.is_empty() {
                true => None,
                false => self.tree(&hlod.hierarchy_name)?.cloned(),
            };
            let Some(tree) = tree else {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "a bridge model without a hierarchy is not ported",
                ));
            };
            let pose = base_pose(&tree, &Matrix3D::IDENTITY, None)?;
            for sub in hlod.lods.iter().flatten().chain(&hlod.aggregates) {
                if !self.has_render_obj(&sub.name)? {
                    continue;
                }
                let prefix = sub.name.get(..left.len());
                if prefix.is_some_and(|p| p.eq_ignore_ascii_case(&left)) {
                    transform = *pose.get(sub.bone_index as usize).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "a sub-object past the bones")
                    })?;
                    left = sub.name.clone();
                }
            }
        }
        if !self.has_render_obj(&left)? {
            return Ok(None);
        }
        let Some(vertices) = self.meshes.get(&left.to_ascii_uppercase()) else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a bridge's left piece that is not a mesh is not ported",
            ));
        };
        let (mut min_y, mut max_y) = (f32::MAX, -f32::MAX);
        for &v in vertices {
            let y = transform.transform_vector(v)[1];
            if min_y > y {
                min_y = y;
            }
            if y > max_y {
                max_y = y;
            }
        }
        Ok(Some([min_y, max_y]))
    }

    /// `ModelConditionInfo::validateCachedBones` for a state with no
    /// animation: the model made at `scale` (a scaled copy only beyond
    /// the asset manager's epsilon) in its base pose under a transform
    /// scaled by it, then each public bone name (the standard ones, then
    /// the state's) and its numbered variants, `name01` up, as
    /// `doSingleBoneName` caches them. A missing model, or one with no
    /// hierarchy, has none. A name found only as a sub-object is not
    /// ported.
    pub fn pristine_bones<'n>(
        &mut self,
        model: &[u8],
        scale: f32,
        anim: Option<(&[u8], bool)>,
        names: impl IntoIterator<Item = &'n [u8]>,
    ) -> io::Result<&PristineBones> {
        let names: Vec<Vec<u8>> = names.into_iter().map(<[u8]>::to_vec).collect();
        let anim = anim.map(|(name, last)| (name.to_ascii_uppercase(), last));
        let key = (model.to_ascii_uppercase(), scale.to_bits(), anim, names);
        if !self.bones.contains_key(&key) {
            let anim = key.2.as_ref().map(|(n, last)| (n.as_slice(), *last));
            let bones = self.compute_bones(model, scale, anim, key.3.iter().map(Vec::as_slice))?;
            self.bones.insert(key.clone(), bones);
        }
        Ok(&self.bones[&key])
    }

    fn compute_bones<'n>(
        &mut self,
        model: &[u8],
        scale: f32,
        anim: Option<(&[u8], bool)>,
        names: impl IntoIterator<Item = &'n [u8]>,
    ) -> io::Result<PristineBones> {
        let mut bones = PristineBones::new();
        if model.is_empty() {
            return Ok(bones);
        }
        let upper = model.to_ascii_uppercase();
        if !self.hlods.contains_key(&upper) {
            self.load_file(model)?;
        }
        let Some(hlod) = self.hlods.get(&upper).cloned() else {
            return Ok(bones);
        };
        let tree = if hlod.hierarchy_name.is_empty() {
            None
        } else {
            self.tree(&hlod.hierarchy_name)?.cloned()
        };
        let Some(tree) = tree else {
            return Ok(bones);
        };
        let really_scale = (scale - 1.0).abs() > 0.01;
        let mut root = Matrix3D::IDENTITY;
        root.scale(scale);
        // The state's animation, if found, at its first or last frame.
        let anim = match anim {
            Some((name, last)) => self.anim(name)?.cloned().map(|a| (a, last)),
            None => None,
        };
        let scaled = really_scale.then_some(scale);
        let pose = match &anim {
            Some((a, last)) => {
                let frame = if *last { a.num_frames as i32 - 1 } else { 0 };
                anim_pose(&tree, &root, scaled, a, frame)?
            }
            None => base_pose(&tree, &root, scaled)?,
        };
        let find = |name: &[u8]| {
            tree.pivots
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(name))
                .filter(|&i| i != 0)
        };
        // `Get_Sub_Object_By_Name`, its transform being its bone's.
        let sub_object = |name: &[u8]| {
            hlod.lods
                .iter()
                .flatten()
                .chain(&hlod.aggregates)
                .find(|s| {
                    let suffix = match s.name.iter().position(|&b| b == b'.') {
                        Some(dot) => &s.name[dot + 1..],
                        None => &s.name[..],
                    };
                    s.name.eq_ignore_ascii_case(name) || suffix.eq_ignore_ascii_case(name)
                })
                .map(|s| s.bone_index as usize)
        };
        let mut root_sub_objects = Vec::new();
        for name in names {
            if name.is_empty() || name.eq_ignore_ascii_case(b"None") {
                continue;
            }
            let lower = name.to_ascii_lowercase();
            let mut found = false;
            let add = |bones: &mut PristineBones, name: Vec<u8>, m: Matrix3D| match bones
                .iter_mut()
                .find(|(n, _)| *n == name)
            {
                Some(entry) => entry.1 = m,
                None => bones.push((name, m)),
            };
            if let Some(i) = find(&lower) {
                add(&mut bones, lower.clone(), pose[i]);
                found = true;
            }
            for n in 1..=99 {
                let numbered = format!("{}{n:02}", String::from_utf8_lossy(&lower)).into_bytes();
                let Some(i) = find(&numbered) else {
                    break;
                };
                add(&mut bones, numbered, pose[i]);
                found = true;
            }
            if !found {
                let mut wanted = vec![lower.clone()];
                wanted
                    .extend((1..=99).map(|n| {
                        format!("{}{n:02}", String::from_utf8_lossy(&lower)).into_bytes()
                    }));
                for (at, name) in wanted.into_iter().enumerate() {
                    let Some(bone) = sub_object(&name) else {
                        if at == 0 {
                            continue;
                        }
                        break;
                    };
                    let m = *pose.get(bone).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "a sub-object past the bones")
                    })?;
                    if bone == 0 {
                        root_sub_objects.push(name.clone());
                    }
                    add(&mut bones, name, m);
                }
            }
        }
        if !root_sub_objects.is_empty() {
            self.root_sub_objects.insert(upper, root_sub_objects);
        }
        Ok(bones)
    }
}

/// The model draw data of a draw module that draws a model (one with an
/// `ObjectDrawInterface`: `W3DModelDraw` and the draws derived from it).
pub fn model_draw_data(data: &ModuleData) -> Option<&W3DModelDrawModuleData> {
    match data {
        ModuleData::W3DModelDraw(d) => Some(d),
        ModuleData::W3DTankDraw(d) => Some(&d.model),
        ModuleData::W3DTruckDraw(d) => Some(&d.model),
        ModuleData::W3DTankTruckDraw(d) => Some(&d.model),
        ModuleData::W3DDependencyModelDraw(d) => Some(&d.model),
        ModuleData::W3DScienceModelDraw(d) => Some(&d.model),
        ModuleData::W3DSupplyDraw(d) => Some(&d.model),
        _ => None,
    }
}

/// `Drawable::getPristineBonePositions`' transforms, in the model's
/// space: each model draw module in turn (`W3DModelDraw::
/// getPristineBonePositionsForConditionState`) gives the bones of the
/// state the drawable's condition picks ([`model_condition`]), `prefix`
/// (if `start` is 0) or `prefix01` onward until one is missing, up to
/// `max` in all, posed by the state's first animation (if any) at its
/// first frame or, with `PRISTINE_BONE_POS_IN_FINAL_FRAME`, its last.
/// The drawable's scale is the template's.
pub(crate) fn pristine_bone_transforms(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    prefix: &[u8],
    start: usize,
    max: usize,
) -> io::Result<Vec<Matrix3D>> {
    let thing = &ctx.things.templates[list.objects[object].template];
    let mut out = Vec::new();
    let Some(art) = ctx.art else {
        return Ok(out);
    };
    let condition = model_condition(list, ctx, object)?;
    let mut art = art.borrow_mut();
    for nugget in &thing.draw_modules {
        if out.len() >= max {
            break;
        }
        let Some(draw) = model_draw_data(&ctx.things.module_data[nugget.data].data) else {
            continue;
        };
        let Some(state) = find_best_info(draw, condition) else {
            continue;
        };
        let bones = state_bones(&mut art, thing.asset_scale, draw, state)?;
        let lower = prefix.to_ascii_lowercase();
        let end = if start == 0 { 0 } else { 99 };
        for i in start..=end {
            let name = if i == 0 {
                lower.clone()
            } else {
                format!("{}{i:02}", String::from_utf8_lossy(&lower)).into_bytes()
            };
            let Some((_, m)) = bones.iter().find(|(n, _)| *n == name) else {
                break;
            };
            out.push(*m);
            if out.len() >= max {
                break;
            }
        }
    }
    Ok(out)
}

/// The bones a state caches (`validateCachedBones`): the standard public
/// ones, then the state's and the module's extras.
fn state_bones(
    art: &mut ArtLibrary,
    scale: f32,
    draw: &W3DModelDrawModuleData,
    state: &ModelConditionInfo,
) -> io::Result<PristineBones> {
    let in_final_frame = state.flags & PRISTINE_BONE_POS_IN_FINAL_FRAME != 0;
    let anim = state
        .animations
        .first()
        .map(|a| (a.name.as_slice(), in_final_frame));
    let mut names: Vec<Vec<u8>> = art.standard_public_bones.clone();
    let mut publics = state.public_bones.clone();
    for bone in &draw.extra_public_bones {
        let lower = bone.to_ascii_lowercase();
        if !bone.is_empty() && !bone.eq_ignore_ascii_case(b"None") && !publics.contains(&lower) {
            publics.push(lower);
        }
    }
    names.extend(publics);
    let bones = art.pristine_bones(
        &state.model_name,
        scale,
        anim,
        names.iter().map(Vec::as_slice),
    )?;
    Ok(bones.clone())
}

/// The bones of a model on its root bone, which do not count as found.
fn root_bones<'a>(art: &'a ArtLibrary, state: &ModelConditionInfo) -> &'a [Vec<u8>] {
    let name = state.model_name.to_ascii_uppercase();
    art.root_sub_objects.get(&name).map_or(&[], Vec::as_slice)
}

/// `ModelConditionInfo::validateWeaponBarrelInfo` for a slot: each barrel's
/// launch transform, identity without a launch bone. The bones are tried
/// numbered from 01 until none of them is found (a muzzle flash reuses the
/// last fire bone), then under their plain names.
fn weapon_barrels(
    bones: &PristineBones,
    roots: &[Vec<u8>],
    state: &ModelConditionInfo,
    wslot: usize,
) -> Vec<Matrix3D> {
    let (fx, recoil, flash, launch) = (
        &state.weapon_fire_fx_bone[wslot],
        &state.weapon_recoil_bone[wslot],
        &state.weapon_muzzle_flash[wslot],
        &state.weapon_launch_bone[wslot],
    );
    let mut barrels = Vec::new();
    if fx.is_empty() && recoil.is_empty() && flash.is_empty() && launch.is_empty() {
        return barrels;
    }
    let find = |name: &[u8], suffix: &str| {
        if name.is_empty() {
            return None;
        }
        let mut wanted = name.to_vec();
        wanted.extend_from_slice(suffix.as_bytes());
        bones.iter().find(|(n, _)| *n == wanted).map(|(_, m)| *m)
    };
    let index = |name: &[u8], suffix: &str| {
        let mut wanted = name.to_vec();
        wanted.extend_from_slice(suffix.as_bytes());
        find(name, suffix).is_some() && !roots.contains(&wanted)
    };
    let mut previous_fx = false;
    for i in 1..=99 {
        let suffix = format!("{i:02}");
        let has_recoil = index(recoil, &suffix);
        let has_flash = index(flash, &suffix);
        let mut has_fx = index(fx, &suffix);
        if !fx.is_empty() && !has_fx && has_flash {
            has_fx = previous_fx;
        }
        let launch_bone = find(launch, &suffix);
        if !has_fx && !has_recoil && !has_flash && !index(launch, &suffix) {
            break;
        }
        barrels.push(launch_bone.unwrap_or(Matrix3D::IDENTITY));
        previous_fx = has_fx;
    }
    if barrels.is_empty() {
        let launch_bone = find(launch, "");
        if index(fx, "") || index(recoil, "") || index(flash, "") || launch_bone.is_some() {
            barrels.push(launch_bone.unwrap_or(Matrix3D::IDENTITY));
        }
    }
    barrels
}

/// `Drawable::getBarrelCount`: the first model draw's count that is not
/// zero, for the state the drawable's condition picks.
pub(crate) fn barrel_count(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    wslot: usize,
) -> io::Result<usize> {
    let Some(art) = ctx.art else {
        return Ok(0);
    };
    let thing = &ctx.things.templates[list.objects[object].template];
    let condition = model_condition(list, ctx, object)?;
    let mut art = art.borrow_mut();
    for nugget in &thing.draw_modules {
        let Some(draw) = model_draw_data(&ctx.things.module_data[nugget.data].data) else {
            continue;
        };
        let Some(state) = find_best_info(draw, condition) else {
            continue;
        };
        let bones = state_bones(&mut art, thing.asset_scale, draw, state)?;
        let count = weapon_barrels(&bones, root_bones(&art, state), state, wslot).len();
        if count != 0 {
            return Ok(count);
        }
    }
    Ok(0)
}

/// A launch transform and its turret's turn and pitch bones' positions.
pub(crate) type LaunchOffset = (Matrix3D, [f32; 3], [f32; 3]);

/// `Drawable::getProjectileLaunchOffset`: from the first model draw with a
/// barrel in the slot (an out of range barrel being the first), its launch
/// transform, with the turret's art angle and pitch and the bone the module
/// is attached to, and the turret's turn and pitch bones' positions.
pub(crate) fn projectile_launch_offset(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    wslot: usize,
    barrel: usize,
    turret: Option<usize>,
) -> io::Result<Option<LaunchOffset>> {
    let Some(library) = ctx.art else {
        return Ok(None);
    };
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let condition = model_condition(list, ctx, object)?;
    for nugget in &thing.draw_modules {
        let Some(draw) = model_draw_data(&ctx.things.module_data[nugget.data].data) else {
            continue;
        };
        let Some(state) = find_best_info(draw, condition) else {
            continue;
        };
        let bones = state_bones(&mut library.borrow_mut(), thing.asset_scale, draw, state)?;
        let barrels = weapon_barrels(&bones, root_bones(&library.borrow(), state), state, wslot);
        let Some(first) = barrels.first() else {
            continue;
        };
        let mut launch = *barrels.get(barrel).unwrap_or(first);
        if let Some(tur) = turret {
            launch.pre_rotate_z_all(state.turrets[tur].art_angle);
            launch.pre_rotate_y_all(-state.turrets[tur].art_pitch);
        }
        if !draw.attach_to_drawable_bone.is_empty() {
            let pivot =
                pristine_bone_transforms(list, ctx, object, &draw.attach_to_drawable_bone, 0, 1)?;
            if let Some(pivot) = pivot.first() {
                let mut pivot = *pivot;
                pivot.pre_rotate_z_all(o.orientation);
                let offset = pivot.translation();
                for (row, off) in launch.0.iter_mut().zip(offset) {
                    row[3] += off;
                }
            }
        }
        let (mut turn, mut pitch) = ([0.0; 3], [0.0; 3]);
        if let Some(tur) = turret {
            let info = &state.turrets[tur];
            let position = |key| {
                let name = ctx.name_keys.key_to_name(key)?;
                let lower = name.to_ascii_lowercase();
                let (_, m) = bones.iter().find(|(n, _)| *n == lower)?;
                Some(m.translation())
            };
            if let Some(p) = position(info.angle_key) {
                turn = p;
            }
            if let Some(p) = position(info.pitch_key) {
                pitch = p;
            }
        }
        return Ok(Some((launch, turn, pitch)));
    }
    Ok(None)
}

/// `Object::getSingleLogicalBonePositionOnTurret`: the named bone's pristine
/// transform in model space, turned about the turret's logic position by the
/// turret's logic angle, then through the object's transform. `None` when
/// there is no drawable or AI, or the art's state has no such bone (the
/// original returns false). The turret position is the turret angle bone of
/// the same state, zero when it names none or the art lacks it, as
/// `getProjectileLaunchOffset` leaves it when called with no launch transform.
pub(crate) fn single_logical_bone_position_on_turret(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    which_turret: usize,
    bone_name: &[u8],
) -> io::Result<Option<Matrix3D>> {
    let Some(library) = ctx.art else {
        return Ok(None);
    };
    if crate::pathfind::ai_module(list, object).is_none() {
        return Ok(None);
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let condition = model_condition(list, ctx, object)?;
    let lower = bone_name.to_ascii_lowercase();
    for nugget in &thing.draw_modules {
        let Some(draw) = model_draw_data(&ctx.things.module_data[nugget.data].data) else {
            continue;
        };
        let Some(state) = find_best_info(draw, condition) else {
            continue;
        };
        let bones = state_bones(&mut library.borrow_mut(), thing.asset_scale, draw, state)?;
        let Some((_, bone)) = bones.iter().find(|(n, _)| *n == lower) else {
            continue;
        };
        let turret_position = state
            .turrets
            .get(which_turret)
            .and_then(|info| ctx.name_keys.key_to_name(info.angle_key))
            .and_then(|name| {
                let name = name.to_ascii_lowercase();
                bones
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, m)| m.translation())
            })
            .unwrap_or([0.0; 3]);
        let turret_angle = crate::pathfind::ai_module(list, object)
            .and_then(|module| match &list.objects[object].modules[module].state {
                ModuleState::Ai(ai) => ai
                    .turrets
                    .get(which_turret)
                    .and_then(Option::as_ref)
                    .map(|turret| turret.angle),
                _ => None,
            })
            .unwrap_or(0.0);
        let mut bone_offset = Matrix3D::IDENTITY;
        bone_offset.translate(bone.translation());
        let mut turn = Matrix3D::IDENTITY;
        turn.translate(turret_position);
        turn.pre_rotate_z(turret_angle);
        turn.translate(turret_position.map(|c| -c));
        let bone_logic = Matrix3D::multiply(&turn, &bone_offset);
        return Ok(Some(Matrix3D::multiply(
            &object_transform(list, object),
            &bone_logic,
        )));
    }
    Ok(None)
}

/// The index of a model condition in [`MODEL_CONDITION_NAMES`] as a bit.
pub(crate) fn condition_bit(name: &str) -> u128 {
    let index = MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
}

/// [`ArtLibrary::time_and_weather`] from `GlobalData`: `NIGHT` at
/// `TIME_OF_DAY_NIGHT` (4) and `SNOW` when `WEATHER_SNOWY` (1), as
/// `Object::onDrawableBoundToObject`'s forced conditions.
pub fn time_and_weather(
    time_of_day: usize,
    weather: usize,
    follow_time_of_day: bool,
    follow_weather: bool,
) -> u128 {
    let mut c = 0;
    if follow_time_of_day && time_of_day == 4 {
        c |= condition_bit("NIGHT");
    }
    if follow_weather && weather == 1 {
        c |= condition_bit("SNOW");
    }
    c
}

/// `objectTime` and `objectWeather` from a map object's properties: 1
/// clears the drawable's `NIGHT` (or `SNOW`), 2 sets it.
pub(crate) fn apply_object_time_and_weather(
    condition: &mut u128,
    time: Option<i32>,
    weather: Option<i32>,
) {
    for (value, bit) in [
        (time, condition_bit("NIGHT")),
        (weather, condition_bit("SNOW")),
    ] {
        match value {
            Some(1) => *condition &= !bit,
            Some(2) => *condition |= bit,
            _ => {}
        }
    }
}

/// The drawable's model condition as far as the logic keeps it: its time
/// and weather, its weapon set's conditions
/// (`TheWeaponSetTypeToModelConditionTypeMap`: the veterancy, upgrade and
/// rider sets), its body's damage when it is not under construction
/// (`reactToBodyDamageStateChange`), a transport's `LOADED`
/// (`TransportContain::onContaining` at its first rider; none leaves yet)
/// and the conditions the modules set that are kept (an open container's
/// door and an animation-steered turn). The construction conditions are
/// derived from the object's status and construction percent because the
/// port keeps no drawable flags:
/// `DozerAIUpdate` and `WorkerAIUpdate` set `AWAITING_CONSTRUCTION` when
/// they make the site and switch it to `PARTIALLY_CONSTRUCTED` and
/// `ACTIVELY_BEING_CONSTRUCTED` when they start building, and
/// `BuildAssistant` shows the same scaffold while a sale's percent is
/// positive and switches it to `SOLD` once the percent crosses zero.
/// `CONSTRUCTION_COMPLETE` is not derived: only a producing factory's
/// `ProductionUpdate` sets it. `ActiveBody::internalChangeHealth` does not
/// apply a damage-state visual change while the object is under
/// construction, so its damage conditions are omitted. The conditions
/// other modules set (firing, moving, garrisoned and the like) are not kept.
pub fn model_condition(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<u128> {
    let _ = ctx;
    let o = &list.objects[object];
    let under_construction = o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
    let mut c = o.time_and_weather | o.module_conditions;
    if o.status & OBJECT_STATUS_SOLD != 0 {
        if o.construction_percent > 0.0 {
            c |= condition_bit("PARTIALLY_CONSTRUCTED")
                | condition_bit("ACTIVELY_BEING_CONSTRUCTED");
        } else {
            c |= condition_bit("SOLD");
        }
    } else if under_construction {
        if o.construction_percent > 0.0 {
            c |= condition_bit("PARTIALLY_CONSTRUCTED")
                | condition_bit("ACTIVELY_BEING_CONSTRUCTED");
        } else if o.construction_percent == 0.0 {
            c |= condition_bit("AWAITING_CONSTRUCTION");
        }
    }
    for (i, name) in WEAPON_SET_NAMES.iter().enumerate() {
        if o.weapon_set_flags & (1 << i) == 0 {
            continue;
        }
        match *name {
            "VEHICLE_HIJACK" | "CARBOMB" | "MINE_CLEARING_DETAIL" => {}
            n if n.starts_with("WEAPON_RIDER") => c |= condition_bit(&n[7..]),
            n => c |= condition_bit(&format!("WEAPONSET_{n}")),
        }
    }
    if !under_construction {
        let damage = o.body.and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some(body.damage_state),
            _ => None,
        });
        match damage {
            Some(1) => c |= condition_bit("DAMAGED"),
            Some(2) => c |= condition_bit("REALLYDAMAGED"),
            Some(3) => c |= condition_bit("RUBBLE"),
            _ => {}
        }
    }
    let loaded = o.modules.iter().any(|m| match &m.state {
        ModuleState::Overlord(t) | ModuleState::Transport(t) => !t.contained.is_empty(),
        _ => false,
    });
    if loaded {
        c |= condition_bit("LOADED");
    }
    // recalcApparentControllingPlayer: the local player's view of a garrison
    // hidden by stealth is the client's.
    if o.modules
        .iter()
        .any(|m| matches!(&m.state, ModuleState::Garrison(g) if !g.contain.contained.is_empty()))
    {
        c |= condition_bit("GARRISONED");
    }
    let panicking = o.modules.iter().any(|m| match &m.state {
        crate::module::ModuleState::Ai(state) => {
            state
                .machine
                .as_ref()
                .is_some_and(|machine| match &machine.state {
                    crate::module::AiStateId::Wander(w) => w.panic,
                    crate::module::AiStateId::MoveAwayFromRepulsors(_) => true,
                    _ => false,
                })
        }
        _ => false,
    });
    if panicking {
        c |= condition_bit("PANICKING");
    }
    Ok(c)
}

/// `W3DModelDrawModuleData::findBestInfo`: without the module's ignored
/// conditions, the sparse match finder's state with the most of the
/// bits among its condition sets, then the fewest bits not asked for;
/// the first of equals, each state's sets tried last first.
pub(crate) fn find_best_info(
    draw: &W3DModelDrawModuleData,
    condition: u128,
) -> Option<&ModelConditionInfo> {
    let bits = condition & !draw.ignore_condition_states;
    let mut best = None;
    let (mut best_yes, mut best_extra) = (0, 999);
    for state in &draw.condition_states {
        for yes in state.conditions_yes.iter().rev() {
            let matched = (bits & yes).count_ones();
            let extra = (!bits & yes).count_ones();
            if matched > best_yes || (matched >= best_yes && extra < best_extra) {
                best = Some(state);
                best_yes = matched;
                best_extra = extra;
            }
        }
    }
    best
}

/// `Thing::setOrientation`'s rotation: z up, x along the angle (`u`),
/// `y = z x u` and `x = y x z` by `Coord3D::crossProduct`.
pub(crate) fn orientation_rotation(angle: f32) -> [[f32; 3]; 3] {
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let z = [0.0, 0.0, 1.0];
    let u = [angle.cos(), angle.sin(), 0.0];
    let y = cross(z, u);
    let x = cross(y, z);
    [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]]
}

/// The object's transform: its rotation (`setOrientation`'s unless set
/// whole, as one aligned on the terrain's slope is) and its position.
pub(crate) fn object_transform(list: &ObjectList, object: usize) -> Matrix3D {
    let o = &list.objects[object];
    let r = o
        .rotation
        .unwrap_or_else(|| orientation_rotation(o.orientation));
    let p = o.position;
    Matrix3D([
        [r[0][0], r[0][1], r[0][2], p[0]],
        [r[1][0], r[1][1], r[1][2], p[1]],
        [r[2][0], r[2][1], r[2][2], p[2]],
    ])
}
