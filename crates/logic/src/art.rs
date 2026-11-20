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
use oxide_hour_data::module::{
    ModelConditionInfo, ModuleData, W3DModelDrawModuleData, MODEL_CONDITION_NAMES,
};
use oxide_hour_data::thing::WEAPON_SET_NAMES;
use oxide_hour_formats::w3d::{self, HLod, Hierarchy, Item, MotionChannel, Pivot, W3D_VERSION_3_0};
use oxide_hour_map::map_object::{MapObject, FLAG_ROAD_POINT1, FLAG_ROAD_POINT2};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::rc::Rc;
use std::sync::OnceLock;

/// `Matrix3D`: three rows of a 3x4 transform, the last column the
/// translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix3D(pub [[f32; 4]; 3]);

/// VC6's inlined `In_Place_Pre_Rotate_X/Y` keeps the `fsin` result on the
/// x87 stack (64-bit significand) but stores `fcos` to a 32-bit float and
/// reloads it.  Each product is rounded to `Real` (precision control 24)
/// before the add/sub.  `reference` disassembly of `ToppleUpdate::update`:
/// X `0x6beb12 fcos` / `0x6beb61 fstp dword` / `0x6beb65 fsin`, then
/// `0x6beb67-0x6bebdb`; Y `0x6bebe4 fcos` / `0x6bebe6 fstp dword` /
/// `0x6bebee fsin`, then `0x6bebf3-0x6bec6f`.  The Z block at
/// `0x6be9e0-0x6bea3c` stores both trig results to dwords.
fn sin_x87_cos_f32(angle: f32) -> (oxide_hour_core::fast_math::X87Dd, f32) {
    let (sin, cos) = oxide_hour_core::fast_math::x87_sin_cos_dd(angle);
    (
        sin.round_to_x87(),
        oxide_hour_core::fast_math::x87_round_to_f32(cos.hi, cos.lo),
    )
}

pub(crate) fn mul_x87_f32(value: f32, extended: oxide_hour_core::fast_math::X87Dd) -> f32 {
    let product = oxide_hour_core::fast_math::X87Dd::from_f64(f64::from(value)).mul(extended);
    oxide_hour_core::fast_math::x87_round_to_f32(product.hi, product.lo)
}

impl Matrix3D {
    /// `Matrix3D::Rotate_Vector` (0x8b7150): row 0 adds its z and y
    /// products before x, rows 1 and 2 their z and x products before y.
    pub fn rotate_vector(&self, v: [f32; 3]) -> [f32; 3] {
        let r = &self.0;
        [
            (r[0][2] * v[2] + r[0][1] * v[1]) + r[0][0] * v[0],
            (r[1][2] * v[2] + r[1][0] * v[0]) + r[1][1] * v[1],
            (r[2][2] * v[2] + r[2][0] * v[0]) + r[2][1] * v[1],
        ]
    }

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

