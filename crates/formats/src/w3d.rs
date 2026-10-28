// Based on EA's w3d_file.h, chunkio.cpp, htree.cpp, hlod.cpp, hrawanim.cpp,
// motchan.cpp, hanimmgr.cpp, meshmdlio.cpp and meshgeometry.cpp; see
// reference/w3d.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! W3D model files: the parts game logic reads, hierarchy trees, HLods,
//! raw animations and meshes' names and vertices.
//!
//! A W3D file is a run of chunks, each an id, a size whose top bit marks
//! a chunk of further chunks (`ChunkLoadClass`), and that many bytes.
//! Everything is little-endian. Meshes' other data, textures and the
//! other render data are skipped.
use std::io;

/// `W3D_NAME_LEN`.
pub const W3D_NAME_LEN: usize = 16;

pub const W3D_CHUNK_MESH: u32 = 0x0;
pub const W3D_CHUNK_VERTICES: u32 = 0x2;
pub const W3D_CHUNK_MESH_HEADER3: u32 = 0x1f;

pub const W3D_CHUNK_HIERARCHY: u32 = 0x100;
pub const W3D_CHUNK_HIERARCHY_HEADER: u32 = 0x101;
pub const W3D_CHUNK_PIVOTS: u32 = 0x102;
pub const W3D_CHUNK_ANIMATION: u32 = 0x200;
pub const W3D_CHUNK_ANIMATION_HEADER: u32 = 0x201;
pub const W3D_CHUNK_ANIMATION_CHANNEL: u32 = 0x202;
pub const W3D_CHUNK_BIT_CHANNEL: u32 = 0x203;
pub const W3D_CHUNK_COMPRESSED_ANIMATION: u32 = 0x280;
pub const W3D_CHUNK_COMPRESSED_ANIMATION_HEADER: u32 = 0x281;
pub const W3D_CHUNK_MORPH_ANIMATION: u32 = 0x2c0;
pub const W3D_CHUNK_MORPH_ANIMATION_HEADER: u32 = 0x2c1;
pub const W3D_CHUNK_HLOD: u32 = 0x700;
pub const W3D_CHUNK_HLOD_HEADER: u32 = 0x701;
pub const W3D_CHUNK_HLOD_LOD_ARRAY: u32 = 0x702;
pub const W3D_CHUNK_HLOD_SUB_OBJECT_ARRAY_HEADER: u32 = 0x703;
pub const W3D_CHUNK_HLOD_SUB_OBJECT: u32 = 0x704;
pub const W3D_CHUNK_HLOD_AGGREGATE_ARRAY: u32 = 0x705;
pub const W3D_CHUNK_HLOD_PROXY_ARRAY: u32 = 0x706;

/// `W3D_MAKE_VERSION(3,0)`: older hierarchies get a root pivot added.
pub const W3D_VERSION_3_0: u32 = 3 << 16;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// One chunk: its id, its data, and whether that data is further chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk<'a> {
    pub id: u32,
    pub data: &'a [u8],
    pub has_sub_chunks: bool,
}

/// The chunks laid end to end in `data`. A header or chunk running past
/// the end is an error.
pub fn chunks(data: &[u8]) -> impl Iterator<Item = io::Result<Chunk<'_>>> {
    let mut rest = data;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        if rest.len() < 8 {
            rest = &[];
            return Some(Err(invalid("a truncated W3D chunk header")));
        }
        let id = u32::from_le_bytes(rest[0..4].try_into().unwrap());
        let size = u32::from_le_bytes(rest[4..8].try_into().unwrap());
        let len = (size & 0x7fff_ffff) as usize;
        if rest.len() - 8 < len {
            rest = &[];
            return Some(Err(invalid("a truncated W3D chunk")));
        }
        let chunk = Chunk {
            id,
            data: &rest[8..8 + len],
            has_sub_chunks: size & 0x8000_0000 != 0,
        };
        rest = &rest[8 + len..];
        Some(Ok(chunk))
    })
}

/// A little-endian reader over a chunk's data; `ChunkLoadClass::Read`
/// of a struct is an error if the chunk is short.
struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.data.len() < n {
            return Err(invalid("a short W3D chunk"));
        }
        let (head, tail) = self.data.split_at(n);
        self.data = tail;
        Ok(head)
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn vector(&mut self) -> io::Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    /// A fixed-size name, up to its first NUL.
    fn name(&mut self, len: usize) -> io::Result<Vec<u8>> {
        let raw = self.bytes(len)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(len);
        Ok(raw[..end].to_vec())
    }
}

