//! W3D hierarchy animations for drawing: `HRawAnimClass` (`ANIMATION`)
//! and `HCompressedAnimClass` (`COMPRESSED_ANIMATION`, time-coded or
//! adaptive-delta), read into per-pivot channels and sampled as the
//! original samples them.
//!
//! - Raw (`hrawanim.cpp`, `motchan.h`): each channel holds a value per
//!   frame from its first frame to its last; outside them it is the
//!   identity (0, or the quaternion 0,0,0,1). `HTreeClass::Anim_Update`'s
//!   raw overload samples the frame rounded to an integer (`Float_To_Long`,
//!   x87 round to nearest) with no interpolation, and a frame past the end
//!   is frame 0.
//! - Time-coded (`TimeCodedMotionChannelClass`): packets of a time code and
//!   a vector; the packet at or before the frame is lerped (quaternions
//!   `Fast_Slerp`ed) towards the next, unless the next is flagged binary
//!   movement (`W3D_TIMECODED_BINARY_MOVEMENT_FLAG`) or there is none.
//! - Adaptive delta (`AdaptiveDeltaMotionChannelClass`): the first frame's
//!   values, then for each 16 frames a 9-byte packet per vector element (a
//!   filter-table index and 16 signed nybbles); each frame adds
//!   `nybble * filtertable[index] * Scale` to the one before. Sampling lerps
//!   (slerps) between the frame's floor and the next, both clamped to the
//!   last frame.
//!
//! - Visibility (`BitChannelClass`, `TimeCodedBitChannelClass`): only
//!   `BIT_CHANNEL_VIS` channels are kept (`add_bit_channel`). A pivot with
//!   one is shown on a frame whose bit is set: raw, the bit at the whole
//!   frame `Anim_Update` samples, the default outside the channel's frames;
//!   time-coded, the last time code at or before the truncated frame (the
//!   first before them all). Without one it is shown.

use crate::w3d::{
    chunks, W3D_CHUNK_ANIMATION, W3D_CHUNK_ANIMATION_CHANNEL, W3D_CHUNK_ANIMATION_HEADER,
    W3D_CHUNK_COMPRESSED_ANIMATION, W3D_CHUNK_COMPRESSED_ANIMATION_HEADER, W3D_NAME_LEN,
};

pub const W3D_CHUNK_COMPRESSED_ANIMATION_CHANNEL: u32 = 0x282;
pub const W3D_CHUNK_BIT_CHANNEL: u32 = 0x203;
pub const W3D_CHUNK_COMPRESSED_BIT_CHANNEL: u32 = 0x283;

/// `BIT_CHANNEL_VIS`.
pub const BIT_CHANNEL_VIS: u8 = 0;

/// `W3D_TIMECODED_BIT_MASK`.
pub const TIMECODED_BIT_MASK: u32 = 0x8000_0000;

pub const ANIM_CHANNEL_X: u8 = 0;
pub const ANIM_CHANNEL_Y: u8 = 1;
pub const ANIM_CHANNEL_Z: u8 = 2;
pub const ANIM_CHANNEL_Q: u8 = 6;

pub const ANIM_FLAVOR_TIMECODED: u16 = 0;
pub const ANIM_FLAVOR_ADAPTIVE_DELTA: u16 = 1;

/// `W3D_TIMECODED_BINARY_MOVEMENT_FLAG`.
pub const BINARY_MOVEMENT_FLAG: u32 = 0x8000_0000;

/// One channel's motion data.
#[derive(Debug, Clone, PartialEq)]
pub enum Channel {
    /// `MotionChannelClass`: `len` floats per frame, first to last frame.
    Raw {
        first: u32,
        last: u32,
        len: usize,
        data: Vec<f32>,
    },
    /// `TimeCodedMotionChannelClass`: each packet's time code (with its
    /// binary movement flag) and `len` floats.
    TimeCoded {
        len: usize,
        times: Vec<u32>,
        values: Vec<f32>,
    },
    /// `AdaptiveDeltaMotionChannelClass`, decoded: `len` floats for each
    /// of the channel's frames.
    Decoded {
        frames: u32,
        len: usize,
        values: Vec<f32>,
    },
}