    /// `Matrix3D::mul` (0x443070) as compiled, and the same product inlined
    /// into `Thing::convertBonePosToWorldPos` (0x55cdc0): row 0 adds the
    /// first and third products before the second, rows 1 and 2 the second
    /// and third before the first; the translation comes last.
    pub fn multiply_retail(a: &Self, b: &Self) -> Self {
        let (a, b) = (&a.0, &b.0);
        let mut out = [[0.0; 4]; 3];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                let k = [a[i][0] * b[0][j], a[i][1] * b[1][j], a[i][2] * b[2][j]];
                *cell = if i == 0 {
                    (k[0] + k[2]) + k[1]
                } else {
                    (k[1] + k[2]) + k[0]
                };
                if j == 3 {
                    *cell += a[i][3];
                }
            }
        }
        Self(out)
    }

    /// [`Self::multiply_retail`] with the x87 registers' exponent range:
    /// each product and sum is rounded to the 24-bit significand the
    /// precision control gives, and only the store (`FSTP` to a `Real`)
    /// rounds to `f32`. This differs from `f32` arithmetic only where an
    /// intermediate falls below `f32::MIN_POSITIVE`, as the denormal
    /// pitch and roll drift of a ground vehicle's Z axis does.
    pub fn multiply_retail_x87(a: &Self, b: &Self) -> Self {
        use crate::physics::x87_round_to_reg24;
        use oxide_hour_core::fast_math::X87Dd;
        let mul = |x: f32, y: f32| x87_round_to_reg24(f64::from(x) * f64::from(y), 0.0);
        let add = |x: f64, y: f64| {
            let sum = X87Dd::from_f64(x).add(X87Dd::from_f64(y));
            x87_round_to_reg24(sum.hi, sum.lo)
        };
        let (a, b) = (&a.0, &b.0);
        let mut out = [[0.0; 4]; 3];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                let k = [
                    mul(a[i][0], b[0][j]),
                    mul(a[i][1], b[1][j]),
                    mul(a[i][2], b[2][j]),
                ];
                let mut sum = if i == 0 {
                    add(add(k[0], k[2]), k[1])
                } else {
                    add(add(k[1], k[2]), k[0])
                };
                if j == 3 {
                    sum = add(sum, f64::from(a[i][3]));
                }
                *cell = sum as f32;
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

    /// `Thing::convertBonePosToWorldPos`'s point (0x55cb5e in the rng
    /// build), its `Transform_Vector` inlined in its own order: row 0 adds
    /// the z and y products before the x, row 1 the x and z before the y,
    /// row 2 the x and y before the z; the translation comes last. The x87
    /// rounds each step to a `Real` (24-bit precision control).
    pub fn bone_pos_to_world_retail(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.0;
        let k = |i: usize| [m[i][0] * v[0], m[i][1] * v[1], m[i][2] * v[2]];
        let [r0, r1, r2] = [k(0), k(1), k(2)];
        [
            (r0[2] + r0[1]) + r0[0] + m[0][3],
            (r1[0] + r1[2]) + r1[1] + m[1][3],
            (r2[0] + r2[1]) + r2[2] + m[2][3],
        ]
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

    /// `Matrix3D::Translate` as `HTreeClass::Anim_Update` inlines it
    /// (`0x84277a`-`0x8427e3`): each row adds the z and y products before
    /// the x one, then the old translation.
    pub fn translate_z_first(&mut self, t: [f32; 3]) {
        for row in &mut self.0 {
            row[3] += (row[2] * t[2] + row[1] * t[1]) + row[0] * t[0];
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

    /// `Matrix3D::postMul` (0x5e8df0) as compiled: row 0 adds column 0's
    /// products in order, columns 1 and 2's second and third before the
    /// first, and column 3's first and third before the second; rows 1 and 2
    /// add every column's second and third products before the first.
    pub fn post_mul_retail(&mut self, that: &Self) {
        let b = &that.0;
        for (i, row) in self.0.iter_mut().enumerate() {
            let k = |j: usize| [row[0] * b[0][j], row[1] * b[1][j], row[2] * b[2][j]];
            let sub = |j: usize| {
                let k = k(j);
                match (i, j) {
                    (0, 0) => (k[0] + k[1]) + k[2],
                    (0, 3) => (k[0] + k[2]) + k[1],
                    _ => (k[1] + k[2]) + k[0],
                }
            };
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
    /// pre-multiplied by a rotation about the axis; the translation stays.
    /// X and Y keep `fsin` extended as the retail call site does; Z's block
    /// stores both trig results as `Real`.
    pub fn pre_rotate_x(&mut self, theta: f32) {
        let (s, c) = sin_x87_cos_f32(theta);
        for j in 0..3 {
            let (a, b) = (self.0[1][j], self.0[2][j]);
            self.0[1][j] = c * a - mul_x87_f32(b, s);
            self.0[2][j] = mul_x87_f32(a, s) + c * b;
        }
    }

    /// `Matrix3D::Pre_Rotate_Y`, the translation rotated with the rest.
    pub fn pre_rotate_y_all(&mut self, theta: f32) {
        let (s, c) = sin_cos_x87(theta);
        for j in 0..4 {
            let (a, b) = (self.0[0][j], self.0[2][j]);
            self.0[0][j] = c * a + s * b;
            self.0[2][j] = -s * a + c * b;
        }
    }

    /// `Matrix3D::Pre_Rotate_Z`, the translation rotated with the rest.
    pub fn pre_rotate_z_all(&mut self, theta: f32) {
        let (s, c) = sin_cos_x87(theta);
        for j in 0..4 {
            let (a, b) = (self.0[0][j], self.0[1][j]);
            self.0[0][j] = c * a - s * b;
            self.0[1][j] = s * a + c * b;
        }
    }

    pub fn pre_rotate_y(&mut self, theta: f32) {
        let (s, c) = sin_x87_cos_f32(theta);
        for j in 0..3 {
            let (a, b) = (self.0[0][j], self.0[2][j]);
            self.0[0][j] = c * a + mul_x87_f32(b, s);
            self.0[2][j] = c * b - mul_x87_f32(a, s);
        }
    }

    /// `In_Place_Pre_Rotate_Z` as `StructureToppleUpdate::doToppleDoneStuff`
    /// inlines it (`0x6bab7f`-`0x6bac54`): the cosine is stored as `Real`
    /// while the sine stays extended on the stack, so each sine product is
    /// rounded from the extended value.
    pub fn pre_rotate_z_x87_sin(&mut self, theta: f32) {
        let (s, c) = sin_x87_cos_f32(theta);
        for j in 0..3 {
            let (a, b) = (self.0[0][j], self.0[1][j]);
            self.0[0][j] = c * a - mul_x87_f32(b, s);
            self.0[1][j] = b * c + mul_x87_f32(a, s);
        }
    }

    pub fn pre_rotate_z(&mut self, theta: f32) {
        let (s, c) = sin_cos_x87(theta);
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
        oxide_hour_core::fast_math::x87_atan2(self.0[1][0], self.0[0][0])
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
        // `Matrix3D::Multiply` (0x8b7b40) groups its sums as
        // `multiply_retail` does; `Anim_Update` then inlines the translate
        // and calls `postMul` (0x5e8df0).
        let mut m = Matrix3D::multiply_retail(&out[parent], &base);
        if let Some((anim, frame)) = anim.filter(|(a, _)| i < a.num_pivots) {
            let motion = &anim.motion[i];
            let factor = scale.unwrap_or(1.0);
            m.translate_z_first(motion.translation(frame).map(|t| t * factor));
            m.post_mul_retail(&Matrix3D::from_quaternion(motion.orientation(frame)));
        }
        out.push(m);
    }
    Ok(out)
}

/// The `PRISTINE_BONE_POS_IN_FINAL_FRAME` state flag.
const PRISTINE_BONE_POS_IN_FINAL_FRAME: u32 = 1 << 4;
/// `W3D_DIR_PATH`.
const W3D_DIR: &[u8] = b"Art\\W3D\\";
/// `Data/%s/Art/W3D/` for `GetRegistryLanguage()`, English as for the
/// client's strings and models.
const LOCALIZED_W3D_DIR: &[u8] = b"Data\\English\\Art\\W3D\\";

/// `ANIM_CHANNEL_X`, `Y` and `Z`.
const ANIM_CHANNEL_X: u16 = 0;
const ANIM_CHANNEL_Y: u16 = 1;
const ANIM_CHANNEL_Z: u16 = 2;

/// An `HAnimClass` registered: its frames and its hierarchy's pivot
/// count (`Get_Num_Pivots`), and each pivot's motion channels.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub num_frames: u32,
    pub num_pivots: usize,
    pub motion: Vec<NodeMotion>,
}

/// A motion channel: a raw one (`MotionChannelClass`) or one of a
/// compressed animation (`TimeCodedMotionChannelClass` or
/// `AdaptiveDeltaMotionChannelClass`).
#[derive(Debug, Clone, PartialEq)]
pub enum Channel {
    Raw(MotionChannel),
    TimeCoded(TimeCodedChannel),
    AdaptiveDelta(AdaptiveDeltaChannel),
}

/// `NodeMotionStruct`'s translation and orientation channels, the last
/// of each type for the pivot (`add_channel`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NodeMotion {
    pub x: Option<Channel>,
    pub y: Option<Channel>,
    pub z: Option<Channel>,
    pub q: Option<Channel>,
}

/// `TimeCodedMotionChannelClass::Load_W3D`'s data: `NumTimeCodes`
/// packets of a time code and `VectorLen` values.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeCodedChannel {
    pub vector_len: u8,
    pub num_time_codes: u32,
    /// Each packet's time code, then its values, as the file's u32s.
    pub data: Vec<u32>,
}

/// `AdaptiveDeltaMotionChannelClass::Load_W3D`'s data: the base values
/// and the OpCode stream, after the header.
#[derive(Debug, Clone, PartialEq)]
pub struct AdaptiveDeltaChannel {
    pub num_frames: u32,
    pub vector_len: u8,
    pub scale: f32,
    /// The chunk's u32s after `Data[0]`, as bytes.
    pub data: Vec<u8>,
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

/// `Get_Vector_As_Quat` reads four consecutive floats from the channel's
/// data at the frame's offset, even if the channel's vectors are shorter;
/// a read past the channel's last value is zero here, where the original
/// reads unallocated memory.
fn raw_orientation(channel: &MotionChannel, frame: i32) -> [f32; 4] {
    let (first, last) = (
        i32::from(channel.first_frame),
        i32::from(channel.last_frame),
    );
    if frame < first || frame > last {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let at = (frame - first) as usize * usize::from(channel.vector_len);
    [0, 1, 2, 3].map(|i| channel.data.get(at + i).copied().unwrap_or(0.0))
}

/// `ANIM_FLAVOR_TIMECODED` and `ANIM_FLAVOR_ADAPTIVE_DELTA`.
const ANIM_FLAVOR_TIMECODED: u16 = 0;
const ANIM_FLAVOR_ADAPTIVE_DELTA: u16 = 1;

/// `W3D_TIMECODED_BINARY_MOVEMENT_FLAG`.
const W3D_TIMECODED_BINARY_MOVEMENT_FLAG: u32 = 0x8000_0000;

/// The compressed and morph animation chunks, which `crates/formats` only
/// keeps the names of.
const W3D_CHUNK_COMPRESSED_ANIMATION_HEADER: u32 = 0x281;
const W3D_CHUNK_COMPRESSED_ANIMATION_CHANNEL: u32 = 0x282;
const W3D_CHUNK_COMPRESSED_BIT_CHANNEL: u32 = 0x283;
const W3D_CHUNK_MORPHANIM_HEADER: u32 = 0x2c1;
const W3D_CHUNK_MORPHANIM_CHANNEL: u32 = 0x2c2;
const W3D_CHUNK_MORPHANIM_POSENAME: u32 = 0x2c3;
const W3D_CHUNK_MORPHANIM_KEYDATA: u32 = 0x2c4;
const W3D_CHUNK_MORPHANIM_PIVOTCHANNELDATA: u32 = 0x2c5;

/// `PACKET_SIZE`: a filter index byte and eight nybble pairs.
const ADAPTIVE_PACKET_SIZE: usize = 9;

/// `filtertable`, generated as `AdaptiveDeltaMotionChannelClass`'s
/// constructor does for the entries beyond the sixteen constants.
fn filter_table(index: usize) -> f32 {
    const TABLE: [f32; 16] = [
        0.0000_0001,
        0.0000_001,
        0.000_001,
        0.000_01,
        0.000_1,
        0.001,
        0.01,
        0.1,
        1.0,
        10.0,
        100.0,
        1000.0,
        10000.0,
        100000.0,
        1000000.0,
        10000000.0,
    ];
    if index < TABLE.len() {
        TABLE[index]
    } else {
        // `i / 240.0f` is a multiply by the rounded reciprocal in retail, and
        // `DEG_TO_RAD(90.0f * ratio)` one multiply by the double constant
        // `PI / 180` (0x8aa950-0x8aa965).
        const DEG_TO_RAD: f64 = std::f32::consts::PI as f64 / 180.0;
        let ratio = (index - TABLE.len()) as f32 * (1.0 / 240.0);
        let radians = f64::from(90.0f32 * ratio) * DEG_TO_RAD;
        1.0 - oxide_hour_core::fast_math::x87_sin(radians as f32)
    }
}

impl TimeCodedChannel {
    /// `TimeCodedMotionChannelClass::get_index` without the cache: the
    /// packet at or before `timecode`, the last one after it.
    fn index(&self, timecode: u32) -> usize {
        let n = self.num_time_codes as usize;
        if n <= 1 {
            return 0;
        }
        let packet = usize::from(self.vector_len) + 1;
        let last = (n - 1) * packet;
        if timecode >= (self.data[last] & !W3D_TIMECODED_BINARY_MOVEMENT_FLAG) {
            return last;
        }
        let mut left = 0i32;
        let mut right = n as i32 - 2;
        loop {
            let mut dx = right - left;
            dx >>= 1;
            dx += left;
            let idx = dx as usize * packet;
            let time = self.data[idx] & !W3D_TIMECODED_BINARY_MOVEMENT_FLAG;
            if timecode < time {
                right = dx;
                continue;
            }
            let time = self.data[idx + packet] & !W3D_TIMECODED_BINARY_MOVEMENT_FLAG;
            if timecode < time {
                return idx;
            }
            if left ^ dx != 0 {
                left = dx;
                continue;
            }
            left += 1;
        }
    }

    /// The frame's values, interpolated between its packet's and the
    /// next's unless the next is a binary movement.
    fn values(&self, frame: f32) -> [f32; 4] {
        let packet = usize::from(self.vector_len) + 1;
        if self.num_time_codes == 0 || self.vector_len == 0 {
            return [0.0; 4];
        }
        let pidx = self.index(frame as u32);
        let last = (self.num_time_codes as usize - 1) * packet;
        let at = |p: usize, i: usize| self.data.get(p + 1 + i).map_or(0.0, |&v| f32::from_bits(v));
        if pidx == last {
            return [0, 1, 2, 3].map(|i| at(pidx, i));
        }
        let p2idx = pidx + packet;
        let time = self.data[p2idx];
        if time & W3D_TIMECODED_BINARY_MOVEMENT_FLAG != 0 {
            return [0, 1, 2, 3].map(|i| at(pidx, i));
        }
        let time1 = (self.data[pidx] & !W3D_TIMECODED_BINARY_MOVEMENT_FLAG) as f32;
        let time2 = (time & !W3D_TIMECODED_BINARY_MOVEMENT_FLAG) as f32;
        let ratio = (frame - time1) / (time2 - time1);
        [0, 1, 2, 3].map(|i| {
            let a = at(pidx, i);
            let b = at(p2idx, i);
            a + (b - a) * ratio
        })
    }

    /// `TimeCodedMotionChannelClass::Get_QuatVector`: the next packet's
    /// values hold if it is a binary movement, else the two packets'
    /// quaternions are slerped.
    fn quaternion(&self, frame: f32) -> [f32; 4] {
        let packet = usize::from(self.vector_len) + 1;
        if self.num_time_codes == 0 || self.vector_len == 0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let pidx = self.index(frame as u32);
        let last = (self.num_time_codes as usize - 1) * packet;
        let at = |p: usize, i: usize| self.data.get(p + 1 + i).map_or(0.0, |&v| f32::from_bits(v));
        let q1 = [0, 1, 2, 3].map(|i| at(pidx, i));
        if pidx == last {
            return q1;
        }
        let p2idx = pidx + packet;
        let time = self.data[p2idx];
        if time & W3D_TIMECODED_BINARY_MOVEMENT_FLAG != 0 {
            return q1;
        }
        let time1 = (self.data[pidx] & !W3D_TIMECODED_BINARY_MOVEMENT_FLAG) as f32;
        let time2 = (time & !W3D_TIMECODED_BINARY_MOVEMENT_FLAG) as f32;
        let ratio = (frame - time1) / (time2 - time1);
        let q2 = [0, 1, 2, 3].map(|i| at(p2idx, i));
        fast_slerp(q1, q2, ratio)
    }
}

impl AdaptiveDeltaChannel {
    /// `AdaptiveDeltaMotionChannelClass::decompress` from the beginning,
    /// for `vector_idx`.
    fn value(&self, frame: u32, vector_idx: usize) -> f32 {
        let vector_len = usize::from(self.vector_len);
        if self.num_frames == 0 || vector_idx >= vector_len {
            return 0.0;
        }
        let frame_idx = frame.min(self.num_frames - 1);
        let base = &self.data[..vector_len * 4];
        let mut last =
            f32::from_le_bytes(base[vector_idx * 4..vector_idx * 4 + 4].try_into().unwrap());
        let mut packet = vector_len * 4 + ADAPTIVE_PACKET_SIZE * vector_idx;
        let mut frame = 1;
        while frame <= frame_idx {
            let Some(&filter_index) = self.data.get(packet) else {
                break;
            };
            packet += 1;
            let filter = filter_table(usize::from(filter_index)) * self.scale;
            for fi in 0..16 {
                let pi = fi >> 1;
                let Some(&byte) = self.data.get(packet + pi) else {
                    return last;
                };
                let factor = if fi & 1 != 0 { byte >> 4 } else { byte } & 0xF;
                let factor = if factor & 0x8 != 0 {
                    i32::from(factor) - 0x10
                } else {
                    i32::from(factor)
                };
                last += factor as f32 * filter;
                if frame == frame_idx {
                    return last;
                }
                frame += 1;
            }
            packet += ADAPTIVE_PACKET_SIZE * vector_len - 1;
        }
        last
    }

    fn values(&self, frame: f32) -> [f32; 4] {
        let frame = frame as u32;
        [0, 1, 2, 3].map(|i| self.value(frame, i))
    }
}

impl Channel {
    fn translation(&self, frame: i32) -> f32 {
        match self {
            Channel::Raw(c) => channel_value(c, frame),
            Channel::TimeCoded(c) => c.values(frame as f32)[0],
            Channel::AdaptiveDelta(c) => c.values(frame as f32)[0],
        }
    }

    fn orientation(&self, frame: i32) -> [f32; 4] {
        match self {
            Channel::Raw(c) => raw_orientation(c, frame),
            Channel::TimeCoded(c) => c.quaternion(frame as f32),
            // `AdaptiveDeltaMotionChannelClass::Get_QuatVector` always
            // slerps the frame towards the next (`getframe` clamps it to
            // the last), even at a whole frame, where the ratio is 0
            // (`motchan.cpp:1245-1272`).
            Channel::AdaptiveDelta(c) => {
                let next = (frame as u32).saturating_add(1);
                fast_slerp(c.values(frame as f32), c.values(next as f32), 0.0)
            }
        }
    }
}

impl NodeMotion {
    /// `HAnimClass::Get_Translation` at a whole frame (no blend): none
    /// without channels, else each channel's value.
    fn translation(&self, frame: i32) -> [f32; 3] {
        [&self.x, &self.y, &self.z].map(|c| c.as_ref().map_or(0.0, |c| c.translation(frame)))
    }

    /// `HAnimClass::Get_Orientation` at a whole frame (no blend): the
    /// identity without a channel or outside a raw channel's frames.
    fn orientation(&self, frame: i32) -> [f32; 4] {
        self.q
            .as_ref()
            .map_or([0.0, 0.0, 0.0, 1.0], |q| q.orientation(frame))
    }
}

impl Animation {
    /// `HAnimClass::Get_Translation` for a pivot at a whole frame.
    fn translation_at(&self, pivot: usize, frame: u32) -> [f32; 3] {
        self.motion
            .get(pivot)
            .map_or([0.0; 3], |m| m.translation(frame as i32))
    }

    /// `HAnimClass::Get_Orientation` for a pivot at a whole frame.
    fn orientation_at(&self, pivot: usize, frame: u32) -> [f32; 4] {
        self.motion
            .get(pivot)
            .map_or([0.0, 0.0, 0.0, 1.0], |m| m.orientation(frame as i32))
    }
}

/// `TimeCodedMorphKeysClass::Get_Morph_Info`: the two pose frames and
/// the fraction between them, the first key before all, the last after.
fn morph_info(keys: &[(u32, u32)], frame: f32) -> (u32, u32, f32) {
    let last = keys.len() - 1;
    if last == 0 || frame < 0.0 {
        return (keys[0].1, keys[0].1, 0.0);
    }
    if frame >= keys[last].0 as f32 {
        return (keys[last].1, keys[last].1, 0.0);
    }
    let index = keys
        .partition_point(|key| (key.0 as f32) <= frame)
        .saturating_sub(1)
        .min(last - 1);
    let (morph0, pose0) = keys[index];
    let (morph1, pose1) = keys[index + 1];
    let fraction = (frame - morph0 as f32) / (morph1 as f32 - morph0 as f32);
    (pose0, pose1, fraction)
}

/// `WWMath::Float_To_Int_Floor`: the bit-twiddling floor, negative whole
/// numbers one lower.
fn float_to_int_floor(f: f32) -> i32 {
    let mut a = f.to_bits() as i32;
    let sign = a >> 31;
    a &= 0x7fff_ffff;
    let exponent = (a >> 23) - 127;
    let expsign = !(exponent >> 31);
    // `(1<<(31-exponent))-1` as the x86 build does it: `shl` takes the
    // count modulo 32, and for |f| in [1, 2) (count 31) `1<<31` is
    // INT_MIN, which the subtraction wraps to INT_MAX.
    let imask = 1i32.wrapping_shl((31 - exponent) as u32).wrapping_sub(1);
    let mantissa = a & ((1 << 23) - 1);
    let r = ((mantissa | (1 << 23)) as u32)
        .wrapping_shl(8)
        .wrapping_shr((31 - exponent) as u32) as i32;
    let zero = i32::from((mantissa.wrapping_shl(8) & imask) == 0);
    let extra = zero & (expsign ^ (a.wrapping_sub(1) >> 31)) & sign;
    ((r & expsign) ^ sign).wrapping_add(extra)
}

/// `_FastAcosTable` from `WWMath::Init`: `acos` of each half-table step.
fn fast_acos_table() -> &'static [f32; 1024] {
    static TABLE: OnceLock<[f32; 1024]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0.0; 1024];
        for (a, cell) in table.iter_mut().enumerate() {
            let cv = (a as i32 - 512) as f32 * (1.0f32 / 512.0);
            *cell = oxide_hour_core::fast_math::x87_acos(cv);
        }
        table
    })
}