/// A `W3dPivotStruct`, as `HTreeClass::read_pivots` keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct Pivot {
    pub name: Vec<u8>,
    /// The parent's index; `None` for the root.
    pub parent: Option<usize>,
    pub translation: [f32; 3],
    /// The quaternion, x, y, z, w.
    pub rotation: [f32; 4],
}

/// `HTreeClass` as loaded: a pre-3.0 tree gets a `RootTransform` pivot
/// at the identity first, and its pivots' parents shift past it.
#[derive(Debug, Clone, PartialEq)]
pub struct Hierarchy {
    pub name: Vec<u8>,
    pub version: u32,
    pub pivots: Vec<Pivot>,
}

/// `HTreeClass::Load_W3D` from a hierarchy chunk's sub-chunks.
pub fn read_hierarchy(data: &[u8]) -> io::Result<Hierarchy> {
    let mut iter = chunks(data);
    let header = iter
        .next()
        .ok_or_else(|| invalid("a W3D hierarchy without a header"))??;
    if header.id != W3D_CHUNK_HIERARCHY_HEADER {
        return Err(invalid("a W3D hierarchy without a header"));
    }
    let mut r = Reader { data: header.data };
    let version = r.u32()?;
    let name = r.name(W3D_NAME_LEN)?;
    let mut count = r.u32()? as usize;
    let _center = r.vector()?;
    let pre30 = version < W3D_VERSION_3_0;
    if pre30 {
        count += 1;
    }
    let mut pivots = Vec::with_capacity(count.min(4096));
    for chunk in iter {
        let chunk = chunk?;
        if chunk.id != W3D_CHUNK_PIVOTS {
            continue;
        }
        pivots.clear();
        if pre30 {
            pivots.push(Pivot {
                name: b"RootTransform".to_vec(),
                parent: None,
                translation: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            });
        }
        let mut r = Reader { data: chunk.data };
        while pivots.len() < count {
            let name = r.name(W3D_NAME_LEN)?;
            let mut parent = r.u32()?;
            let translation = r.vector()?;
            let _euler = r.vector()?;
            let rotation = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            if pre30 {
                parent = parent.wrapping_add(1);
            }
            let parent = if parent == u32::MAX {
                None
            } else if (parent as usize) < count {
                Some(parent as usize)
            } else {
                return Err(invalid("a W3D pivot's parent out of range"));
            };
            pivots.push(Pivot {
                name,
                parent,
                translation,
                rotation,
            });
        }
    }
    if pivots.len() != count {
        return Err(invalid("a W3D hierarchy without its pivots"));
    }
    Ok(Hierarchy {
        name,
        version,
        pivots,
    })
}

/// A `W3dHLodSubObjectStruct`: a render object's name and its bone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubObject {
    pub bone_index: u32,
    pub name: Vec<u8>,
}

/// An `HLodClass` prototype: its levels of detail (lowest first, as in
/// the file), its aggregates and proxies.
#[derive(Debug, Clone, PartialEq)]
pub struct HLod {
    pub name: Vec<u8>,
    /// Empty if it has none.
    pub hierarchy_name: Vec<u8>,
    pub lods: Vec<Vec<SubObject>>,
    pub aggregates: Vec<SubObject>,
    pub proxies: Vec<SubObject>,
}

/// An array of sub-objects: its header's count, then that many.
fn read_sub_object_array(data: &[u8]) -> io::Result<Vec<SubObject>> {
    let mut objects = Vec::new();
    let mut count = None;
    for chunk in chunks(data) {
        let chunk = chunk?;
        match chunk.id {
            W3D_CHUNK_HLOD_SUB_OBJECT_ARRAY_HEADER => {
                let mut r = Reader { data: chunk.data };
                count = Some(r.u32()? as usize);
            }
            W3D_CHUNK_HLOD_SUB_OBJECT => {
                let mut r = Reader { data: chunk.data };
                let bone_index = r.u32()?;
                let name = r.name(W3D_NAME_LEN * 2)?;
                objects.push(SubObject { bone_index, name });
            }
            _ => {}
        }
    }
    if count.is_some_and(|c| c != objects.len()) {
        return Err(invalid("a W3D HLod array of the wrong length"));
    }
    Ok(objects)
}

