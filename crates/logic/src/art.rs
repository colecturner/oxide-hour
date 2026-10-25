// Based on EA's W3DModelDraw.cpp, W3DAssetManager.cpp, assetmgr.cpp,
// htree.cpp, hlod.cpp, animobj.cpp, rendobj.cpp, matrix3d.cpp and .h and
// quat.h; see reference/w3d.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The art's pristine bones: where a model's named bones sit in its base
//! pose, which game logic reads for spawn points, exits, parking places
//! and riders.
//!
//! The original computes them with the x87 unit at 24-bit precision
//! (`setFPMode`), so each operation rounds to single precision and the
//! single-precision arithmetic here, in the same order, matches it.
use iron_dunes_formats::w3d::{self, HLod, Hierarchy, Pivot};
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
        out.push(Matrix3D::multiply(&out[parent], &base));
    }
    Ok(out)
}

/// Reads a file by name from the game's file system, if it is there.
pub type Loader = dyn FnMut(&[u8]) -> io::Result<Option<Vec<u8>>>;

/// What the asset manager has loaded: HLods and hierarchy trees by name
/// (its prototypes; the first of a name wins), and the files it has
/// tried. `load` reads `Art\W3D\<name>` from the file system, if there.
pub struct ArtLibrary {
    load: Box<Loader>,
    tried: HashMap<Vec<u8>, ()>,
    hlods: HashMap<Vec<u8>, HLod>,
    trees: HashMap<Vec<u8>, Hierarchy>,
    /// Each model's pristine bones by its upper-case name and scale.
    bones: HashMap<(Vec<u8>, u32), PristineBones>,
}

/// A model's pristine bones, lower-case names in the order they were
/// found, each in the model's space.
pub type PristineBones = Vec<(Vec<u8>, Matrix3D)>;

impl ArtLibrary {
    pub fn new(load: impl FnMut(&[u8]) -> io::Result<Option<Vec<u8>>> + 'static) -> Self {
        Self {
            load: Box::new(load),
            tried: HashMap::new(),
            hlods: HashMap::new(),
            trees: HashMap::new(),
            bones: HashMap::new(),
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
        for tree in parsed.hierarchies {
            self.trees
                .entry(tree.name.to_ascii_uppercase())
                .or_insert(tree);
        }
        for hlod in parsed.hlods {
            self.hlods
                .entry(hlod.name.to_ascii_uppercase())
                .or_insert(hlod);
        }
        Ok(())
    }

    /// `WW3DAssetManager::Get_HTree`, loading on demand.
    fn tree(&mut self, name: &[u8]) -> io::Result<Option<&Hierarchy>> {
        let key = name.to_ascii_uppercase();
        if !self.trees.contains_key(&key) {
            self.load_file(name)?;
        }
        Ok(self.trees.get(&key))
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
        names: impl IntoIterator<Item = &'n [u8]>,
    ) -> io::Result<&PristineBones> {
        let key = (model.to_ascii_uppercase(), scale.to_bits());
        if !self.bones.contains_key(&key) {
            let bones = self.compute_bones(model, scale, names)?;
            self.bones.insert(key.clone(), bones);
        }
        Ok(&self.bones[&key])
    }

    fn compute_bones<'n>(
        &mut self,
        model: &[u8],
        scale: f32,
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
        let pose = base_pose(&tree, &root, really_scale.then_some(scale))?;
        let find = |name: &[u8]| {
            tree.pivots
                .iter()
                .position(|p| p.name.eq_ignore_ascii_case(name))
                .filter(|&i| i != 0)
        };
        let sub_object = |name: &[u8]| {
            hlod.lods.iter().flatten().chain(&hlod.aggregates).any(|s| {
                let suffix = match s.name.iter().position(|&b| b == b'.') {
                    Some(dot) => &s.name[dot + 1..],
                    None => &s.name[..],
                };
                s.name.eq_ignore_ascii_case(name) || suffix.eq_ignore_ascii_case(name)
            })
        };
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
                let numbered = format!("{}01", String::from_utf8_lossy(&lower)).into_bytes();
                if sub_object(&lower) || sub_object(&numbered) {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "a bone found as a model's sub-object is not ported",
                    ));
                }
            }
        }
        Ok(bones)
    }
}