/// A visibility channel.
#[derive(Debug, Clone, PartialEq)]
pub enum BitChannel {
    /// `BitChannelClass`: a bit per frame from `first` to `last`, the
    /// default outside them.
    Raw {
        first: u32,
        last: u32,
        default: bool,
        bits: Vec<u8>,
    },
    /// `TimeCodedBitChannelClass`: time codes, each with its bit in
    /// [`TIMECODED_BIT_MASK`].
    TimeCoded { codes: Vec<u32> },
}

impl BitChannel {
    /// `Get_Bit` at a whole frame.
    pub fn bit(&self, frame: i64) -> bool {
        match self {
            BitChannel::Raw {
                first,
                last,
                default,
                bits,
            } => {
                if frame < i64::from(*first) || frame > i64::from(*last) {
                    return *default;
                }
                let bit = (frame - i64::from(*first)) as usize;
                bits.get(bit / 8).is_some_and(|b| b & (1 << (bit % 8)) != 0)
            }
            BitChannel::TimeCoded { codes } => {
                let idx = codes
                    .iter()
                    .position(|c| frame < i64::from(c & !TIMECODED_BIT_MASK))
                    .unwrap_or(codes.len())
                    .saturating_sub(1);
                codes
                    .get(idx)
                    .is_some_and(|c| c & TIMECODED_BIT_MASK == TIMECODED_BIT_MASK)
            }
        }
    }
}

/// A pivot's translation, rotation and visibility channels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PivotMotion {
    pub x: Option<Channel>,
    pub y: Option<Channel>,
    pub z: Option<Channel>,
    pub q: Option<Channel>,
    pub vis: Option<BitChannel>,
}

/// A hierarchy animation, by pivot index.
#[derive(Debug, Clone, PartialEq)]
pub struct Animation {
    pub name: Vec<u8>,
    pub hierarchy_name: Vec<u8>,
    pub num_frames: u32,
    pub frame_rate: f32,
    /// Raw animations sample whole frames.
    pub raw: bool,
    pub pivots: Vec<PivotMotion>,
}

/// `AdaptiveDeltaMotionChannelClass`'s filter table.
pub fn filter_table() -> [f32; 256] {
    let mut t = [0.0f32; 256];
    let fixed = [
        0.000_000_01f32,
        0.000_000_1,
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
        100_000.0,
        1_000_000.0,
        10_000_000.0,
    ];
    t[..16].copy_from_slice(&fixed);
    for i in 0..240 {
        let ratio = i as f32 / 240.0;
        t[16 + i] = 1.0 - (90.0f32 * ratio).to_radians().sin();
    }
    t
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

fn f32_at(d: &[u8], at: usize) -> Option<f32> {
    u32_at(d, at).map(f32::from_bits)
}

fn name_at(d: &[u8], at: usize) -> Option<Vec<u8>> {
    let raw = d.get(at..at + W3D_NAME_LEN)?;
    let end = raw.iter().position(|&b| b == 0).unwrap_or(W3D_NAME_LEN);
    Some(raw[..end].to_vec())
}

impl Animation {
    /// `HAnimClass::Get_Name`: `HIERARCHY.ANIMATION`.
    pub fn full_name(&self) -> Vec<u8> {
        let mut n = self.hierarchy_name.clone();
        n.push(b'.');
        n.extend_from_slice(&self.name);
        n
    }

    fn slot(&mut self, pivot: usize, kind: u8) -> Option<&mut Option<Channel>> {
        if pivot >= 4096 {
            return None;
        }
        if self.pivots.len() <= pivot {
            self.pivots.resize_with(pivot + 1, PivotMotion::default);
        }
        let p = &mut self.pivots[pivot];
        match kind {
            ANIM_CHANNEL_X => Some(&mut p.x),
            ANIM_CHANNEL_Y => Some(&mut p.y),
            ANIM_CHANNEL_Z => Some(&mut p.z),
            ANIM_CHANNEL_Q => Some(&mut p.q),
            _ => None,
        }
    }

    fn pivot_mut(&mut self, pivot: usize) -> Option<&mut PivotMotion> {
        if pivot >= 4096 {
            return None;
        }
        if self.pivots.len() <= pivot {
            self.pivots.resize_with(pivot + 1, PivotMotion::default);
        }
        self.pivots.get_mut(pivot)
    }

    /// `Get_Visibility`, as `HTreeClass::Anim_Update` asks it: whether the
    /// pivot is shown at `frame` (raw: the frame `sample` reads; compressed:
    /// the frame truncated).
    pub fn visible(&self, pivot: usize, frame: f32) -> bool {
        let Some(vis) = self.pivots.get(pivot).and_then(|p| p.vis.as_ref()) else {
            return true;
        };
        let f = if self.raw {
            let f = frame.round_ties_even() as i64;
            if f >= i64::from(self.num_frames) {
                0
            } else {
                f
            }
        } else {
            frame as i64
        };
        vis.bit(f)
    }

    /// The pivot's translation and rotation (x, y, z, w) at `frame`,
    /// identity where it has no channel.
    pub fn sample(&self, pivot: usize, frame: f32) -> ([f32; 3], [f32; 4]) {
        let Some(p) = self.pivots.get(pivot) else {
            return ([0.0; 3], [0.0, 0.0, 0.0, 1.0]);
        };
        if self.raw {
            // Float_To_Long: round to nearest.
            let mut f = frame.round_ties_even() as i64;
            if f >= i64::from(self.num_frames) {
                f = 0;
            }
            let one = |c: &Option<Channel>| {
                let mut v = [0.0f32; 4];
                if let Some(c) = c {
                    c.raw_vector(f, &mut v);
                }
                v[0]
            };
            let q = p.q.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |c| {
                let mut v = [0.0, 0.0, 0.0, 1.0];
                c.raw_vector(f, &mut v);
                v
            });
            return ([one(&p.x), one(&p.y), one(&p.z)], q);
        }
        let one = |c: &Option<Channel>| c.as_ref().map_or(0.0, |c| c.scalar(frame));
        let q = p.q.as_ref().map_or([0.0, 0.0, 0.0, 1.0], |c| c.quat(frame));
        ([one(&p.x), one(&p.y), one(&p.z)], q)
    }
}