/// `_FastSinTable` from `WWMath::Init`: `sin` of each whole table step.
fn fast_sin_table() -> &'static [f32; 1024] {
    static TABLE: OnceLock<[f32; 1024]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [0.0; 1024];
        for (a, cell) in table.iter_mut().enumerate() {
            let cv = a as f32 * 2.0f32 * std::f32::consts::PI / 1024.0;
            *cell = oxide_hour_core::fast_math::x87_sin(cv);
        }
        table
    })
}

/// `WWMath::Fast_Sin`: table lookup with linear interpolation.
pub fn fast_sin(val: f32) -> f32 {
    let val = val * (1024.0f32 / (2.0f32 * std::f32::consts::PI));
    let idx0 = float_to_int_floor(val);
    let idx1 = idx0 + 1;
    let frac = val - idx0 as f32;
    let table = fast_sin_table();
    let idx0 = (idx0 as u32 & 1023) as usize;
    let idx1 = (idx1 as u32 & 1023) as usize;
    (1.0 - frac) * table[idx0] + frac * table[idx1]
}

/// `WWMath::Fast_Acos`: `Acos` near the ends, else the table lookup.
pub fn fast_acos(val: f32) -> f32 {
    if val.abs() > 0.975 {
        return oxide_hour_core::fast_math::x87_acos(val);
    }
    let val = val * 512.0f32;
    let idx0 = float_to_int_floor(val);
    let idx1 = idx0 + 1;
    let frac = val - idx0 as f32;
    let table = fast_acos_table();
    let idx0 = (idx0 + 512) as usize;
    let idx1 = (idx1 + 512) as usize;
    (1.0 - frac) * table[idx0] + frac * table[idx1]
}