/// `HLodDefClass::Load_W3D` from an HLod chunk's sub-chunks.
pub fn read_hlod(data: &[u8]) -> io::Result<HLod> {
    let mut hlod = None;
    let mut lods = Vec::new();
    let mut aggregates = Vec::new();
    let mut proxies = Vec::new();
    for chunk in chunks(data) {
        let chunk = chunk?;
        match chunk.id {
            W3D_CHUNK_HLOD_HEADER => {
                let mut r = Reader { data: chunk.data };
                let _version = r.u32()?;
                let _lod_count = r.u32()?;
                let name = r.name(W3D_NAME_LEN)?;
                let hierarchy_name = r.name(W3D_NAME_LEN)?;
                hlod = Some((name, hierarchy_name));
            }
            W3D_CHUNK_HLOD_LOD_ARRAY => lods.push(read_sub_object_array(chunk.data)?),
            W3D_CHUNK_HLOD_AGGREGATE_ARRAY => aggregates = read_sub_object_array(chunk.data)?,
            W3D_CHUNK_HLOD_PROXY_ARRAY => proxies = read_sub_object_array(chunk.data)?,
            _ => {}
        }
    }
    let (name, hierarchy_name) = hlod.ok_or_else(|| invalid("a W3D HLod without a header"))?;
    Ok(HLod {
        name,
        hierarchy_name,
        lods,
        aggregates,
        proxies,
    })
}

/// A `MeshModelClass` as loaded, of what game logic reads: its name
/// (`Container.Mesh`, or the mesh's own without a container) and its
/// vertices.
#[derive(Debug, Clone, PartialEq)]
pub struct Mesh {
    pub name: Vec<u8>,
    pub vertices: Vec<[f32; 3]>,
}

/// `MeshModelClass::Load_W3D` from a mesh chunk's sub-chunks: the
/// `W3dMeshHeader3Struct` first, then `read_vertices`, as many
/// `W3dVectorStruct`s as the header counts. A mesh without a header, or
/// whose vertices are short, fails to load (`None`); one without a
/// vertex chunk has none.
pub fn read_mesh(data: &[u8]) -> io::Result<Option<Mesh>> {
    let mut chunks = chunks(data);
    let Some(header) = chunks.next().transpose()? else {
        return Ok(None);
    };
    if header.id != W3D_CHUNK_MESH_HEADER3 {
        return Ok(None);
    }
    // Version and attributes, the names, the triangle and vertex counts,
    // then the rest of the struct's 116 bytes.
    let header = (|| {
        let mut r = Reader { data: header.data };
        r.bytes(8)?;
        let mesh_name = r.name(W3D_NAME_LEN)?;
        let container = r.name(W3D_NAME_LEN)?;
        r.u32()?;
        let count = r.u32()?;
        r.bytes(116 - 48)?;
        Ok::<_, io::Error>((mesh_name, container, count))
    })();
    let Ok((mesh_name, container, count)) = header else {
        return Ok(None);
    };
    let mut name = Vec::new();
    if !container.is_empty() {
        name.extend(&container);
        name.push(b'.');
    }
    name.extend(&mesh_name);
    let mut vertices = Vec::new();
    for chunk in chunks {
        let chunk = chunk?;
        if chunk.id != W3D_CHUNK_VERTICES {
            continue;
        }
        let mut r = Reader { data: chunk.data };
        let mut read = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let Ok(v) = r.vector() else {
                return Ok(None);
            };
            read.push(v);
        }
        vertices = read;
    }
    Ok(Some(Mesh { name, vertices }))
}

/// `ANIM_CHANNEL_Q`: a quaternion channel; `ANIM_CHANNEL_X` (0) to
/// `ANIM_CHANNEL_Z` (2) translate.
pub const ANIM_CHANNEL_Q: u16 = 6;

/// A `MotionChannelClass` as loaded: a pivot's values of one type from
/// its first frame to its last, `vector_len` floats each.
#[derive(Debug, Clone, PartialEq)]
pub struct MotionChannel {
    pub first_frame: u16,
    pub last_frame: u16,
    pub vector_len: u16,
    /// `Flags`: the channel type, `ANIM_CHANNEL_X` and on.
    pub kind: u16,
    pub pivot: u16,
    pub data: Vec<f32>,
}

/// An `HRawAnimClass` as loaded, before its hierarchy is looked up: its
/// header and motion channels in file order (bit channels, which only
/// show and hide pivots, are checked and dropped).
#[derive(Debug, Clone, PartialEq)]
pub struct RawAnimation {
    pub version: u32,
    pub name: Vec<u8>,
    pub hierarchy_name: Vec<u8>,
    pub num_frames: u32,
    pub frame_rate: u32,
    pub channels: Vec<MotionChannel>,
}

