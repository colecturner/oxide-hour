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
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION;
use crate::object::{NewObjectContext, ObjectList};

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
use iron_dunes_data::module::{
    ModelConditionInfo, ModuleData, W3DModelDrawModuleData, MODEL_CONDITION_NAMES,
};
use iron_dunes_data::thing::WEAPON_SET_NAMES;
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
    /// Each model's pristine bones by its upper-case name, scale and
    /// public bone names.
    bones: HashMap<BonesKey, PristineBones>,
}

/// A model's pristine bones, lower-case names in the order they were
/// found, each in the model's space.
pub type PristineBones = Vec<(Vec<u8>, Matrix3D)>;

/// A model's upper-case name, its scale's bits and its public bone names.
type BonesKey = (Vec<u8>, u32, Vec<Vec<u8>>);

impl ArtLibrary {
    pub fn new(load: impl FnMut(&[u8]) -> io::Result<Option<Vec<u8>>> + 'static) -> Self {
        Self {
            load: Box::new(load),
            standard_public_bones: Vec::new(),
            time_and_weather: 0,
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
        let names: Vec<Vec<u8>> = names.into_iter().map(<[u8]>::to_vec).collect();
        let key = (model.to_ascii_uppercase(), scale.to_bits(), names);
        if !self.bones.contains_key(&key) {
            let bones = self.compute_bones(model, scale, key.2.iter().map(Vec::as_slice))?;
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
/// `max` in all. An animated state is not ported. The drawable's scale
/// is the template's.
pub(crate) fn pristine_bone_transforms(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    prefix: &[u8],
    start: usize,
    max: usize,
) -> io::Result<Vec<Matrix3D>> {
    let unsupported = |m: &str| io::Error::new(io::ErrorKind::Unsupported, m.to_owned());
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
        if !state.animations.is_empty() {
            return Err(unsupported(
                "a model state's animated pristine bones are not ported",
            ));
        }
        let mut names: Vec<Vec<u8>> = art.standard_public_bones.clone();
        let mut publics = state.public_bones.clone();
        for bone in &draw.extra_public_bones {
            let lower = bone.to_ascii_lowercase();
            if !bone.is_empty() && !bone.eq_ignore_ascii_case(b"None") && !publics.contains(&lower)
            {
                publics.push(lower);
            }
        }
        names.extend(publics);
        let bones = art.pristine_bones(
            &state.model_name,
            thing.asset_scale,
            names.iter().map(Vec::as_slice),
        )?;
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

/// The index of a model condition in [`MODEL_CONDITION_NAMES`] as a bit.
fn condition_bit(name: &str) -> u128 {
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
/// rider sets), its body's damage (`reactToBodyDamageStateChange`) and
/// a transport's `LOADED` (`TransportContain::onContaining` at its first
/// rider; none leaves yet). An object under construction or sold, whose construction conditions
/// are not modelled, is an error; the conditions other modules set
/// (firing, moving, garrisoned and the like) are not kept.
pub(crate) fn model_condition(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<u128> {
    let _ = ctx;
    let o = &list.objects[object];
    if o.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "the model condition of an object under construction or sold is not ported",
        ));
    }
    let mut c = o.time_and_weather;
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
    let loaded = o.modules.iter().any(|m| match &m.state {
        ModuleState::Overlord(t) | ModuleState::Transport(t) => !t.contained.is_empty(),
        _ => false,
    });
    if loaded {
        c |= condition_bit("LOADED");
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
/// whole) and its position. One aligned on the terrain's slope is not
/// modelled.
pub(crate) fn object_transform(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<Matrix3D> {
    let o = &list.objects[object];
    if is_kind_of(&ctx.things.templates[o.template], "STICK_TO_TERRAIN_SLOPE") {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a tilted object's transform is not ported",
        ));
    }
    let r = o
        .rotation
        .unwrap_or_else(|| orientation_rotation(o.orientation));
    let p = o.position;
    Ok(Matrix3D([
        [r[0][0], r[0][1], r[0][2], p[0]],
        [r[1][0], r[1][1], r[1][2], p[1]],
        [r[2][0], r[2][1], r[2][2], p[2]],
    ]))
}
