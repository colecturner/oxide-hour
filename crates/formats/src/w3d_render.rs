// Based on EA's w3d_file.h and meshmdlio.cpp (MeshModelClass::Load_W3D and
// its read_* helpers); see reference/w3d.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The render half of W3D meshes, for drawing models: a mesh's triangles,
//! normals, per-vertex bone influences, vertex materials, shaders, texture
//! names and each material pass's ids, vertex colours and texture stages.
//! [`crate::w3d`] keeps the parts game logic reads; this module only adds
//! what a renderer needs and is not used by the simulation.
//!
//! Ids follow `MeshModelClass`: a pass's vertex material, shader and
//! texture id chunks hold either one id for the whole mesh or one per
//! vertex (materials) or per triangle (shaders, textures). Texture
//! coordinates are kept as the file stores them; `read_stage_texcoords`
//! flips `V` (`1 - V`) as it reads, which [`TextureStage::uv`] does.

use crate::w3d::{chunks, read_hierarchy, read_hlod, HLod, Hierarchy, W3D_NAME_LEN};
use std::io;

pub const W3D_CHUNK_MESH: u32 = 0x0;
pub const W3D_CHUNK_VERTICES: u32 = 0x2;
pub const W3D_CHUNK_VERTEX_NORMALS: u32 = 0x3;
/// The pre-material-pass texture coordinates (`W3D_CHUNK_TEXCOORDS`).
pub const W3D_CHUNK_TEXCOORDS: u32 = 0x8;
pub const W3D_CHUNK_VERTEX_INFLUENCES: u32 = 0xe;
pub const W3D_CHUNK_MESH_HEADER3: u32 = 0x1f;
pub const W3D_CHUNK_TRIANGLES: u32 = 0x20;
pub const W3D_CHUNK_MATERIAL_INFO: u32 = 0x28;
pub const W3D_CHUNK_SHADERS: u32 = 0x29;
pub const W3D_CHUNK_VERTEX_MATERIALS: u32 = 0x2a;
pub const W3D_CHUNK_VERTEX_MATERIAL: u32 = 0x2b;
pub const W3D_CHUNK_VERTEX_MATERIAL_NAME: u32 = 0x2c;
pub const W3D_CHUNK_VERTEX_MATERIAL_INFO: u32 = 0x2d;
pub const W3D_CHUNK_TEXTURES: u32 = 0x30;
pub const W3D_CHUNK_TEXTURE: u32 = 0x31;
pub const W3D_CHUNK_TEXTURE_NAME: u32 = 0x32;
pub const W3D_CHUNK_MATERIAL_PASS: u32 = 0x38;
pub const W3D_CHUNK_VERTEX_MATERIAL_IDS: u32 = 0x39;
pub const W3D_CHUNK_SHADER_IDS: u32 = 0x3a;
pub const W3D_CHUNK_DCG: u32 = 0x3b;
pub const W3D_CHUNK_TEXTURE_STAGE: u32 = 0x48;
pub const W3D_CHUNK_TEXTURE_IDS: u32 = 0x49;
pub const W3D_CHUNK_STAGE_TEXCOORDS: u32 = 0x4a;
pub const W3D_CHUNK_HIERARCHY: u32 = 0x100;
pub const W3D_CHUNK_HLOD: u32 = 0x700;
/// A collision box render object (`W3dBoxStruct`).
pub const W3D_CHUNK_BOX: u32 = 0x740;
/// `W3D_BOX_ATTRIBUTE_ORIENTED`: an `OBBoxRenderObjClass`, else an
/// `AABoxRenderObjClass`.
pub const W3D_BOX_ATTRIBUTE_ORIENTED: u32 = 0x1;