impl Channel {
    /// `MotionChannelClass::Get_Vector` (and `_As_Quat`) at a whole frame.
    fn raw_vector(&self, frame: i64, out: &mut [f32; 4]) {
        if let Channel::Raw {
            first,
            last,
            len,
            data,
        } = self
        {
            if frame < i64::from(*first) || frame > i64::from(*last) {
                *out = if *len == 4 {
                    [0.0, 0.0, 0.0, 1.0]
                } else {
                    [0.0; 4]
                };
                return;
            }
            let at = (frame - i64::from(*first)) as usize * len;
            for (i, o) in out.iter_mut().enumerate().take((*len).min(4)) {
                *o = data.get(at + i).copied().unwrap_or(0.0);
            }
        }
    }

    /// The packet index `get_index` finds: the last whose time is at or
    /// before the frame (the first if none is).
    fn packet(times: &[u32], frame: u32) -> usize {
        let t = |i: usize| times[i] & !BINARY_MOVEMENT_FLAG;
        let n = times.len();
        if frame >= t(n - 1) {
            return n - 1;
        }
        // The last index whose time is <= frame.
        let after = times[..n - 1].partition_point(|&x| (x & !BINARY_MOVEMENT_FLAG) <= frame);
        after.saturating_sub(1)
    }

    /// The vector at `frame`, interpolated with `mix`.
    fn interpolated(&self, frame: f32, out: &mut [f32; 4], quat: bool) {
        match self {
            Channel::TimeCoded { len, times, values } => {
                if times.is_empty() {
                    return;
                }
                let len = *len;
                let at = |i: usize, out: &mut [f32; 4]| {
                    for (k, o) in out.iter_mut().enumerate().take(len.min(4)) {
                        *o = values.get(i * len + k).copied().unwrap_or(0.0);
                    }
                };
                // `tc0 = frame`: a float to unsigned truncation.
                let i = Self::packet(times, frame.max(0.0) as u32);
                if i == times.len() - 1 || times[i + 1] & BINARY_MOVEMENT_FLAG != 0 {
                    at(i, out);
                    return;
                }
                let t1 = (times[i] & !BINARY_MOVEMENT_FLAG) as f32;
                let t2 = (times[i + 1] & !BINARY_MOVEMENT_FLAG) as f32;
                let ratio = (frame - t1) / (t2 - t1);
                let (mut a, mut b) = ([0.0; 4], [0.0; 4]);
                at(i, &mut a);
                at(i + 1, &mut b);
                mix(&a, &b, ratio, quat, out);
            }
            Channel::Decoded {
                frames,
                len,
                values,
            } => {
                if *frames == 0 {
                    return;
                }
                let f1 = frame.max(0.0) as u32;
                let ratio = frame - f1 as f32;
                let at = |f: u32, out: &mut [f32; 4]| {
                    let f = f.min(frames - 1) as usize;
                    for (k, o) in out.iter_mut().enumerate().take((*len).min(4)) {
                        *o = values.get(f * len + k).copied().unwrap_or(0.0);
                    }
                };
                let (mut a, mut b) = ([0.0; 4], [0.0; 4]);
                at(f1, &mut a);
                at(f1.saturating_add(1), &mut b);
                mix(&a, &b, ratio, quat, out);
            }
            Channel::Raw { .. } => self.raw_vector(frame.round_ties_even() as i64, out),
        }
    }