impl RawAnimation {
    /// `HRawAnimClass::Get_Name`: the hierarchy's name, a period and the
    /// animation's.
    pub fn full_name(&self) -> Vec<u8> {
        let mut name = self.hierarchy_name.clone();
        name.push(b'.');
        name.extend(&self.name);
        name
    }
}

/// `ChunkLoadClass` over a whole file for an animation: sub-chunks are
/// not bounded by their parent, so one whose header is junk sends the
/// reads past the parent, and a seek may go past the file's end, after
/// which every read fails.
struct ChunkCursor<'a> {
    file: &'a [u8],
    /// The file position, perhaps past its end.
    pos: usize,
}

impl ChunkCursor<'_> {
    /// `File->Read` of a chunk header.
    fn header(&mut self) -> Option<(u32, usize)> {
        let bytes = self.file.get(self.pos..self.pos.checked_add(8)?)?;
        self.pos += 8;
        let id = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let size = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        Some((id, (size & 0x7fff_ffff) as usize))
    }
}

/// `MotionChannelClass::Load_W3D`: the `W3dAnimChannelStruct` with its
/// first value, then the rest, each read within the chunk and the file;
/// extra data, which an exporter bug left, is skipped. A channel too
/// short for its frames fails.
fn read_motion_channel(data: &[u8]) -> Option<MotionChannel> {
    let mut r = Reader { data };
    let first_frame = r.u16().ok()?;
    let last_frame = r.u16().ok()?;
    let vector_len = r.u16().ok()?;
    let kind = r.u16().ok()?;
    let pivot = r.u16().ok()?;
    let _pad = r.u16().ok()?;
    let frames = usize::from(last_frame).checked_sub(usize::from(first_frame))? + 1;
    let count = frames * usize::from(vector_len);
    if count == 0 {
        return None;
    }
    let mut data = Vec::with_capacity(count);
    for _ in 0..count {
        data.push(r.f32().ok()?);
    }
    Some(MotionChannel {
        first_frame,
        last_frame,
        vector_len,
        kind,
        pivot,
        data,
    })
}

/// `BitChannelClass::Load_W3D`: the `W3dBitChannelStruct` (10 bytes)
/// then the rest of its bits; short fails.
fn check_bit_channel(data: &[u8]) -> Option<()> {
    let mut r = Reader { data };
    let first_frame = r.u16().ok()?;
    let last_frame = r.u16().ok()?;
    r.bytes(6).ok()?;
    let bits = u32::from(last_frame)
        .wrapping_sub(u32::from(first_frame))
        .wrapping_add(1);
    let bytes = (bits.wrapping_add(7) / 8).wrapping_sub(1);
    r.bytes(bytes as usize).ok()?;
    Some(())
}

/// `HRawAnimClass::Load_W3D` of the animation chunk whose data starts at
/// `start` and is `size` long: the header first, then motion and bit
/// channels until the chunk is used up exactly or a header cannot be
/// read. Each sub-chunk's data is what the file holds of it; one that
/// fails to load fails the animation (`None`), which leaves the chunk
/// reader inside it (`None`; how the asset manager reads on from there
/// is not ported). Returns the animation and the file position the
/// asset manager reads on from (`Close_Chunk` seeks to the chunk's end
/// only if it is not past it).
fn read_raw_animation_at(file: &[u8], start: usize, size: usize) -> Option<(RawAnimation, usize)> {
    let mut cursor = ChunkCursor { file, pos: start };
    let sub = |cursor: &ChunkCursor<'_>, len: usize| {
        let from = cursor.pos.min(file.len());
        &file[from..cursor.pos.saturating_add(len).min(file.len())]
    };
    if size == 0 {
        return None;
    }
    let (id, len) = cursor.header()?;
    if id != W3D_CHUNK_ANIMATION_HEADER {
        return None;
    }
    let mut r = Reader {
        data: sub(&cursor, len),
    };
    let header = (|| {
        let version = r.u32()?;
        let name = r.name(W3D_NAME_LEN)?;
        let hierarchy_name = r.name(W3D_NAME_LEN)?;
        let num_frames = r.u32()?;
        let frame_rate = r.u32()?;
        io::Result::Ok((version, name, hierarchy_name, num_frames, frame_rate))
    })();
    let (version, name, hierarchy_name, num_frames, frame_rate) = header.ok()?;
    cursor.pos += len;
    let mut used = len + 8;
    let mut channels = Vec::new();
    while used != size {
        let Some((id, len)) = cursor.header() else {
            break;
        };
        let data = sub(&cursor, len);
        match id {
            W3D_CHUNK_ANIMATION_CHANNEL => channels.push(read_motion_channel(data)?),
            W3D_CHUNK_BIT_CHANNEL => check_bit_channel(data)?,
            _ => {}
        }
        cursor.pos = cursor.pos.saturating_add(len);
        used = used.saturating_add(len + 8);
    }
    let next = if used < size {
        start + size
    } else {
        cursor.pos
    };
    let anim = RawAnimation {
        version,
        name,
        hierarchy_name,
        num_frames,
        frame_rate,
        channels,
    };
    Some((anim, next))
}

