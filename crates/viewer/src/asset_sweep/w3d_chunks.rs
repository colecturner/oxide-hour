//! The W3D chunk part of the asset sweep: chunks of the game's W3D files
//! that retail's loaders read and the port's drawing drops. Each kind is
//! one finding, `w3d-chunk` (port), naming the chunk, the number of files
//! holding it and the first such file.
//!
//! Retail's asset manager builds prototypes from the top-level chunks its
//! loaders register (`WW3DAssetManager::WW3DAssetManager`: mesh, HModel,
//! collection, box, HLod, distance LOD, aggregate, null, dazzle, ring,
//! sphere, with the emitter loader that `WW3D::Init` adds); the mesh
//! loader (`MeshModelClass::Load_W3D`) reads the vertex material, texture
//! and pass chunks listed below. Chunks only a tool reads (user text, the
//! culling tree, shade indices, the PlayStation 2 shaders, material info)
//! are not listed.
//!
//! `w3d-mapper` (port) lists the vertex materials' texture coordinate
//! mappers (`W3DVERTMAT_STAGE0_MAPPING_*` and stage 1's) the drawing
//! does not make, so their texture keeps the mesh's coordinates.

use super::Finding;
use iron_dunes_formats::vfs::FileSystem;
use std::collections::BTreeMap;

/// The chunks a file can hold that retail reads and the port drops, by
/// their parent: `(parent, id, name)`.
const DROPPED: [(&str, u32, &str); 19] = [
    ("top", 0x300, "W3D_CHUNK_HMODEL"),
    ("top", 0x400, "W3D_CHUNK_LODMODEL"),
    ("top", 0x420, "W3D_CHUNK_COLLECTION"),
    ("top", 0x460, "W3D_CHUNK_LIGHT"),
    ("top", 0x600, "W3D_CHUNK_AGGREGATE"),
    ("top", 0x741, "W3D_CHUNK_SPHERE"),
    ("top", 0x742, "W3D_CHUNK_RING"),
    ("top", 0x750, "W3D_CHUNK_NULL_OBJECT"),
    ("top", 0x900, "W3D_CHUNK_DAZZLE"),
    ("top", 0xa00, "W3D_CHUNK_SOUNDROBJ"),
    ("mesh", 0x23, "W3D_CHUNK_PRELIT_UNLIT"),
    ("mesh", 0x24, "W3D_CHUNK_PRELIT_VERTEX"),
    ("mesh", 0x25, "W3D_CHUNK_PRELIT_LIGHTMAP_MULTI_PASS"),
    ("mesh", 0x26, "W3D_CHUNK_PRELIT_LIGHTMAP_MULTI_TEXTURE"),
    ("mesh", 0x58, "W3D_CHUNK_DEFORM"),
    ("texture", 0x33, "W3D_CHUNK_TEXTURE_INFO"),
    ("pass", 0x3c, "W3D_CHUNK_DIG"),
    ("pass", 0x3e, "W3D_CHUNK_SCG"),
    ("stage", 0x4b, "W3D_CHUNK_PER_FACE_TEXCOORD_IDS"),
];

/// `W3DVERTMAT_STAGE0_MAPPING_*` by number.
const MAPPERS: [&str; 21] = [
    "UV",
    "ENVIRONMENT",
    "CHEAP_ENVIRONMENT",
    "SCREEN",
    "LINEAR_OFFSET",
    "SILHOUETTE",
    "SCALE",
    "GRID",
    "ROTATE",
    "SINE_LINEAR_OFFSET",
    "STEP_LINEAR_OFFSET",
    "ZIGZAG_LINEAR_OFFSET",
    "WS_CLASSIC_ENV",
    "WS_ENVIRONMENT",
    "GRID_CLASSIC_ENV",
    "GRID_ENVIRONMENT",
    "RANDOM",
    "EDGE",
    "BUMPENV",
    "GRID_WS_CLASSIC_ENV",
    "GRID_WS_ENVIRONMENT",
];

/// The stage 0 mappers the drawing makes coordinates with
/// (`crate::models::Mapping`, and `crate::models::UvScroll`'s linear
/// offset, which stage 1 has too); the others draw the mesh's own.
const DRAWN_STAGE0: [u32; 4] = [0, 1, 2, 4];

/// The chunks under `data`: `(id, contents)`, stopping at one that runs
/// past the end.
fn chunks(data: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        let head = data.get(pos..pos.checked_add(8)?)?;
        let id = u32::from_le_bytes(head[0..4].try_into().ok()?);
        let len = (u32::from_le_bytes(head[4..8].try_into().ok()?) & 0x7fff_ffff) as usize;
        let body = data.get(pos + 8..(pos + 8).checked_add(len)?)?;
        pos += 8 + len;
        Some((id, body))
    })
}