    /// A translation channel's value at `frame`.
    pub fn scalar(&self, frame: f32) -> f32 {
        let mut v = [0.0; 4];
        self.interpolated(frame, &mut v, false);
        v[0]
    }

    /// A rotation channel's quaternion at `frame`.
    pub fn quat(&self, frame: f32) -> [f32; 4] {
        let mut v = [0.0, 0.0, 0.0, 1.0];
        self.interpolated(frame, &mut v, true);
        v
    }
}

fn mix(a: &[f32; 4], b: &[f32; 4], ratio: f32, quat: bool, out: &mut [f32; 4]) {
    if quat {
        *out = fast_slerp(*a, *b, ratio);
    } else {
        for k in 0..4 {
            out[k] = a[k] + (b[k] - a[k]) * ratio;
        }
    }
}

/// `Fast_Slerp`: the shorter arc from `p` to `q`; a linear blend when they
/// nearly match.
pub fn fast_slerp(p: [f32; 4], q: [f32; 4], alpha: f32) -> [f32; 4] {
    let mut cos_t = p[0] * q[0] + p[1] * q[1] + p[2] * q[2] + p[3] * q[3];
    let flip = cos_t < 0.0;
    if flip {
        cos_t = -cos_t;
    }
    // WWMATH_EPSILON is 0.0001.
    let (beta, mut alpha) = if 1.0 - cos_t < 0.0001 * 0.0001 {
        (1.0 - alpha, alpha)
    } else {
        let theta = cos_t.min(1.0).acos();
        let oo_sin = 1.0 / theta.sin();
        (
            (theta - alpha * theta).sin() * oo_sin,
            (alpha * theta).sin() * oo_sin,
        )
    };
    if flip {
        alpha = -alpha;
    }
    [0, 1, 2, 3].map(|k| beta * p[k] + alpha * q[k])
}

/// `MotionChannelClass::Load_W3D`: the `W3dAnimChannelStruct` then its
/// frames' values.
fn read_raw_channel(d: &[u8]) -> Option<(usize, u8, Channel)> {
    let first = u16_at(d, 0)?;
    let last = u16_at(d, 2)?;
    let len = usize::from(u16_at(d, 4)?);
    let kind = u16_at(d, 6)?;
    let pivot = usize::from(u16_at(d, 8)?);
    let frames = usize::from(last.checked_sub(first)?) + 1;
    let count = frames * len;
    if count == 0 {
        return None;
    }
    let data = (0..count)
        .map(|i| f32_at(d, 12 + i * 4))
        .collect::<Option<Vec<f32>>>()?;
    Some((
        pivot,
        kind as u8,
        Channel::Raw {
            first: u32::from(first),
            last: u32::from(last),
            len,
            data,
        },
    ))
}