/// `W3D_MESH_FLAG_HIDDEN`: the mesh starts hidden.
pub const W3D_MESH_FLAG_HIDDEN: u32 = 0x0000_1000;
/// `W3D_MESH_FLAG_TWO_SIDED`.
pub const W3D_MESH_FLAG_TWO_SIDED: u32 = 0x0000_2000;
/// `W3D_MESH_FLAG_GEOMETRY_TYPE_MASK`.
pub const W3D_MESH_FLAG_GEOMETRY_TYPE_MASK: u32 = 0x00ff_0000;
/// `W3D_MESH_FLAG_GEOMETRY_TYPE_SKIN`: vertices are in their bones' space.
pub const W3D_MESH_FLAG_GEOMETRY_TYPE_SKIN: u32 = 0x0002_0000;
/// `W3D_MESH_FLAG_GEOMETRY_TYPE_CAMERA_ALIGNED`.
pub const W3D_MESH_FLAG_GEOMETRY_TYPE_CAMERA_ALIGNED: u32 = 0x0001_0000;
/// `W3D_MESH_FLAG_GEOMETRY_TYPE_CAMERA_ORIENTED`.
pub const W3D_MESH_FLAG_GEOMETRY_TYPE_CAMERA_ORIENTED: u32 = 0x0006_0000;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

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
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.bytes(1)?[0])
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
    fn name(&mut self, len: usize) -> io::Result<Vec<u8>> {
        let raw = self.bytes(len)?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(len);
        Ok(raw[..end].to_vec())
    }
    /// A `W3dRGBStruct`: red, green, blue and a pad byte.
    fn rgb(&mut self) -> io::Result<[u8; 3]> {
        let c = [self.u8()?, self.u8()?, self.u8()?];
        self.u8()?;
        Ok(c)
    }
    fn remaining(&self) -> usize {
        self.data.len()
    }
}

/// A NUL-terminated string chunk.
fn string(data: &[u8]) -> Vec<u8> {
    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
    data[..end].to_vec()
}

/// The `uint32` array of an id chunk (one id or one per element).
fn ids(data: &[u8]) -> Vec<u32> {
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

/// `W3dVertexMaterialStruct`'s colours and opacity.
#[derive(Debug, Clone, PartialEq)]
pub struct VertexMaterial {
    pub name: Vec<u8>,
    pub attributes: u32,
    pub ambient: [u8; 3],
    pub diffuse: [u8; 3],
    pub specular: [u8; 3],
    pub emissive: [u8; 3],
    pub shininess: f32,
    pub opacity: f32,
    pub translucency: f32,
}

impl Default for VertexMaterial {
    /// `W3d_Vertex_Material_Reset`.
    fn default() -> Self {
        Self {
            name: Vec::new(),
            attributes: 0,
            ambient: [255; 3],
            diffuse: [255; 3],
            specular: [0; 3],
            emissive: [0; 3],
            shininess: 1.0,
            opacity: 1.0,
            translucency: 0.0,
        }
    }
}

/// `W3dShaderStruct`'s fields a renderer reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shader {
    pub depth_compare: u8,
    pub depth_mask: u8,
    /// `W3DSHADER_DESTBLENDFUNC_*`: 0 zero, 1 one, 2 source colour, 3 one
    /// minus source colour, 4 source alpha, 5 one minus source alpha.
    pub dest_blend: u8,
    pub pri_gradient: u8,
    pub sec_gradient: u8,
    /// `W3DSHADER_SRCBLENDFUNC_*`: 0 zero, 1 one, 2 source alpha, 3 one
    /// minus source alpha.
    pub src_blend: u8,
    pub texturing: u8,
    pub detail_color_func: u8,
    pub detail_alpha_func: u8,
    pub alpha_test: u8,
}

/// One texture stage of a material pass.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextureStage {
    /// One id for the mesh, or one per triangle (`0xffffffff` is none).
    pub texture_ids: Vec<u32>,
    /// As stored in the file.
    pub texcoords: Vec<[f32; 2]>,
}

impl TextureStage {
    /// Vertex `i`'s coordinates as `read_stage_texcoords` keeps them
    /// (`V` flipped); zero past the array.
    pub fn uv(&self, i: usize) -> [f32; 2] {
        self.texcoords
            .get(i)
            .map_or([0.0, 0.0], |&[u, v]| [u, 1.0 - v])
    }

    /// Triangle `tri`'s texture id, if any.
    pub fn texture_for(&self, tri: usize) -> Option<u32> {
        let id = match self.texture_ids.as_slice() {
            [] => return None,
            [one] => *one,
            many => *many.get(tri)?,
        };
        (id != u32::MAX).then_some(id)
    }
}