/// Every `(parent, id)` in a W3D file, walking the mesh's material
/// wrappers (and the prelit ones, which wrap the same chunks).
pub fn chunk_kinds(file: &[u8]) -> Vec<(&'static str, u32)> {
    fn material(data: &[u8], out: &mut Vec<(&'static str, u32)>) {
        for (id, body) in chunks(data) {
            out.push(("mesh", id));
            match id {
                0x23..=0x26 => material(body, out),
                0x2a => {
                    for (_, vm) in chunks(body).filter(|c| c.0 == 0x2b) {
                        for (vid, v) in chunks(vm) {
                            out.push(("vertex material", vid));
                            // `W3dVertexMaterialStruct::Attributes`.
                            if let (0x2d, Some(a)) = (vid, v.get(0..4)) {
                                let a = u32::from_le_bytes(a.try_into().unwrap_or_default());
                                out.push(("stage0 mapper", (a >> 16) & 0xff));
                                out.push(("stage1 mapper", (a >> 8) & 0xff));
                            }
                        }
                    }
                }
                0x30 => {
                    for (_, t) in chunks(body).filter(|c| c.0 == 0x31) {
                        out.extend(chunks(t).map(|c| ("texture", c.0)));
                    }
                }
                0x38 => {
                    for (pid, p) in chunks(body) {
                        out.push(("pass", pid));
                        if pid == 0x48 {
                            out.extend(chunks(p).map(|c| ("stage", c.0)));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for (id, body) in chunks(file) {
        out.push(("top", id));
        if id == 0 {
            material(body, &mut out);
        }
    }
    out
}

/// Every W3D file's dropped chunks, one finding per kind.
pub fn sweep(fs: &mut FileSystem) -> std::io::Result<Vec<Finding>> {
    let mut seen: BTreeMap<(&str, u32), (usize, Vec<u8>)> = BTreeMap::new();
    for dir in [&b"Data\\English\\Art\\W3D\\"[..], b"Art\\W3D\\"] {
        for path in fs.list_files(dir, b"*.w3d")? {
            let mut bytes = Vec::new();
            if fs.copy(&path, &mut bytes)?.is_none() {
                continue;
            }
            let mut kinds = chunk_kinds(&bytes);
            kinds.sort_unstable();
            kinds.dedup();
            for kind in kinds {
                let entry = seen.entry(kind).or_insert_with(|| (0, path.clone()));
                entry.0 += 1;
            }
        }
    }
    let mut out = Vec::new();
    for (parent, id, name) in DROPPED {
        if let Some((count, first)) = seen.get(&(parent, id)) {
            out.push(Finding {
                kind: "w3d-chunk",
                class: "port",
                place: String::from_utf8_lossy(first).into_owned(),
                owner: parent.to_owned(),
                name: format!("{name} in {count} files"),
            });
        }
    }
    for (&(parent, id), (count, first)) in &seen {
        let drawn = match parent {
            "stage0 mapper" => DRAWN_STAGE0.contains(&id),
            "stage1 mapper" => id == 0 || id == 4,
            _ => true,
        };
        if !drawn {
            let name = MAPPERS.get(id as usize).copied().unwrap_or("unknown");
            out.push(Finding {
                kind: "w3d-mapper",
                class: "port",
                place: String::from_utf8_lossy(first).into_owned(),
                owner: parent.to_owned(),
                name: format!("{name} in {count} files"),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: u32, body: &[u8], wrapper: bool) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        let len = body.len() as u32 | if wrapper { 0x8000_0000 } else { 0 };
        out.extend(len.to_le_bytes());
        out.extend(body);
        out
    }

    #[test]
    fn the_walk_finds_texture_infos_and_dazzles_under_their_parents() {
        let texture = chunk(
            0x31,
            &[chunk(0x32, b"a.tga\0", false), chunk(0x33, &[0; 12], false)].concat(),
            true,
        );
        let mesh = chunk(
            0,
            &[chunk(0x1f, &[0; 4], false), chunk(0x30, &texture, true)].concat(),
            true,
        );
        let file = [mesh, chunk(0x900, &[1, 2], true)].concat();
        let kinds = chunk_kinds(&file);
        assert!(kinds.contains(&("texture", 0x33)));
        assert!(kinds.contains(&("top", 0x900)));
        assert!(kinds.contains(&("mesh", 0x1f)));
        assert!(!kinds.contains(&("top", 0x33)));
    }
}