/// `BitChannelClass::Load_W3D`: its pivot, type and channel.
fn read_raw_bit_channel(d: &[u8]) -> Option<(usize, u8, BitChannel)> {
    let first = u16_at(d, 0)?;
    let last = u16_at(d, 2)?;
    let kind = u16_at(d, 4)?;
    let pivot = usize::from(u16_at(d, 6)?);
    let default = *d.get(8)? != 0;
    let bytes = (usize::from(last.checked_sub(first)?) + 1).div_ceil(8);
    let bits = d.get(9..9 + bytes)?.to_vec();
    Some((
        pivot,
        kind as u8,
        BitChannel::Raw {
            first: u32::from(first),
            last: u32::from(last),
            default,
            bits,
        },
    ))
}

/// `TimeCodedBitChannelClass::Load_W3D`: its pivot, type and channel.
fn read_time_coded_bit_channel(d: &[u8]) -> Option<(usize, u8, BitChannel)> {
    let count = u32_at(d, 0)? as usize;
    let pivot = usize::from(u16_at(d, 4)?);
    let kind = *d.get(6)?;
    if count == 0 {
        return None;
    }
    let codes = (0..count)
        .map(|i| u32_at(d, 8 + i * 4))
        .collect::<Option<Vec<u32>>>()?;
    Some((pivot, kind, BitChannel::TimeCoded { codes }))
}

/// `add_bit_channel`: a visibility channel goes to its pivot.
fn add_bit_channel(anim: &mut Animation, read: Option<(usize, u8, BitChannel)>) -> Option<()> {
    let (pivot, kind, channel) = read?;
    if kind == BIT_CHANNEL_VIS {
        if let Some(p) = anim.pivot_mut(pivot) {
            p.vis = Some(channel);
        }
    }
    Some(())
}

/// `TimeCodedMotionChannelClass::Load_W3D`.
fn read_time_coded_channel(d: &[u8]) -> Option<(usize, u8, Channel)> {
    let count = u32_at(d, 0)? as usize;
    let pivot = usize::from(u16_at(d, 4)?);
    let len = usize::from(*d.get(6)?);
    let kind = *d.get(7)?;
    if count == 0 || len == 0 {
        return None;
    }
    let packet = len + 1;
    let mut times = Vec::with_capacity(count);
    let mut values = Vec::with_capacity(count * len);
    for i in 0..count {
        let at = 8 + i * packet * 4;
        times.push(u32_at(d, at)?);
        for k in 0..len {
            values.push(f32_at(d, at + 4 + k * 4)?);
        }
    }
    Some((pivot, kind, Channel::TimeCoded { len, times, values }))
}

/// `AdaptiveDeltaMotionChannelClass::Load_W3D` and `decompress`, for every
/// frame.
fn read_adaptive_delta_channel(d: &[u8], table: &[f32; 256]) -> Option<(usize, u8, Channel)> {
    let frames = u32_at(d, 0)?;
    let pivot = usize::from(u16_at(d, 4)?);
    let len = usize::from(*d.get(6)?);
    let kind = *d.get(7)?;
    let scale = f32_at(d, 8)?;
    if len == 0 || frames == 0 || frames > 1 << 20 {
        return None;
    }
    let data = &d[12..];
    let mut values = vec![0.0f32; frames as usize * len];
    for vi in 0..len {
        let mut last = f32_at(data, vi * 4)?;
        values[vi] = last;
        for frame in 1..frames {
            let group = ((frame - 1) >> 4) as usize;
            let fi = ((frame - 1) & 15) as usize;
            let packet = len * 4 + 9 * vi + group * 9 * len;
            // A stream cut short holds its last value.
            let (Some(&index), Some(&byte)) = (data.get(packet), data.get(packet + 1 + (fi >> 1)))
            else {
                values[frame as usize * len + vi] = last;
                continue;
            };
            let filter = table[usize::from(index)] * scale;
            let mut factor = i32::from(if fi & 1 != 0 { byte >> 4 } else { byte }) & 0xf;
            if factor & 8 != 0 {
                factor |= !0xf;
            }
            last += factor as f32 * filter;
            values[frame as usize * len + vi] = last;
        }
    }
    Some((
        pivot,
        kind,
        Channel::Decoded {
            frames,
            len,
            values,
        },
    ))
}