/// One material pass.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaterialPass {
    /// One id for the mesh, or one per vertex.
    pub vertex_material_ids: Vec<u32>,
    /// One id for the mesh, or one per triangle.
    pub shader_ids: Vec<u32>,
    /// Per-vertex diffuse colour, RGBA; empty without one.
    pub dcg: Vec<[u8; 4]>,
    pub stages: Vec<TextureStage>,
}

impl MaterialPass {
    /// Vertex `i`'s vertex material id, if any.
    pub fn vertex_material_for(&self, vertex: usize) -> Option<u32> {
        match self.vertex_material_ids.as_slice() {
            [] => None,
            [one] => Some(*one),
            many => many.get(vertex).copied(),
        }
    }

    /// Triangle `tri`'s shader id, if any.
    pub fn shader_for(&self, tri: usize) -> Option<u32> {
        match self.shader_ids.as_slice() {
            [] => None,
            [one] => Some(*one),
            many => many.get(tri).copied(),
        }
    }
}

/// A mesh's render data.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RenderMesh {
    /// `Container.Mesh`, or the mesh's own name without a container.
    pub name: Vec<u8>,
    /// The mesh's own name (after the container's period).
    pub mesh_name: Vec<u8>,
    /// `W3D_MESH_FLAG_*`.
    pub attributes: u32,
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Vertex indices.
    pub triangles: Vec<[u32; 3]>,
    /// Each vertex's bone (`W3dVertInfStruct::BoneIdx`); empty without
    /// influences.
    pub influences: Vec<u16>,
    pub vertex_materials: Vec<VertexMaterial>,
    pub shaders: Vec<Shader>,
    /// Texture file names, as the mesh names them.
    pub textures: Vec<Vec<u8>>,
    pub passes: Vec<MaterialPass>,
    /// The pre-pass `W3D_CHUNK_TEXCOORDS`, as stored; empty without.
    pub texcoords: Vec<[f32; 2]>,
    /// The header's `Min` and `Max`: `MeshGeometryClass`'s object-space
    /// box (`BoundBoxMin`, `BoundBoxMax`).
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// A `W3dBoxStruct`: a box render object's `Container.Box` name,
/// attributes and its object-space centre and half extents.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RenderBox {
    pub name: Vec<u8>,
    pub attributes: u32,
    pub center: [f32; 3],
    pub extent: [f32; 3],
}

impl RenderBox {
    pub fn is_oriented(&self) -> bool {
        self.attributes & W3D_BOX_ATTRIBUTE_ORIENTED != 0
    }
}

/// A box chunk: version, attributes, the 32-byte name, colour, centre and
/// extent.
pub fn read_box(data: &[u8]) -> io::Result<RenderBox> {
    let mut r = Reader { data };
    let _version = r.u32()?;
    let attributes = r.u32()?;
    let name = r.name(2 * W3D_NAME_LEN)?;
    r.rgb()?;
    let center = r.vector()?;
    let extent = r.vector()?;
    Ok(RenderBox {
        name,
        attributes,
        center,
        extent,
    })
}

impl RenderMesh {
    pub fn is_skin(&self) -> bool {
        self.attributes & W3D_MESH_FLAG_GEOMETRY_TYPE_MASK == W3D_MESH_FLAG_GEOMETRY_TYPE_SKIN
    }

    pub fn is_hidden(&self) -> bool {
        self.attributes & W3D_MESH_FLAG_HIDDEN != 0
    }
}

fn read_vertex_material(data: &[u8]) -> io::Result<VertexMaterial> {
    let mut material = VertexMaterial::default();
    for chunk in chunks(data) {
        let chunk = chunk?;
        match chunk.id {
            W3D_CHUNK_VERTEX_MATERIAL_NAME => material.name = string(chunk.data),
            W3D_CHUNK_VERTEX_MATERIAL_INFO => {
                let mut r = Reader { data: chunk.data };
                material.attributes = r.u32()?;
                material.ambient = r.rgb()?;
                material.diffuse = r.rgb()?;
                material.specular = r.rgb()?;
                material.emissive = r.rgb()?;
                material.shininess = r.f32()?;
                material.opacity = r.f32()?;
                material.translucency = r.f32()?;
            }
            _ => {}
        }
    }
    Ok(material)
}