/// The name (`hierarchy.animation`) of a compressed or morph animation,
/// whose motion is not read: their headers start with a version, the
/// animation's name and the hierarchy's.
fn other_animation_name(data: &[u8], header_id: u32) -> Option<Vec<u8>> {
    let header = chunks(data).next()?.ok()?;
    if header.id != header_id {
        return None;
    }
    let mut r = Reader { data: header.data };
    r.u32().ok()?;
    let name = r.name(W3D_NAME_LEN).ok()?;
    let mut full = r.name(W3D_NAME_LEN).ok()?;
    full.push(b'.');
    full.extend(name);
    Some(full)
}

/// One of a W3D file's hierarchies, HLods or animations.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Hierarchy(Hierarchy),
    HLod(HLod),
    RawAnimation(RawAnimation),
    /// A compressed or morph animation's name.
    OtherAnimation(Vec<u8>),
    Mesh(Mesh),
}

/// The hierarchies, HLods and animations of one W3D file, in file order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3dFile {
    pub items: Vec<Item>,
}

impl W3dFile {
    pub fn hierarchies(&self) -> impl Iterator<Item = &Hierarchy> {
        self.items.iter().filter_map(|i| match i {
            Item::Hierarchy(h) => Some(h),
            _ => None,
        })
    }

    pub fn hlods(&self) -> impl Iterator<Item = &HLod> {
        self.items.iter().filter_map(|i| match i {
            Item::HLod(h) => Some(h),
            _ => None,
        })
    }
}

/// Reads the top-level chunks of a W3D file, keeping its hierarchies,
/// HLods, animations and meshes. The asset manager skips chunks it does not
/// know, so a file whose last chunk runs past its end (one stock
/// animation does) ends there; a hierarchy or HLod that is short is an
/// error. A raw animation is read as the chunk reader reads it from the
/// file (see [`read_raw_animation_at`]).
pub fn read(data: &[u8]) -> io::Result<W3dFile> {
    let mut file = W3dFile::default();
    let mut pos: usize = 0;
    while let Some(head) = data.get(pos..pos.saturating_add(8)) {
        let id = u32::from_le_bytes(head[0..4].try_into().unwrap());
        let len = (u32::from_le_bytes(head[4..8].try_into().unwrap()) & 0x7fff_ffff) as usize;
        let start = pos + 8;
        if id == W3D_CHUNK_ANIMATION {
            let Some((anim, next)) = read_raw_animation_at(data, start, len) else {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "a W3D animation that fails to load is not ported",
                ));
            };
            file.items.push(Item::RawAnimation(anim));
            pos = next;
            continue;
        }
        let Some(chunk) = data.get(start..start + len) else {
            break;
        };
        pos = start + len;
        let item = match id {
            W3D_CHUNK_HIERARCHY => Item::Hierarchy(read_hierarchy(chunk)?),
            W3D_CHUNK_HLOD => Item::HLod(read_hlod(chunk)?),
            W3D_CHUNK_MESH => match read_mesh(chunk)? {
                Some(mesh) => Item::Mesh(mesh),
                None => continue,
            },
            W3D_CHUNK_COMPRESSED_ANIMATION | W3D_CHUNK_MORPH_ANIMATION => {
                let header = if id == W3D_CHUNK_COMPRESSED_ANIMATION {
                    W3D_CHUNK_COMPRESSED_ANIMATION_HEADER
                } else {
                    W3D_CHUNK_MORPH_ANIMATION_HEADER
                };
                match other_animation_name(chunk, header) {
                    Some(name) => Item::OtherAnimation(name),
                    None => continue,
                }
            }
            _ => continue,
        };
        file.items.push(item);
    }
    Ok(file)
}