/// `Fast_Slerp`: the table-based `Fast_Acos`/`Fast_Sin` formula.
pub fn fast_slerp(p: [f32; 4], q: [f32; 4], mut alpha: f32) -> [f32; 4] {
    let mut cos = p[0] * q[0] + p[1] * q[1] + p[2] * q[2] + p[3] * q[3];
    let flip = cos < 0.0;
    if flip {
        cos = -cos;
    }
    let beta;
    if 1.0 - cos < 0.0001 * 0.0001 {
        beta = 1.0 - alpha;
    } else {
        let theta = fast_acos(cos);
        let oo_sin = 1.0 / fast_sin(theta);
        beta = fast_sin(theta - alpha * theta) * oo_sin;
        alpha = fast_sin(alpha * theta) * oo_sin;
    }
    if flip {
        alpha = -alpha;
    }
    [0, 1, 2, 3].map(|i| beta * p[i] + alpha * q[i])
}

/// A little-endian reader for compressed and morph headers.
struct Bytes<'a> {
    data: &'a [u8],
}

impl<'a> Bytes<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.data.len() < n {
            return None;
        }
        let (head, tail) = self.data.split_at(n);
        self.data = tail;
        Some(head)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn name(&mut self, len: usize) -> Option<Vec<u8>> {
        let raw = self.bytes(len)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(len);
        Some(raw[..end].to_vec())
    }
}

/// A compressed or morph animation whose channels are decoded here; the
/// formats reader keeps only their names.
enum OtherAnimation {
    Compressed(CompressedAnimation),
    Morph(MorphAnimation),
}

impl OtherAnimation {
    fn full_name(&self) -> Vec<u8> {
        let (hierarchy, name) = match self {
            OtherAnimation::Compressed(a) => (&a.hierarchy, &a.name),
            OtherAnimation::Morph(a) => (&a.hierarchy, &a.name),
        };
        let mut full = hierarchy.clone();
        full.push(b'.');
        full.extend(name);
        full
    }
}

struct CompressedAnimation {
    name: Vec<u8>,
    hierarchy: Vec<u8>,
    num_frames: u32,
    channels: Vec<(u16, u16, Channel)>,
}

struct MorphAnimation {
    name: Vec<u8>,
    hierarchy: Vec<u8>,
    num_frames: u32,
    channels: Vec<MorphChannel>,
    pivot_channels: Vec<u32>,
}

struct MorphChannel {
    pose: Vec<u8>,
    keys: Vec<(u32, u32)>,
}

/// `TimeCodedMotionChannelClass::Load_W3D`, returning its pivot, type and
/// channel.
fn read_time_coded_channel(data: &[u8]) -> Option<(u16, u16, Channel)> {
    let mut r = Bytes { data };
    let num_time_codes = r.u32()?;
    let pivot = r.u16()?;
    let vector_len = r.bytes(1)?[0];
    let kind = r.bytes(1)?[0] as u16;
    let words = num_time_codes as usize * (usize::from(vector_len) + 1);
    let mut values = Vec::with_capacity(words);
    for _ in 0..words {
        values.push(r.u32()?);
    }
    Some((
        pivot,
        kind,
        Channel::TimeCoded(TimeCodedChannel {
            vector_len,
            num_time_codes,
            data: values,
        }),
    ))
}

/// `AdaptiveDeltaMotionChannelClass::Load_W3D`, returning its pivot, type
/// and channel.
fn read_adaptive_delta_channel(data: &[u8]) -> Option<(u16, u16, Channel)> {
    let mut r = Bytes { data };
    let num_frames = r.u32()?;
    let pivot = r.u16()?;
    let vector_len = r.bytes(1)?[0];
    let kind = r.bytes(1)?[0] as u16;
    let scale = r.f32()?;
    if r.data.len() < usize::from(vector_len) * 4 {
        return None;
    }
    Some((
        pivot,
        kind,
        Channel::AdaptiveDelta(AdaptiveDeltaChannel {
            num_frames,
            vector_len,
            scale,
            data: r.data.to_vec(),
        }),
    ))
}

/// `TimeCodedBitChannelClass::Load_W3D`'s length check; visibility is not
/// read for bones.
fn check_compressed_bit_channel(data: &[u8]) -> Option<()> {
    let num_time_codes = u32::from_le_bytes(data.get(0..4)?.try_into().ok()?);
    if num_time_codes == 0 || data.len() < 12 {
        return None;
    }
    let needed = 12 + (num_time_codes as usize - 1) * 4;
    (data.len() >= needed).then_some(())
}

/// `HCompressedAnimClass::Load_W3D`'s first sub-chunk and channels.
fn read_compressed_animation(data: &[u8]) -> Option<OtherAnimation> {
    let mut chunks = w3d::chunks(data);
    let header = chunks.next()?.ok()?;
    if header.id != W3D_CHUNK_COMPRESSED_ANIMATION_HEADER {
        return None;
    }
    let mut r = Bytes { data: header.data };
    r.u32()?;
    let name = r.name(w3d::W3D_NAME_LEN)?;
    let hierarchy = r.name(w3d::W3D_NAME_LEN)?;
    let num_frames = r.u32()?;
    r.u16()?;
    let flavor = r.u16()?;
    let mut channels = Vec::new();
    for chunk in chunks {
        let chunk = chunk.ok()?;
        match chunk.id {
            W3D_CHUNK_COMPRESSED_ANIMATION_CHANNEL => channels.push(match flavor {
                ANIM_FLAVOR_TIMECODED => read_time_coded_channel(chunk.data)?,
                ANIM_FLAVOR_ADAPTIVE_DELTA => read_adaptive_delta_channel(chunk.data)?,
                _ => return None,
            }),
            W3D_CHUNK_COMPRESSED_BIT_CHANNEL => check_compressed_bit_channel(chunk.data)?,
            _ => {}
        }
    }
    Some(OtherAnimation::Compressed(CompressedAnimation {
        name,
        hierarchy,
        num_frames,
        channels,
    }))
}

/// `HMorphAnimClass::read_channel`: the pose's name and its morph keys.
fn read_morph_channel(data: &[u8]) -> Option<MorphChannel> {
    let mut pose = None;
    let mut keys = Vec::new();
    for chunk in w3d::chunks(data) {
        let chunk = chunk.ok()?;
        match chunk.id {
            W3D_CHUNK_MORPHANIM_POSENAME => {
                let end = chunk
                    .data
                    .iter()
                    .position(|&b| b == 0)
                    .unwrap_or(chunk.data.len());
                pose = Some(chunk.data[..end].to_vec());
            }
            W3D_CHUNK_MORPHANIM_KEYDATA => {
                for key in chunk.data.chunks(8) {
                    let key: &[u8; 8] = key.try_into().ok()?;
                    keys.push((
                        u32::from_le_bytes(key[0..4].try_into().ok()?),
                        u32::from_le_bytes(key[4..8].try_into().ok()?),
                    ));
                }
            }
            _ => {}
        }
    }
    Some(MorphChannel { pose: pose?, keys })
}