fn read_shaders(data: &[u8]) -> io::Result<Vec<Shader>> {
    let mut r = Reader { data };
    let mut out = Vec::with_capacity(data.len() / 16);
    while r.remaining() >= 16 {
        let b = r.bytes(16)?;
        out.push(Shader {
            depth_compare: b[0],
            depth_mask: b[1],
            dest_blend: b[3],
            pri_gradient: b[5],
            sec_gradient: b[6],
            src_blend: b[7],
            texturing: b[8],
            detail_color_func: b[9],
            detail_alpha_func: b[10],
            alpha_test: b[12],
        });
    }
    Ok(out)
}

fn read_textures(data: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    for chunk in chunks(data) {
        let chunk = chunk?;
        if chunk.id != W3D_CHUNK_TEXTURE {
            continue;
        }
        let mut name = Vec::new();
        for sub in chunks(chunk.data) {
            let sub = sub?;
            if sub.id == W3D_CHUNK_TEXTURE_NAME {
                name = string(sub.data);
            }
        }
        out.push(name);
    }
    Ok(out)
}

fn read_texcoords(data: &[u8]) -> Vec<[f32; 2]> {
    data.as_chunks::<8>()
        .0
        .iter()
        .map(|b| {
            [
                f32::from_le_bytes(b[0..4].try_into().unwrap()),
                f32::from_le_bytes(b[4..8].try_into().unwrap()),
            ]
        })
        .collect()
}

fn read_pass(data: &[u8]) -> io::Result<MaterialPass> {
    let mut pass = MaterialPass::default();
    for chunk in chunks(data) {
        let chunk = chunk?;
        match chunk.id {
            W3D_CHUNK_VERTEX_MATERIAL_IDS => pass.vertex_material_ids = ids(chunk.data),
            W3D_CHUNK_SHADER_IDS => pass.shader_ids = ids(chunk.data),
            W3D_CHUNK_DCG => {
                pass.dcg = chunk
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| [b[0], b[1], b[2], b[3]])
                    .collect();
            }
            W3D_CHUNK_TEXTURE_STAGE => {
                let mut stage = TextureStage::default();
                for sub in chunks(chunk.data) {
                    let sub = sub?;
                    match sub.id {
                        W3D_CHUNK_TEXTURE_IDS => stage.texture_ids = ids(sub.data),
                        W3D_CHUNK_STAGE_TEXCOORDS => stage.texcoords = read_texcoords(sub.data),
                        _ => {}
                    }
                }
                pass.stages.push(stage);
            }
            _ => {}
        }
    }
    Ok(pass)
}

fn vectors(data: &[u8], count: usize) -> io::Result<Vec<[f32; 3]>> {
    let mut r = Reader { data };
    let n = count.min(data.len() / 12);
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(r.vector()?);
    }
    Ok(out)
}

