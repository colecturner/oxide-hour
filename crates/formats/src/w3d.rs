// Based on EA's w3d_file.h, chunkio.cpp, htree.cpp and hlod.cpp; see
// reference/w3d.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! W3D model files: the parts game logic reads, hierarchy trees and HLods.
//!
//! A W3D file is a run of chunks, each an id, a size whose top bit marks
//! a chunk of further chunks (`ChunkLoadClass`), and that many bytes.
//! Everything is little-endian. Meshes, textures and the other render
//! data are skipped.
use std::io;

/// `W3D_NAME_LEN`.
pub const W3D_NAME_LEN: usize = 16;

pub const W3D_CHUNK_HIERARCHY: u32 = 0x100;
pub const W3D_CHUNK_HIERARCHY_HEADER: u32 = 0x101;
pub const W3D_CHUNK_PIVOTS: u32 = 0x102;
pub const W3D_CHUNK_HLOD: u32 = 0x700;
pub const W3D_CHUNK_HLOD_HEADER: u32 = 0x701;
pub const W3D_CHUNK_HLOD_LOD_ARRAY: u32 = 0x702;
pub const W3D_CHUNK_HLOD_SUB_OBJECT_ARRAY_HEADER: u32 = 0x703;
pub const W3D_CHUNK_HLOD_SUB_OBJECT: u32 = 0x704;
pub const W3D_CHUNK_HLOD_AGGREGATE_ARRAY: u32 = 0x705;
pub const W3D_CHUNK_HLOD_PROXY_ARRAY: u32 = 0x706;

/// `W3D_MAKE_VERSION(3,0)`: older hierarchies get a root pivot added.
const W3D_VERSION_3_0: u32 = 3 << 16;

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

/// The hierarchies and HLods of one W3D file, in file order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3dFile {
    pub hierarchies: Vec<Hierarchy>,
    pub hlods: Vec<HLod>,
}

/// Reads the top-level chunks of a W3D file, keeping its hierarchies and
/// HLods. The asset manager skips chunks it does not know, so a file
/// whose last chunk runs past its end (one stock animation does) ends
/// there; a hierarchy or HLod that is short is an error.
pub fn read(data: &[u8]) -> io::Result<W3dFile> {
    let mut file = W3dFile::default();
    for chunk in chunks(data) {
        let Ok(chunk) = chunk else {
            break;
        };
        match chunk.id {
            W3D_CHUNK_HIERARCHY => file.hierarchies.push(read_hierarchy(chunk.data)?),
            W3D_CHUNK_HLOD => file.hlods.push(read_hlod(chunk.data)?),
            _ => {}
        }
    }
    Ok(file)
}