fn read_raw_animation(data: &[u8]) -> Option<Animation> {
    let mut anim: Option<Animation> = None;
    for chunk in chunks(data) {
        let Ok(chunk) = chunk else { break };
        match chunk.id {
            W3D_CHUNK_ANIMATION_HEADER => {
                let d = chunk.data;
                anim = Some(Animation {
                    name: name_at(d, 4)?,
                    hierarchy_name: name_at(d, 20)?,
                    num_frames: u32_at(d, 36)?,
                    frame_rate: u32_at(d, 40)? as f32,
                    raw: true,
                    pivots: Vec::new(),
                });
            }
            W3D_CHUNK_ANIMATION_CHANNEL => {
                let a = anim.as_mut()?;
                let (pivot, kind, channel) = read_raw_channel(chunk.data)?;
                if let Some(slot) = a.slot(pivot, kind) {
                    *slot = Some(channel);
                }
            }
            W3D_CHUNK_BIT_CHANNEL => {
                let a = anim.as_mut()?;
                add_bit_channel(a, read_raw_bit_channel(chunk.data))?;
            }
            _ => {}
        }
    }
    anim
}

fn read_compressed_animation(data: &[u8], table: &[f32; 256]) -> Option<Animation> {
    let mut anim: Option<Animation> = None;
    let mut flavor = 0;
    for chunk in chunks(data) {
        let Ok(chunk) = chunk else { break };
        match chunk.id {
            W3D_CHUNK_COMPRESSED_ANIMATION_HEADER => {
                let d = chunk.data;
                flavor = u16_at(d, 42)?;
                anim = Some(Animation {
                    name: name_at(d, 4)?,
                    hierarchy_name: name_at(d, 20)?,
                    num_frames: u32_at(d, 36)?,
                    frame_rate: f32::from(u16_at(d, 40)?),
                    raw: false,
                    pivots: Vec::new(),
                });
            }
            W3D_CHUNK_COMPRESSED_ANIMATION_CHANNEL => {
                let a = anim.as_mut()?;
                let read = match flavor {
                    ANIM_FLAVOR_TIMECODED => read_time_coded_channel(chunk.data),
                    ANIM_FLAVOR_ADAPTIVE_DELTA => read_adaptive_delta_channel(chunk.data, table),
                    _ => return None,
                };
                let (pivot, kind, channel) = read?;
                if let Some(slot) = a.slot(pivot, kind) {
                    *slot = Some(channel);
                }
            }
            W3D_CHUNK_COMPRESSED_BIT_CHANNEL => {
                let a = anim.as_mut()?;
                add_bit_channel(a, read_time_coded_bit_channel(chunk.data))?;
            }
            _ => {}
        }
    }
    anim
}