/// A mesh chunk's render data; `None` for a mesh without a
/// `W3dMeshHeader3Struct` first (which `MeshModelClass::Load_W3D` fails).
/// Vertices, normals and influences are read up to the header's count;
/// triangles up to its triangle count.
pub fn read_render_mesh(data: &[u8]) -> io::Result<Option<RenderMesh>> {
    let mut iter = chunks(data);
    let Some(header) = iter.next().transpose()? else {
        return Ok(None);
    };
    if header.id != W3D_CHUNK_MESH_HEADER3 {
        return Ok(None);
    }
    let mut r = Reader { data: header.data };
    let _version = r.u32()?;
    let attributes = r.u32()?;
    let mesh_name = r.name(W3D_NAME_LEN)?;
    let container = r.name(W3D_NAME_LEN)?;
    let tri_count = r.u32()? as usize;
    let vertex_count = r.u32()? as usize;
    // Materials, damage stages, sort level, prelit version, future count
    // and the vertex and face channels, then `Min` and `Max`.
    let (min, max) = (|| {
        r.bytes(28)?;
        Ok::<_, io::Error>((r.vector()?, r.vector()?))
    })()
    .unwrap_or_default();
    let mut name = Vec::new();
    if !container.is_empty() {
        name.extend(&container);
        name.push(b'.');
    }
    name.extend(&mesh_name);
    let mut mesh = RenderMesh {
        name,
        mesh_name,
        attributes,
        min,
        max,
        ..RenderMesh::default()
    };
    for chunk in iter {
        let chunk = chunk?;
        match chunk.id {
            W3D_CHUNK_VERTICES => mesh.vertices = vectors(chunk.data, vertex_count)?,
            W3D_CHUNK_VERTEX_NORMALS => mesh.normals = vectors(chunk.data, vertex_count)?,
            W3D_CHUNK_TEXCOORDS => mesh.texcoords = read_texcoords(chunk.data),
            W3D_CHUNK_VERTEX_INFLUENCES => {
                mesh.influences = chunk
                    .data
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .take(vertex_count)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]))
                    .collect();
            }
            W3D_CHUNK_TRIANGLES => {
                // `W3dTriStruct`: three indices, attributes, plane normal
                // and distance (32 bytes).
                mesh.triangles = chunk
                    .data
                    .as_chunks::<32>()
                    .0
                    .iter()
                    .take(tri_count)
                    .map(|b| {
                        [
                            u32::from_le_bytes(b[0..4].try_into().unwrap()),
                            u32::from_le_bytes(b[4..8].try_into().unwrap()),
                            u32::from_le_bytes(b[8..12].try_into().unwrap()),
                        ]
                    })
                    .collect();
            }
            W3D_CHUNK_SHADERS => mesh.shaders = read_shaders(chunk.data)?,
            W3D_CHUNK_VERTEX_MATERIALS => {
                for sub in chunks(chunk.data) {
                    let sub = sub?;
                    if sub.id == W3D_CHUNK_VERTEX_MATERIAL {
                        mesh.vertex_materials.push(read_vertex_material(sub.data)?);
                    }
                }
            }
            W3D_CHUNK_TEXTURES => mesh.textures = read_textures(chunk.data)?,
            W3D_CHUNK_MATERIAL_PASS => mesh.passes.push(read_pass(chunk.data)?),
            _ => {}
        }
    }
    // Indices past the vertices would read outside them.
    let n = mesh.vertices.len() as u32;
    mesh.triangles.retain(|t| t.iter().all(|&i| i < n));
    Ok(Some(mesh))
}

/// A W3D file's hierarchies, HLods and meshes for drawing; animations and
/// the other chunks are skipped. A top-level chunk running past the file
/// ends the read there, as the asset manager stops; a broken hierarchy,
/// HLod or mesh is skipped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ModelFile {
    pub hierarchies: Vec<Hierarchy>,
    pub hlods: Vec<HLod>,
    pub meshes: Vec<RenderMesh>,
    pub boxes: Vec<RenderBox>,
}