/// `HMorphAnimClass::Load_W3D`'s header, channels and pivot channels.
fn read_morph_animation(data: &[u8]) -> Option<OtherAnimation> {
    let mut chunks = w3d::chunks(data);
    let header = chunks.next()?.ok()?;
    if header.id != W3D_CHUNK_MORPHANIM_HEADER {
        return None;
    }
    let mut r = Bytes { data: header.data };
    r.u32()?;
    let name = r.name(w3d::W3D_NAME_LEN)?;
    let hierarchy = r.name(w3d::W3D_NAME_LEN)?;
    let num_frames = r.u32()?;
    r.f32()?;
    let channel_count = r.u32()?;
    let mut channels = Vec::new();
    let mut pivot_channels = Vec::new();
    for chunk in chunks {
        let chunk = chunk.ok()?;
        match chunk.id {
            W3D_CHUNK_MORPHANIM_CHANNEL => {
                if channels.len() < channel_count as usize {
                    channels.push(read_morph_channel(chunk.data)?);
                }
            }
            W3D_CHUNK_MORPHANIM_PIVOTCHANNELDATA => {
                pivot_channels = chunk
                    .data
                    .chunks(4)
                    .filter_map(|b| <[u8; 4]>::try_from(b).ok())
                    .map(u32::from_le_bytes)
                    .collect();
            }
            _ => {}
        }
    }
    Some(OtherAnimation::Morph(MorphAnimation {
        name,
        hierarchy,
        num_frames,
        channels,
        pivot_channels,
    }))
}

/// Every compressed and morph animation in a W3D file, by its upper-case
/// `hierarchy.animation` name and in file order.
fn other_animations(data: &[u8]) -> HashMap<Vec<u8>, VecDeque<OtherAnimation>> {
    let mut animations = HashMap::new();
    for chunk in w3d::chunks(data) {
        let Ok(chunk) = chunk else {
            break;
        };
        let animation = match chunk.id {
            w3d::W3D_CHUNK_COMPRESSED_ANIMATION => read_compressed_animation(chunk.data),
            w3d::W3D_CHUNK_MORPH_ANIMATION => read_morph_animation(chunk.data),
            _ => None,
        };
        if let Some(animation) = animation {
            animations
                .entry(animation.full_name().to_ascii_uppercase())
                .or_insert_with(VecDeque::new)
                .push_back(animation);
        }
    }
    animations
}

/// Reads a file by name from the game's file system, if it is there.
pub type Loader = dyn FnMut(&[u8]) -> io::Result<Option<Vec<u8>>>;

/// A scorch mark the map places: its location, radius and `Scorches` type.
pub type MapScorch = ([f32; 3], f32, i32);

/// `W3DTerrainVisual::load`'s walk of the map objects: each scorch object
/// (`isScorch`) adds a mark at its location (as the map has it, without
/// the ground's height) of its `objectRadius` and `scorchType`, in map
/// order. A missing value reads as 0, as `Dict::getReal` and `getInt`
/// return. The keys are found by name, so that none is made here.
pub fn map_scorches(
    objects: &[MapObject],
    name_keys: &oxide_hour_core::name_key::NameKeyGenerator,
) -> Vec<MapScorch> {
    use oxide_hour_core::dict::DictValue;
    objects
        .iter()
        .filter(|o| o.is_scorch())
        .map(|o| {
            let (mut radius, mut kind) = (0.0, 0);
            for (key, value) in o.properties.iter() {
                match (name_keys.key_to_name(key), value) {
                    (Some(b"objectRadius"), DictValue::Real(r)) => radius = *r,
                    (Some(b"scorchType"), DictValue::Int(t)) => kind = *t,
                    _ => {}
                }
            }
            (o.location, radius, kind)
        })
        .collect()
}

/// `W3DRoadBuffer::addMapObjects`' walk of the map objects: a
/// `FLAG_ROAD_POINT1` object pairs with the object after it if that one
/// is a `FLAG_ROAD_POINT2`; the last object ends the walk.
pub fn road_point_pairs(objects: &[MapObject]) -> Vec<(MapObject, MapObject)> {
    let mut pairs = Vec::new();
    let mut i = 0;
    while i < objects.len() {
        if objects[i].flags & FLAG_ROAD_POINT1 != 0 {
            let Some(second) = objects.get(i + 1) else {
                break;
            };
            if second.flags & FLAG_ROAD_POINT2 != 0 {
                pairs.push((objects[i].clone(), second.clone()));
                i += 1;
            }
        }
        i += 1;
    }
    pairs
}