/// The raw and compressed animations among a W3D file's top-level chunks,
/// in file order; one that fails to load is skipped, and a truncated chunk
/// ends the file.
pub fn read_animations(file: &[u8]) -> Vec<Animation> {
    let table = filter_table();
    let mut out = Vec::new();
    for chunk in chunks(file) {
        let Ok(chunk) = chunk else { break };
        let anim = match chunk.id {
            W3D_CHUNK_ANIMATION => read_raw_animation(chunk.data),
            W3D_CHUNK_COMPRESSED_ANIMATION => read_compressed_animation(chunk.data, &table),
            _ => continue,
        };
        out.extend(anim);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: u32, data: &[u8], subs: bool) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        let size = data.len() as u32 | if subs { 0x8000_0000 } else { 0 };
        out.extend(size.to_le_bytes());
        out.extend(data);
        out
    }

    fn name(n: &[u8]) -> Vec<u8> {
        let mut v = n.to_vec();
        v.resize(W3D_NAME_LEN, 0);
        v
    }

    fn header(frames: u32, rate: u32) -> Vec<u8> {
        let mut h = 0x0004_0001u32.to_le_bytes().to_vec();
        h.extend(name(b"WALK"));
        h.extend(name(b"SKEL"));
        h.extend(frames.to_le_bytes());
        h.extend(rate.to_le_bytes());
        h
    }

    fn compressed_header(frames: u32, rate: u16, flavor: u16) -> Vec<u8> {
        let mut h = 0x0004_0001u32.to_le_bytes().to_vec();
        h.extend(name(b"WALK"));
        h.extend(name(b"SKEL"));
        h.extend(frames.to_le_bytes());
        h.extend(rate.to_le_bytes());
        h.extend(flavor.to_le_bytes());
        h
    }

    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    #[test]
    fn raw_channels_sample_whole_frames_and_identity_outside() {
        // Pivot 1: x over frames 2..4, q over frame 0..1.
        let mut x = Vec::new();
        for v in [2u16, 4, 1, u16::from(ANIM_CHANNEL_X), 1, 0] {
            x.extend(v.to_le_bytes());
        }
        x.extend(floats(&[10.0, 20.0, 30.0]));
        let mut q = Vec::new();
        for v in [0u16, 1, 4, u16::from(ANIM_CHANNEL_Q), 1, 0] {
            q.extend(v.to_le_bytes());
        }
        q.extend(floats(&[0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0]));
        let mut body = chunk(W3D_CHUNK_ANIMATION_HEADER, &header(5, 30), false);
        body.extend(chunk(W3D_CHUNK_ANIMATION_CHANNEL, &x, false));
        body.extend(chunk(W3D_CHUNK_ANIMATION_CHANNEL, &q, false));
        let file = chunk(W3D_CHUNK_ANIMATION, &body, true);
        let anims = read_animations(&file);
        assert_eq!(anims.len(), 1);
        let a = &anims[0];
        assert_eq!(a.full_name(), b"SKEL.WALK");
        assert_eq!(a.num_frames, 5);
        assert!(a.raw);
        // Frame 0: x outside its range is 0; q is the first value.
        assert_eq!(a.sample(1, 0.0), ([0.0; 3], [0.0, 0.0, 1.0, 0.0]));
        // Frame 2.6 rounds to 3: x is 20, q is outside: identity.
        assert_eq!(a.sample(1, 2.6), ([20.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]));
        // Frame 5 is past the end: frame 0.
        assert_eq!(a.sample(1, 5.0).1, [0.0, 0.0, 1.0, 0.0]);
        // A pivot without channels is the identity.
        assert_eq!(a.sample(0, 1.0), ([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn visibility_channels_hide_their_pivots() {
        // Pivot 1: frames 1..3 shown, hidden, shown; shown outside.
        let mut vis = Vec::new();
        for v in [1u16, 3, u16::from(BIT_CHANNEL_VIS), 1] {
            vis.extend(v.to_le_bytes());
        }
        vis.extend([1, 0b101]);
        let mut body = chunk(W3D_CHUNK_ANIMATION_HEADER, &header(5, 30), false);
        body.extend(chunk(W3D_CHUNK_BIT_CHANNEL, &vis, false));
        let a = &read_animations(&chunk(W3D_CHUNK_ANIMATION, &body, true))[0];
        assert!(a.visible(1, 1.0));
        // 1.6 rounds to frame 2, the hidden one.
        assert!(!a.visible(1, 1.6));
        assert!(a.visible(1, 3.0));
        assert!(a.visible(1, 4.0));
        assert!(a.visible(0, 2.0));
        // Time codes hold each bit until the next code.
        let tc = BitChannel::TimeCoded {
            codes: vec![TIMECODED_BIT_MASK, 3, 6 | TIMECODED_BIT_MASK],
        };
        let bits: Vec<bool> = (0..8).map(|f| tc.bit(f)).collect();
        assert_eq!(bits, [true, true, true, false, false, false, true, true]);
    }

    #[test]
    fn time_coded_channels_lerp_or_hold_binary_moves() {
        // Pivot 2, x: 0 at 0, 10 at 10, then a binary jump to 50 at 20.
        let mut x = 3u32.to_le_bytes().to_vec();
        x.extend(2u16.to_le_bytes());
        x.push(1);
        x.push(ANIM_CHANNEL_X);
        for (t, v) in [
            (0u32, 0.0f32),
            (10, 10.0),
            (20 | BINARY_MOVEMENT_FLAG, 50.0),
        ] {
            x.extend(t.to_le_bytes());
            x.extend(v.to_le_bytes());
        }
        // Pivot 2, q: a quarter turn about z between frames 0 and 10.
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let mut q = 2u32.to_le_bytes().to_vec();
        q.extend(2u16.to_le_bytes());
        q.push(4);
        q.push(ANIM_CHANNEL_Q);
        q.extend(0u32.to_le_bytes());
        q.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        q.extend(10u32.to_le_bytes());
        q.extend(floats(&[0.0, 0.0, h, h]));
        let mut body = chunk(
            W3D_CHUNK_COMPRESSED_ANIMATION_HEADER,
            &compressed_header(21, 15, ANIM_FLAVOR_TIMECODED),
            false,
        );
        body.extend(chunk(W3D_CHUNK_COMPRESSED_ANIMATION_CHANNEL, &x, false));
        body.extend(chunk(W3D_CHUNK_COMPRESSED_ANIMATION_CHANNEL, &q, false));
        let file = chunk(W3D_CHUNK_COMPRESSED_ANIMATION, &body, true);
        let a = &read_animations(&file)[0];
        assert!(!a.raw);
        assert_eq!(a.frame_rate, 15.0);
        assert_eq!(a.sample(2, 2.5).0[0], 2.5);
        // Before a binary move the value holds.
        assert_eq!(a.sample(2, 15.0).0[0], 10.0);
        assert_eq!(a.sample(2, 20.0).0[0], 50.0);
        assert_eq!(a.sample(2, 30.0).0[0], 50.0);
        // Halfway is an eighth turn.
        let r = a.sample(2, 5.0).1;
        let e = (std::f32::consts::PI / 8.0).sin();
        assert!((r[2] - e).abs() < 1e-5, "{r:?}");
        assert!((r[3] - (std::f32::consts::PI / 8.0).cos()).abs() < 1e-5);
        // Past the last packet: its value.
        assert!((a.sample(2, 12.0).1[2] - h).abs() < 1e-6);
    }

    #[test]
    fn adaptive_delta_channels_add_scaled_nybbles() {
        // Pivot 1, x over 19 frames: base 1.0, filter index 8 (1.0), scale
        // 0.5. Group 0 nybbles: +1 each frame (frames 1..16). Group 1:
        // -2 then -8 (0x8, sign extended) for frames 17 and 18.
        let mut d = 19u32.to_le_bytes().to_vec();
        d.extend(1u16.to_le_bytes());
        d.push(1);
        d.push(ANIM_CHANNEL_X);
        d.extend(0.5f32.to_le_bytes());
        d.extend(1.0f32.to_le_bytes());
        d.push(8);
        d.extend([0x11u8; 8]);
        d.push(8);
        d.extend([0x8e, 0, 0, 0, 0, 0, 0, 0]);
        let mut body = chunk(
            W3D_CHUNK_COMPRESSED_ANIMATION_HEADER,
            &compressed_header(19, 30, ANIM_FLAVOR_ADAPTIVE_DELTA),
            false,
        );
        body.extend(chunk(W3D_CHUNK_COMPRESSED_ANIMATION_CHANNEL, &d, false));
        let file = chunk(W3D_CHUNK_COMPRESSED_ANIMATION, &body, true);
        let a = &read_animations(&file)[0];
        let x = |f: f32| a.sample(1, f).0[0];
        assert_eq!(x(0.0), 1.0);
        assert_eq!(x(1.0), 1.5);
        assert_eq!(x(16.0), 9.0);
        assert_eq!(x(17.0), 8.0);
        assert_eq!(x(18.0), 4.0);
        // Between frames it lerps; past the end it clamps to the last.
        assert_eq!(x(0.5), 1.25);
        assert_eq!(x(40.0), 4.0);
    }

    #[test]
    fn the_filter_table_ends_with_the_sine_ramp() {
        let t = filter_table();
        assert_eq!(t[8], 1.0);
        assert_eq!(t[16], 1.0);
        assert!(t[255] > 0.0 && t[255] < 0.001);
    }

    #[test]
    fn a_truncated_file_keeps_what_came_before() {
        let body = chunk(W3D_CHUNK_ANIMATION_HEADER, &header(1, 30), false);
        let mut file = chunk(W3D_CHUNK_ANIMATION, &body, true);
        file.extend([0x00, 0x02, 0, 0, 0xff, 0xff, 0, 0]);
        assert_eq!(read_animations(&file).len(), 1);
    }
}