pub fn read_model_file(data: &[u8]) -> ModelFile {
    let mut file = ModelFile::default();
    let mut pos = 0usize;
    while let Some(head) = data.get(pos..pos.saturating_add(8)) {
        let id = u32::from_le_bytes(head[0..4].try_into().unwrap());
        let len = (u32::from_le_bytes(head[4..8].try_into().unwrap()) & 0x7fff_ffff) as usize;
        let start = pos + 8;
        let Some(chunk) = data.get(start..start.saturating_add(len)) else {
            break;
        };
        pos = start + len;
        match id {
            W3D_CHUNK_HIERARCHY => {
                if let Ok(h) = read_hierarchy(chunk) {
                    file.hierarchies.push(h);
                }
            }
            W3D_CHUNK_HLOD => {
                if let Ok(h) = read_hlod(chunk) {
                    file.hlods.push(h);
                }
            }
            W3D_CHUNK_MESH => {
                if let Ok(Some(m)) = read_render_mesh(chunk) {
                    file.meshes.push(m);
                }
            }
            W3D_CHUNK_BOX => {
                if let Ok(b) = read_box(chunk) {
                    file.boxes.push(b);
                }
            }
            _ => {}
        }
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(id: u32, body: &[u8], sub: bool) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        let size = body.len() as u32 | if sub { 0x8000_0000 } else { 0 };
        out.extend(size.to_le_bytes());
        out.extend(body);
        out
    }

    fn name16(s: &[u8]) -> Vec<u8> {
        let mut n = s.to_vec();
        n.resize(16, 0);
        n
    }

    fn f(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn u(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    fn header(attributes: u32, tris: u32, verts: u32) -> Vec<u8> {
        let mut h = Vec::new();
        h.extend(u(&[0x0004_0002, attributes]));
        h.extend(name16(b"TURRET"));
        h.extend(name16(b"AVTANK"));
        h.extend(u(&[tris, verts]));
        h.resize(116, 0);
        chunk(W3D_CHUNK_MESH_HEADER3, &h, false)
    }

    fn sample_mesh() -> Vec<u8> {
        let mut body = header(W3D_MESH_FLAG_TWO_SIDED, 1, 3);
        body.extend(chunk(
            W3D_CHUNK_VERTICES,
            &f(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]),
            false,
        ));
        body.extend(chunk(
            W3D_CHUNK_VERTEX_NORMALS,
            &f(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
            false,
        ));
        let mut tri = u(&[0, 1, 2, 0]);
        tri.extend(f(&[0.0, 0.0, 1.0, 0.0]));
        body.extend(chunk(W3D_CHUNK_TRIANGLES, &tri, false));
        // One vertex material: diffuse red, half opaque.
        let mut info = u(&[0]);
        info.extend([255, 255, 255, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        info.extend(f(&[1.0, 0.5, 0.0]));
        let vm = [
            chunk(W3D_CHUNK_VERTEX_MATERIAL_NAME, b"red\0", false),
            chunk(W3D_CHUNK_VERTEX_MATERIAL_INFO, &info, false),
        ]
        .concat();
        body.extend(chunk(
            W3D_CHUNK_VERTEX_MATERIALS,
            &chunk(W3D_CHUNK_VERTEX_MATERIAL, &vm, true),
            true,
        ));
        // One shader: alpha blend with alpha test.
        let mut shader = [0u8; 16];
        shader[3] = 5;
        shader[7] = 2;
        shader[12] = 1;
        body.extend(chunk(W3D_CHUNK_SHADERS, &shader, false));
        let tex = chunk(
            W3D_CHUNK_TEXTURE,
            &chunk(W3D_CHUNK_TEXTURE_NAME, b"AVTank.tga\0", false),
            true,
        );
        body.extend(chunk(W3D_CHUNK_TEXTURES, &tex, true));
        let stage = [
            chunk(W3D_CHUNK_TEXTURE_IDS, &u(&[0]), false),
            chunk(
                W3D_CHUNK_STAGE_TEXCOORDS,
                &f(&[0.0, 0.0, 1.0, 0.25, 0.0, 1.0]),
                false,
            ),
        ]
        .concat();
        let pass = [
            chunk(W3D_CHUNK_VERTEX_MATERIAL_IDS, &u(&[0]), false),
            chunk(W3D_CHUNK_SHADER_IDS, &u(&[0]), false),
            chunk(
                W3D_CHUNK_DCG,
                &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
                false,
            ),
            chunk(W3D_CHUNK_TEXTURE_STAGE, &stage, true),
        ]
        .concat();
        body.extend(chunk(W3D_CHUNK_MATERIAL_PASS, &pass, true));
        chunk(W3D_CHUNK_MESH, &body, true)
    }

    #[test]
    fn a_mesh_reads_its_geometry_materials_and_pass() {
        let file = read_model_file(&sample_mesh());
        assert_eq!(file.meshes.len(), 1);
        let m = &file.meshes[0];
        assert_eq!(m.name, b"AVTANK.TURRET");
        assert_eq!(m.mesh_name, b"TURRET");
        assert_eq!(m.vertices.len(), 3);
        assert_eq!(m.normals[2], [0.0, 0.0, 1.0]);
        assert_eq!(m.triangles, vec![[0, 1, 2]]);
        assert_eq!(m.vertex_materials[0].name, b"red");
        assert_eq!(m.vertex_materials[0].diffuse, [255, 0, 0]);
        assert_eq!(m.vertex_materials[0].opacity, 0.5);
        assert_eq!(m.shaders[0].dest_blend, 5);
        assert_eq!(m.shaders[0].src_blend, 2);
        assert_eq!(m.shaders[0].alpha_test, 1);
        assert_eq!(m.textures, vec![b"AVTank.tga".to_vec()]);
        let pass = &m.passes[0];
        assert_eq!(pass.vertex_material_for(2), Some(0));
        assert_eq!(pass.shader_for(0), Some(0));
        assert_eq!(pass.dcg[1], [5, 6, 7, 8]);
        assert_eq!(pass.stages[0].texture_for(0), Some(0));
        // `read_stage_texcoords` flips V.
        assert_eq!(pass.stages[0].uv(1), [1.0, 0.75]);
        assert!(!m.is_skin() && !m.is_hidden());
    }

    #[test]
    fn per_triangle_ids_and_missing_textures() {
        let stage = TextureStage {
            texture_ids: vec![3, u32::MAX, 1],
            texcoords: Vec::new(),
        };
        assert_eq!(stage.texture_for(0), Some(3));
        assert_eq!(stage.texture_for(1), None);
        assert_eq!(stage.texture_for(2), Some(1));
        assert_eq!(stage.texture_for(3), None);
        assert_eq!(stage.uv(0), [0.0, 0.0]);
        let pass = MaterialPass {
            vertex_material_ids: vec![0, 1, 1],
            shader_ids: vec![],
            ..MaterialPass::default()
        };
        assert_eq!(pass.vertex_material_for(1), Some(1));
        assert_eq!(pass.shader_for(0), None);
    }

    #[test]
    fn influences_and_out_of_range_triangles() {
        let mut body = header(W3D_MESH_FLAG_GEOMETRY_TYPE_SKIN, 2, 2);
        body.extend(chunk(
            W3D_CHUNK_VERTICES,
            &f(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            false,
        ));
        let mut inf = vec![3, 0, 0, 0, 0, 0, 0, 0];
        inf.extend([7, 0, 0, 0, 0, 0, 0, 0]);
        body.extend(chunk(W3D_CHUNK_VERTEX_INFLUENCES, &inf, false));
        let mut tris = u(&[0, 1, 0, 0]);
        tris.extend(f(&[0.0; 4]));
        tris.extend(u(&[0, 1, 9, 0]));
        tris.extend(f(&[0.0; 4]));
        body.extend(chunk(W3D_CHUNK_TRIANGLES, &tris, false));
        let m = read_render_mesh(&body).unwrap().unwrap();
        assert!(m.is_skin());
        assert_eq!(m.influences, vec![3, 7]);
        // The triangle naming vertex 9 is dropped.
        assert_eq!(m.triangles, vec![[0, 1, 0]]);
    }

    #[test]
    fn a_mesh_without_its_header_is_skipped_and_a_short_file_ends() {
        let mut data = chunk(W3D_CHUNK_MESH, &chunk(W3D_CHUNK_VERTICES, &[], false), true);
        data.extend(sample_mesh());
        // A chunk claiming more than the file holds ends the read.
        data.extend(chunk(W3D_CHUNK_MESH, &[0; 4], true)[..10].to_vec());
        let file = read_model_file(&data);
        assert_eq!(file.meshes.len(), 1);
    }

    #[test]
    fn a_mesh_keeps_its_header_box_and_a_box_chunk_reads() {
        let mut h = Vec::new();
        h.extend(u(&[0x0004_0002, 0]));
        h.extend(name16(b"BODY"));
        h.extend(name16(b"AVTANK"));
        h.extend(u(&[0, 0]));
        h.extend([0; 28]);
        h.extend(f(&[-1.0, -2.0, -3.0, 4.0, 5.0, 6.0]));
        h.resize(116, 0);
        let mut data = chunk(
            W3D_CHUNK_MESH,
            &chunk(W3D_CHUNK_MESH_HEADER3, &h, false),
            true,
        );
        let mut b = u(&[1, W3D_BOX_ATTRIBUTE_ORIENTED]);
        let mut name = b"AVTANK.BOUNDINGBOX".to_vec();
        name.resize(32, 0);
        b.extend(name);
        b.extend([9, 9, 9, 0]);
        b.extend(f(&[0.5, 0.0, 7.0, 10.0, 6.0, 7.5]));
        data.extend(chunk(W3D_CHUNK_BOX, &b, false));
        let file = read_model_file(&data);
        assert_eq!(file.meshes[0].min, [-1.0, -2.0, -3.0]);
        assert_eq!(file.meshes[0].max, [4.0, 5.0, 6.0]);
        assert_eq!(
            file.boxes,
            vec![RenderBox {
                name: b"AVTANK.BOUNDINGBOX".to_vec(),
                attributes: W3D_BOX_ATTRIBUTE_ORIENTED,
                center: [0.5, 0.0, 7.0],
                extent: [10.0, 6.0, 7.5],
            }]
        );
        assert!(file.boxes[0].is_oriented());
    }
}