/// What the asset manager has loaded: HLods and hierarchy trees by name
/// (its prototypes; the first of a name wins), and the files it has
/// tried. `load` reads `Art\W3D\<name>` from the file system, if there.
pub struct ArtLibrary {
    load: Box<Loader>,
    /// Animations by their upper-case `hierarchy.animation` names: raw,
    /// compressed (time coded or adaptive delta) and morph ones.
    anims: HashMap<Vec<u8>, Animation>,
    /// `GlobalData`'s `StandardPublicBone`s.
    pub standard_public_bones: Vec<Vec<u8>>,
    /// The `NIGHT` and `SNOW` model conditions a new drawable takes:
    /// `GlobalData`'s time of day (the map's lighting sets it) and weather
    /// (the map's world dictionary may), each if models are forced to
    /// follow it. See [`time_and_weather`].
    pub time_and_weather: u128,
    /// The map's road segments for the client's road buffer: each
    /// `FLAG_ROAD_POINT1` map object with the `FLAG_ROAD_POINT2` object
    /// after it, in map order (`W3DRoadBuffer::addMapObjects` walks the
    /// map object list for them). [`road_point_pairs`] makes them.
    pub road_points: Vec<(MapObject, MapObject)>,
    /// The map's scorch marks for the terrain's scorch buffer
    /// ([`map_scorches`]).
    pub map_scorches: Vec<MapScorch>,
    tried: HashMap<Vec<u8>, ()>,
    hlods: HashMap<Vec<u8>, HLod>,
    trees: HashMap<Vec<u8>, Hierarchy>,
    /// Meshes' vertices by their upper-case full names.
    meshes: HashMap<Vec<u8>, Vec<[f32; 3]>>,
    /// Each model's pristine bones by its upper-case name, scale and
    /// public bone names.
    bones: HashMap<BonesKey, PristineBones>,
    /// [`state_bones`]' shared copies of `bones` entries, by a hash of
    /// their key's parts streamed from the state without building the
    /// key; each bucket holds the full keys, compared exactly.
    state_bones: HashMap<u64, Vec<(BonesKey, Rc<PristineBones>)>>,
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
            road_points: Vec::new(),
            map_scorches: Vec::new(),
            tried: HashMap::new(),
            hlods: HashMap::new(),
            trees: HashMap::new(),
            meshes: HashMap::new(),
            bones: HashMap::new(),
            state_bones: HashMap::new(),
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
    /// Compressed (`HCompressedAnimClass`) and morph (`HMorphAnimClass`)
    /// animations are decoded likewise, the latter sampling its pose
    /// animations' frames at whole numbers.
    fn load_stem(&mut self, stem: &[u8]) -> io::Result<()> {
        let mut file = W3D_DIR.to_vec();
        file.extend(stem);
        file.extend(b".w3d");
        let key = file.to_ascii_lowercase();
        if self.tried.insert(key, ()).is_some() {
            return Ok(());
        }
        // `GameFileClass::Set_Name` looks in the language's directory
        // first (W3DFileSystem.cpp:170-188): W3DEnglishZH.big holds the
        // GLA terrorist's `UITer_Local` animations there and nowhere else.
        let mut localized = LOCALIZED_W3D_DIR.to_vec();
        localized.extend(stem);
        localized.extend(b".w3d");
        let data = match (self.load)(&localized)? {
            Some(data) => data,
            None => match (self.load)(&file)? {
                Some(data) => data,
                None => return Ok(()),
            },
        };
        let parsed = w3d::read(&data)?;
        let mut others = other_animations(&data);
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
                            ANIM_CHANNEL_X => node.x = Some(Channel::Raw(channel)),
                            ANIM_CHANNEL_Y => node.y = Some(Channel::Raw(channel)),
                            ANIM_CHANNEL_Z => node.z = Some(Channel::Raw(channel)),
                            w3d::ANIM_CHANNEL_Q => node.q = Some(Channel::Raw(channel)),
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
                        .or_insert(anim);
                }
                Item::OtherAnimation(name) => {
                    let key = name.to_ascii_uppercase();
                    let Some(animation) = others.get_mut(&key).and_then(VecDeque::pop_front) else {
                        continue;
                    };
                    if let Some(anim) = self.decode_other_animation(animation)? {
                        self.anims.entry(key).or_insert(anim);
                    }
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

    /// A compressed or morph animation with its hierarchy's pivot count,
    /// channels for pivots past it dropped as `add_channel` checks.
    fn decode_other_animation(
        &mut self,
        animation: OtherAnimation,
    ) -> io::Result<Option<Animation>> {
        match animation {
            OtherAnimation::Compressed(compressed) => {
                let Some(tree) = self.tree(&compressed.hierarchy)?.cloned() else {
                    return Ok(None);
                };
                let num_pivots = tree.pivots.len();
                let mut motion = vec![NodeMotion::default(); num_pivots];
                for (pivot, kind, channel) in compressed.channels {
                    let Some(node) = motion.get_mut(usize::from(pivot)) else {
                        continue;
                    };
                    match kind {
                        ANIM_CHANNEL_X => node.x = Some(channel),
                        ANIM_CHANNEL_Y => node.y = Some(channel),
                        ANIM_CHANNEL_Z => node.z = Some(channel),
                        w3d::ANIM_CHANNEL_Q => node.q = Some(channel),
                        _ => {}
                    }
                }
                Ok(Some(Animation {
                    num_frames: compressed.num_frames,
                    num_pivots,
                    motion,
                }))
            }
            OtherAnimation::Morph(morph) => self.decode_morph_animation(morph),
        }
    }

    /// `HMorphAnimClass`: each pivot's pose animation channel sampled at
    /// every whole frame. `Get_Morph_Info` picks the key interval and
    /// fraction, then the pose animations' translations are lerped and
    /// their orientations slerped.
    fn decode_morph_animation(&mut self, morph: MorphAnimation) -> io::Result<Option<Animation>> {
        let Some(tree) = self.tree(&morph.hierarchy)?.cloned() else {
            return Ok(None);
        };
        let num_pivots = tree.pivots.len();
        let mut poses = Vec::with_capacity(morph.channels.len());
        for channel in &morph.channels {
            let pose = self.anim(&channel.pose)?.cloned();
            poses.push(pose);
        }
        let frames = morph.num_frames;
        let mut motion = vec![NodeMotion::default(); num_pivots];
        if frames == 0 {
            return Ok(Some(Animation {
                num_frames: frames,
                num_pivots,
                motion,
            }));
        }
        let last_frame = (frames - 1).min(u32::from(u16::MAX)) as u16;
        for (pivot, node) in motion.iter_mut().enumerate() {
            let channel_index = morph.pivot_channels.get(pivot).copied().unwrap_or(0) as usize;
            let Some(channel) = morph.channels.get(channel_index) else {
                continue;
            };
            if channel.keys.is_empty() {
                continue;
            }
            let Some(pose) = poses.get(channel_index).and_then(Option::as_ref) else {
                continue;
            };
            let (mut xs, mut ys, mut zs) = (Vec::new(), Vec::new(), Vec::new());
            let mut qs = Vec::new();
            for frame in 0..frames {
                let (pose0, pose1, fraction) = morph_info(&channel.keys, frame as f32);
                let t0 = pose.translation_at(pivot, pose0);
                let t1 = pose.translation_at(pivot, pose1);
                let q0 = pose.orientation_at(pivot, pose0);
                let q1 = pose.orientation_at(pivot, pose1);
                for (out, (a, b)) in [&mut xs, &mut ys, &mut zs]
                    .into_iter()
                    .zip(t0.into_iter().zip(t1))
                {
                    out.push(a + (b - a) * fraction);
                }
                qs.extend(fast_slerp(q0, q1, fraction));
            }
            let raw = |kind: u16, vector_len: u16, data: Vec<f32>| {
                Channel::Raw(MotionChannel {
                    first_frame: 0,
                    last_frame,
                    vector_len,
                    kind,
                    pivot: pivot as u16,
                    data,
                })
            };
            node.x = Some(raw(ANIM_CHANNEL_X, 1, xs));
            node.y = Some(raw(ANIM_CHANNEL_Y, 1, ys));
            node.z = Some(raw(ANIM_CHANNEL_Z, 1, zs));
            node.q = Some(raw(w3d::ANIM_CHANNEL_Q, 4, qs));
        }
        Ok(Some(Animation {
            num_frames: frames,
            num_pivots,
            motion,
        }))
    }

    /// `WW3DAssetManager::Get_HAnim`, loading `<after the period>.w3d` on
    /// demand; a name without a period has none.
    fn anim(&mut self, name: &[u8]) -> io::Result<Option<&Animation>> {
        let key = name.to_ascii_uppercase();
        if !self.anims.contains_key(&key) {
            let Some(dot) = name.iter().position(|&b| b == b'.') else {
                return Ok(None);
            };
            self.load_stem(&name[dot + 1..])?;
        }
        Ok(self.anims.get(&key))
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
    /// one the name is used as is, untransformed. A model without a
    /// hierarchy, or whose hierarchy is missing, has the default
    /// single-root identity tree `Animatable3DObjClass` makes. The left
    /// mesh's vertices, transformed, give the extent. `None` if the
    /// model or its left mesh is missing, as the original then has no
    /// bridge; a left piece that is not a mesh has no vertices to
    /// measure.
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
            let pose = match &tree {
                Some(tree) => base_pose(tree, &Matrix3D::IDENTITY, None)?,
                None => vec![Matrix3D::IDENTITY],
            };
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
            return Ok(None);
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

/// The template of the object's drawable: its own, or while it is disguised
/// the one `StealthUpdate::changeVisualDisguise` made a new drawable of.
/// Everything asked of the drawable (its bones, barrels and launch points)
/// is that template's art, with the object's own condition flags, which the
/// new drawable is given.
pub fn drawable_template(list: &ObjectList, object: usize) -> usize {
    let o = &list.objects[object];
    o.modules
        .iter()
        .rev()
        .find_map(|m| match m.state {
            ModuleState::Stealth {
                drawable_template, ..
            } => drawable_template,
            _ => None,
        })
        .unwrap_or(o.template)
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
    let condition = model_condition(list, ctx, object)?;
    pristine_bone_transforms_for_condition(list, ctx, object, condition, prefix, start, max)
}

/// `Object::getMultiLogicalBonePosition(prefix, max, positions, NULL,
/// FALSE)`: the positions, in the object's space, of the bones
/// `prefix01` onward ([`pristine_bone_transforms`] from index 1). For
/// the client: it reads the art and the object, and changes nothing.
pub fn multi_logical_bone_positions(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    prefix: &[u8],
    max: usize,
) -> io::Result<Vec<[f32; 3]>> {
    let bones = pristine_bone_transforms(list, ctx, object, prefix, 1, max)?;
    Ok(bones.iter().map(Matrix3D::translation).collect())
}

/// [`pristine_bone_transforms`] with the drawable's condition flags set to
/// `condition`, as a caller that switches them around the lookup
/// (`clearAndSetModelConditionFlags`, then `replaceModelConditionFlags`)
/// sees them.
pub(crate) fn pristine_bone_transforms_for_condition(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    condition: u128,
    prefix: &[u8],
    start: usize,
    max: usize,
) -> io::Result<Vec<Matrix3D>> {
    let thing = &ctx.things.templates[drawable_template(list, object)];
    let mut out = Vec::new();
    let Some(art) = ctx.art else {
        return Ok(out);
    };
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
) -> io::Result<Rc<PristineBones>> {
    use std::hash::{Hash, Hasher};
    let in_final_frame = state.flags & PRISTINE_BONE_POS_IN_FINAL_FRAME != 0;
    let anim = state
        .animations
        .first()
        .map(|a| (a.name.as_slice(), in_final_frame));
    // The module's extras the state does not already name, lower-case, in
    // order and each once.
    let mut extras: Vec<Vec<u8>> = Vec::new();
    for bone in &draw.extra_public_bones {
        let lower = bone.to_ascii_lowercase();
        if !bone.is_empty()
            && !bone.eq_ignore_ascii_case(b"None")
            && !state.public_bones.contains(&lower)
            && !extras.contains(&lower)
        {
            extras.push(lower);
        }
    }
    let names = || {
        art.standard_public_bones
            .iter()
            .chain(&state.public_bones)
            .chain(&extras)
    };
    // The parts of the key `pristine_bones` builds, hashed where they stand.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    state.model_name.len().hash(&mut hasher);
    for b in &state.model_name {
        b.to_ascii_uppercase().hash(&mut hasher);
    }
    scale.to_bits().hash(&mut hasher);
    match anim {
        Some((name, last)) => {
            name.len().hash(&mut hasher);
            for b in name {
                b.to_ascii_uppercase().hash(&mut hasher);
            }
            last.hash(&mut hasher);
        }
        None => usize::MAX.hash(&mut hasher),
    }
    for name in names() {
        name.hash(&mut hasher);
    }
    let hash = hasher.finish();
    let upper_eq = |a: &[u8], b: &[u8]| {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| *x == y.to_ascii_uppercase())
    };
    let same = |key: &BonesKey| {
        upper_eq(&key.0, &state.model_name)
            && key.1 == scale.to_bits()
            && match (&key.2, anim) {
                (None, None) => true,
                (Some((k, kl)), Some((n, l))) => *kl == l && upper_eq(k, n),
                _ => false,
            }
            && key.3.len() == names().count()
            && key.3.iter().zip(names()).all(|(a, b)| a == b)
    };
    let found = art
        .state_bones
        .get(&hash)
        .and_then(|bucket| bucket.iter().find(|(key, _)| same(key)))
        .map(|(_, bones)| bones.clone());
    let owned: Vec<Vec<u8>> = if found.is_none() {
        names().cloned().collect()
    } else {
        Vec::new()
    };
    if let Some(bones) = found {
        return Ok(bones);
    }
    let bones = Rc::new(
        art.pristine_bones(
            &state.model_name,
            scale,
            anim,
            owned.iter().map(Vec::as_slice),
        )?
        .clone(),
    );
    let key = (
        state.model_name.to_ascii_uppercase(),
        scale.to_bits(),
        anim.map(|(name, last)| (name.to_ascii_uppercase(), last)),
        owned,
    );
    art.state_bones
        .entry(hash)
        .or_default()
        .push((key, bones.clone()));
    Ok(bones)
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
    let thing = &ctx.things.templates[drawable_template(list, object)];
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
/// transform, with the turret's art angle and pitch, and the turret's turn and
/// pitch bones' positions, moved by the bone the module is attached to.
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
    let thing = &ctx.things.templates[drawable_template(list, object)];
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
        let (mut turn, mut pitch) = ([0.0; 3], [0.0; 3]);
        if let Some(tur) = turret {
            // `CACHE_ATTACH_BONE` is defined (`W3DModelDraw.h`): the launch
            // transform is not moved to the bone the module is attached to.
            // That bone's pristine translation, unturned and zero when the
            // drawable lacks it (`getAttachToDrawableBoneOffset`), moves the
            // turret's turn and pitch positions instead.
            let attach = if draw.attach_to_drawable_bone.is_empty() {
                None
            } else {
                let pivot = pristine_bone_transforms(
                    list,
                    ctx,
                    object,
                    &draw.attach_to_drawable_bone,
                    0,
                    1,
                )?;
                Some(pivot.first().map_or([0.0; 3], |m| m.translation()))
            };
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
            if let Some(offset) = attach {
                for c in 0..3 {
                    turn[c] += offset[c];
                    pitch[c] += offset[c];
                }
            }
        }
        return Ok(Some((launch, turn, pitch)));
    }
    Ok(None)
}

/// `Object::getSingleLogicalBonePositionOnTurret`: the named bone's pristine
/// transform in model space, turned about the turret's logic position by the
/// turret's logic angle, then through the object's transform. `None` when
/// there is no drawable or AI, or no draw module's state has such a bone (the
/// original returns false). The bone is the first draw module's that has it
/// (`Drawable::getPristineBonePositions`); the turret position is
/// [`turret_rotation_position`]'s, which the last draw module sets.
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
    let thing = &ctx.things.templates[drawable_template(list, object)];
    let condition = model_condition(list, ctx, object)?;
    let turret_position = turret_rotation_position(list, ctx, object, condition, which_turret)?;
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
        // `turnAdjustment` starts as the literal identity, and the compiler
        // folds `In_Place_Pre_Rotate_Z`'s third column (`c*0 - s*0`,
        // `s*0 + c*0`) to `+0.0`; the generic sums give `-0.0` in the second
        // row when the sine and cosine are both negative. ShockWave crafted
        // a4: an Overlord's propaganda tower, whose turret had turned past
        // -pi/2, took a `-0.0` where retail's has `+0.0`.
        turn.0[0][2] = 0.0;
        turn.0[1][2] = 0.0;
        turn.translate(turret_position.map(|c| -c));
        // `boneLogicTransform.mul` and `convertBonePosToWorldPos`'s inlined
        // product both sum as the compiled `Matrix3D::mul`, on the x87: an
        // Overlord's denormal tilt rounds only at the store.
        let bone_logic = Matrix3D::multiply_retail_x87(&turn, &bone_offset);
        return Ok(Some(Matrix3D::multiply_retail_x87(
            &object_transform(list, object),
            &bone_logic,
        )));
    }
    Ok(None)
}

/// The `turretRotPos` that `Drawable::getProjectileLaunchOffset` leaves when
/// asked with no launch transform (as `getSingleLogicalBonePositionOnTurret`
/// asks). With no launch transform every draw module's
/// `W3DModelDraw::getProjectileLaunchOffset` returns false, so the drawable
/// asks them all, and each one with a best state for the condition zeroes
/// the position and sets it again: the turret angle bone of its own state
/// (zero when the state names none or lacks it), moved by the attach bone's
/// offset (`CACHE_ATTACH_BONE`). The last such module's answer stands, so
/// ShockWave's Emperor, whose second module (`ModuleTag_ArtArmor01`, the
/// armor art) names no turret bone, turns its riders about the model's
/// origin rather than its turret bone.
fn turret_rotation_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    condition: u128,
    which_turret: usize,
) -> io::Result<[f32; 3]> {
    let Some(library) = ctx.art else {
        return Ok([0.0; 3]);
    };
    let thing = &ctx.things.templates[drawable_template(list, object)];
    // `Coord3D turretPosition` starts uninitialized; every drawable with an
    // AI has a model draw, so it is always set.
    let mut position = [0.0; 3];
    for nugget in &thing.draw_modules {
        let Some(draw) = model_draw_data(&ctx.things.module_data[nugget.data].data) else {
            continue;
        };
        let Some(state) = find_best_info(draw, condition) else {
            continue;
        };
        position = [0.0; 3];
        let key = state.turrets.get(which_turret).map(|info| info.angle_key);
        if let Some(name) = key.and_then(|key| ctx.name_keys.key_to_name(key)) {
            let name = name.to_ascii_lowercase();
            let bones = state_bones(&mut library.borrow_mut(), thing.asset_scale, draw, state)?;
            if let Some((_, m)) = bones.iter().find(|(n, _)| *n == name) {
                position = m.translation();
            }
        }
        if !draw.attach_to_drawable_bone.is_empty() {
            let pivot =
                pristine_bone_transforms(list, ctx, object, &draw.attach_to_drawable_bone, 0, 1)?;
            let offset = pivot.first().map_or([0.0; 3], |m| m.translation());
            for c in 0..3 {
                position[c] += offset[c];
            }
        }
    }
    Ok(position)
}

/// The index of a model condition in [`MODEL_CONDITION_NAMES`] as a bit.
pub fn condition_bit(name: &str) -> u128 {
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
/// door, an animation-steered turn and a `PowerPlantUpdate`'s rods). The
/// construction conditions are derived from the object's status and
/// construction percent because the port keeps no drawable flags:
/// `DozerAIUpdate` and `WorkerAIUpdate` set `AWAITING_CONSTRUCTION` when
/// they make the site and switch it to `PARTIALLY_CONSTRUCTED` and
/// `ACTIVELY_BEING_CONSTRUCTED` when they start building (a positive
/// percent, or a dozer that reached its action position and set those two
/// in `module_conditions` while the percent is still zero; a dozer deleted
/// mid-build leaves both, since `DozerAIUpdate::onDelete` cancels its tasks
/// before its loop that would clear `ACTIVELY_BEING_CONSTRUCTED`), and
/// `BuildAssistant` shows the same scaffold while a sale's percent is
/// positive and switches it to `SOLD` once the percent crosses zero.
/// `CONSTRUCTION_COMPLETE` is not derived: only a producing factory's
/// `ProductionUpdate` sets it, as it sets `ACTIVELY_CONSTRUCTING` while
/// its queue holds anything. `ActiveBody::internalChangeHealth` does not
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
        } else if o.construction_percent == 0.0
            && o.module_conditions & condition_bit("PARTIALLY_CONSTRUCTED") == 0
        {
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

/// `Cos` and `Sin` of the retail build: the x87 `fcos`/`fsin`
/// instructions (`reference/ea-wwmath.h:345-380`), which compute at the
/// unit's extended precision and round once to `Real` on store. The
/// double-precision result rounded to single precision matches every x87
/// value on the Kana replay's angles (`test
/// x87_sin_cos_matches_the_reference_angles`).
pub fn sin_cos_x87(angle: f32) -> (f32, f32) {
    oxide_hour_core::fast_math::x87_sin_cos(angle)
}

/// `Thing::setOrientation`'s rotation: z up, x along the angle (`u`),
/// `y = z x u` and `x = y x z` by `Coord3D::crossProduct`.
///
/// The compiler folds the cross products with the literal `z = (0,0,1)`
/// and `u.z = 0` operands, so the two z rows reduce to signed zeros rather
/// than the generic formula's: `y.x` is the unary negation of `Sin` (so
/// `-0.0` at a zero angle), `x.y` is `+0 - y.x` (so `+0.0` for either
/// sign of a zero sine: a dozer told to build at the angle `-0.0` gets
/// `[1, +0; +0, 1]`), and both `y.z` and `x.z` are `+0.0`
/// (`reference/ea-Thing.cpp:222-235`, whose `m_transform.Set` stores
/// `x.x,y.x,z.x` then `x.y,y.y,z.y` then `x.z,y.z,z.z`).
pub fn orientation_rotation(angle: f32) -> [[f32; 3]; 3] {
    let (sin, cos) = sin_cos_x87(angle);
    let y_x = -sin;
    let x_y = 0.0 - y_x;
    [[cos, y_x, 0.0], [x_y, cos, 0.0], [0.0, 0.0, 1.0]]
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

#[cfg(test)]
mod tests {
    use super::*;

    fn f(bits: u32) -> f32 {
        f32::from_bits(bits)
    }

    fn bits(m: &Matrix3D) -> [u32; 12] {
        [
            m.0[0][0].to_bits(),
            m.0[0][1].to_bits(),
            m.0[0][2].to_bits(),
            m.0[0][3].to_bits(),
            m.0[1][0].to_bits(),
            m.0[1][1].to_bits(),
            m.0[1][2].to_bits(),
            m.0[1][3].to_bits(),
            m.0[2][0].to_bits(),
            m.0[2][1].to_bits(),
            m.0[2][2].to_bits(),
            m.0[2][3].to_bits(),
        ]
    }

    fn matrix(rows: [[u32; 4]; 3]) -> Matrix3D {
        Matrix3D(rows.map(|row| row.map(f)))
    }

    /// Two products of half a denormal step: `f32` arithmetic rounds each
    /// to zero, while the x87 keeps them in its register's exponent range
    /// and only the store rounds their sum, one step.
    #[test]
    fn x87_multiply_keeps_denormal_products_until_the_store() {
        let half = 0x3F00_0000;
        let a = matrix([
            [0x3F80_0000, 0, 0, 0],
            [half, half, 0, 0],
            [0, 0, 0x3F80_0000, 0],
        ]);
        let b = matrix([[0, 0, 1, 0], [0, 0, 1, 0], [0, 0, 0, 0]]);
        assert_eq!(Matrix3D::multiply_retail(&a, &b).0[1][2].to_bits(), 0);
        assert_eq!(Matrix3D::multiply_retail_x87(&a, &b).0[1][2].to_bits(), 1);
    }

    /// `Locomotor::rotateTowardsPosition`'s turn about the pivot
    /// (`mtx.mul(tmp, *obj->getTransformMatrix())`,
    /// `reference/community-Locomotor.cpp:2279-2285`) for crafted
    /// e2-air-2v2's Humvee 4314 at frame 19777, whose Z axis has drifted by
    /// denormal steps. `f32` products give 0x8E6 for the Y row's Z; the x87
    /// gives 0x8E5, which the frame's physics rotations then carry to the
    /// oracle's 0x8EC at frame 19778.
    #[test]
    fn x87_multiply_turns_a_denormal_z_axis_as_retail() {
        let tmp = matrix([
            [0x3F7E9CA0, 0x3DD4FD50, 0, 0xC2ABD860],
            [0xBDD4FD50, 0x3F7E9CA0, 0, 0x43915B26],
            [0, 0, 0x3F800000, 0],
        ]);
        let transform = matrix([
            [0xBDB3AE9C, 0x3F7F0349, 0x800006AD, 0x452B8590],
            [0xBF7F0349, 0xBDB3AE9C, 0x0000083F, 0x44710A3A],
            [0x00000780, 0x00000780, 0x3F800000, 0x41200000],
        ]);
        assert_eq!(
            Matrix3D::multiply(&tmp, &transform).0[1][2].to_bits(),
            0x8E6
        );
        assert_eq!(
            bits(&Matrix3D::multiply_retail_x87(&tmp, &transform)),
            [
                0xBE43701E, 0x3F7B4B4E, 0x800005C8, 0x452B7D0A, //
                0xBF7B4B4E, 0xBE43701E, 0x000008E5, 0x44710F07, //
                0x00000780, 0x00000780, 0x3F800000, 0x41200000,
            ]
        );
    }

    /// The first `ToppleUpdate::update` of 00-31-22's object 86: the Z
    /// pre-rotation stores both trig results as `Real`, then the inlined
    /// X/Y pre-rotations keep the `fsin` result extended.  The expected
    /// bits are the oracle's `topl 1985 obj 86 update` matrix.
    #[test]
    fn topple_update_keeps_sine_extended() {
        let mut m = Matrix3D([
            [f(0xBF7B_3E76), f(0x3E44_779D), 0.0, f(0x435B_FAF6)],
            [f(0xBE44_779D), f(0xBF7B_3E76), 0.0, f(0x44A1_A526)],
            [0.0, 0.0, f(0x3F80_0000), f(0x423B_8000)],
        ]);
        m.pre_rotate_z(f(0x3EE7_A658));
        assert_eq!(
            bits(&m),
            [
                0xBF4C_7E12,
                0x3F1A_025A,
                0,
                0x435B_FAF6,
                0xBF1A_025A,
                0xBF4C_7E12,
                0,
                0x44A1_A526,
                0,
                0,
                0x3F80_0000,
                0x423B_8000,
            ]
        );
        let vel = f(0x3E83_C5AF);
        let dir = [f(0xBF63_E8DC), f(0x3EE9_2E0B)];
        m.pre_rotate_x(-vel * dir[1]);
        m.pre_rotate_y(vel * dir[0]);
        assert_eq!(
            bits(&m),
            [
                0xBF4B_3D1E,
                0x3F10_8D75,
                0xBE66_FB96,
                0x435B_FAF6,
                0xBF18_F3D3,
                0xBF4B_16DE,
                0x3DEF_80A0,
                0x44A1_A526,
                0xBDE7_3F91,
                0x3E69_1378,
                0x3F77_994B,
                0x423B_8000,
            ]
        );
    }

    #[test]
    fn float_to_int_floor_wraps_its_mask_for_magnitudes_from_one_to_two() {
        // Exponent 0 makes the mask `(1<<31)-1`, which wraps to INT_MAX.
        assert_eq!(float_to_int_floor(1.0), 1);
        assert_eq!(float_to_int_floor(1.5), 1);
        assert_eq!(float_to_int_floor(-1.0), -1);
        assert_eq!(float_to_int_floor(-1.5), -2);
        // Exponent -32: the count 63 is taken modulo 32 as well.
        assert_eq!(float_to_int_floor(f32::from_bits(0x2F80_0000)), 0);
        assert_eq!(float_to_int_floor(-f32::from_bits(0x2F80_0000)), -1);
        assert_eq!(float_to_int_floor(-2.0), -2);
        assert_eq!(float_to_int_floor(0.5), 0);
    }

    #[test]
    fn a_scorch_object_lays_its_radius_and_type_and_others_none() {
        use oxide_hour_core::dict::{Dict, DictValue};
        use oxide_hour_core::name_key::NameKeyGenerator;
        use oxide_hour_map::map_object::MO_SCORCH;
        let mut keys = NameKeyGenerator::new();
        let mut properties = Dict::default();
        properties.set(keys.name_to_key(b"objectRadius"), DictValue::Real(30.0));
        properties.set(keys.name_to_key(b"scorchType"), DictValue::Int(2));
        let object = |runtime_flags, properties| MapObject {
            location: [10.0, 20.0, 0.0],
            name: b"Scorch".to_vec(),
            angle: 0.0,
            flags: 0,
            properties,
            runtime_flags,
        };
        let objects = [
            object(MO_SCORCH, properties),
            object(0, Dict::default()),
            object(MO_SCORCH, Dict::default()),
        ];
        let next = keys.next_id();
        let marks = map_scorches(&objects, &keys);
        assert_eq!(keys.next_id(), next, "no key is made");
        assert_eq!(
            marks,
            [([10.0, 20.0, 0.0], 30.0, 2), ([10.0, 20.0, 0.0], 0.0, 0)]
        );
    }

    /// f3-fallenempiregen-base-2v2 frame 34027: a swaying ShockBombParachute
    /// puts its PARA_ATTCH bone in the world through
    /// `convertBonePosToWorldPos`, whose summation order retail logged as
    /// the attach offset BF477000 BE47C048; the plain order is 4 ulps off
    /// in y, and put the ShockParaBomb rider 1 ulp off at frame 34028.
    #[test]
    fn bone_pos_to_world_sums_in_convert_bone_pos_order() {
        let chute = matrix([
            [0x3F7E78FF, 0xBB813FA8, 0x3DDF3C5A, 0x449DB73E],
            [0xBC02C895, 0x3F7E791B, 0x3DDEC040, 0x3F6917FC],
            [0xBDDEC868, 0xBDDF3436, 0x3F7CF25E, 0x42F75CAC],
        ]);
        let bone = [f(0xBF43B230), f(0xBE3AC8BC), f(0xBE3AE9B0)];
        let world = chute.bone_pos_to_world_retail(bone);
        let offset = [0, 1].map(|k| (world[k] - chute.0[k][3]).to_bits());
        assert_eq!(offset, [0xBF477000, 0xBE47C048]);
        let plain = chute.transform_vector(bone);
        assert_eq!((plain[1] - chute.0[1][3]).to_bits(), 0xBE47C04C);
    }
}
