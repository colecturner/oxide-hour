// Based on EA's w3d_file.h, meshmdlio.cpp (MeshModelClass::Load_W3D and
// its read_* helpers) and part_ldr.cpp (ParticleEmitterDefClass::Load_W3D);
// see reference/w3d.json.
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
pub const W3D_CHUNK_VERTEX_MAPPER_ARGS0: u32 = 0x2e;
pub const W3D_CHUNK_VERTEX_MAPPER_ARGS1: u32 = 0x2f;
pub const W3D_CHUNK_TEXTURES: u32 = 0x30;
pub const W3D_CHUNK_TEXTURE: u32 = 0x31;
pub const W3D_CHUNK_TEXTURE_NAME: u32 = 0x32;
pub const W3D_CHUNK_TEXTURE_INFO: u32 = 0x33;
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
    /// `W3D_CHUNK_VERTEX_MAPPER_ARGS0` and `ARGS1`: each stage's mapper
    /// arguments, INI lines (`UPerSec=0.5`) read as the `[Args]` section.
    pub mapper_args: [Vec<u8>; 2],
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
            mapper_args: [Vec::new(), Vec::new()],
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
    /// Each texture's `W3dTextureInfoStruct::Attributes`
    /// (`W3DTEXTURE_*`), when it has a `W3D_CHUNK_TEXTURE_INFO`; the
    /// animation fields after them are read by nothing in WW3D2.
    pub texture_infos: Vec<Option<u16>>,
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
            W3D_CHUNK_VERTEX_MAPPER_ARGS0 => material.mapper_args[0] = string(chunk.data),
            W3D_CHUNK_VERTEX_MAPPER_ARGS1 => material.mapper_args[1] = string(chunk.data),
            _ => {}
        }
    }
    Ok(material)
}

/// A `W3dShaderStruct`.
fn shader_of(b: &[u8]) -> Shader {
    Shader {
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
    }
}

fn read_shaders(data: &[u8]) -> io::Result<Vec<Shader>> {
    let mut r = Reader { data };
    let mut out = Vec::with_capacity(data.len() / 16);
    while r.remaining() >= 16 {
        out.push(shader_of(r.bytes(16)?));
    }
    Ok(out)
}

/// Each texture's name and, as `Load_Texture` reads them, the attributes
/// of its texture info.
fn read_textures(data: &[u8]) -> io::Result<Vec<(Vec<u8>, Option<u16>)>> {
    let mut out = Vec::new();
    for chunk in chunks(data) {
        let chunk = chunk?;
        if chunk.id != W3D_CHUNK_TEXTURE {
            continue;
        }
        let mut name = Vec::new();
        let mut info = None;
        for sub in chunks(chunk.data) {
            let sub = sub?;
            match sub.id {
                W3D_CHUNK_TEXTURE_NAME => name = string(sub.data),
                W3D_CHUNK_TEXTURE_INFO => {
                    if let Some(a) = sub.data.get(0..2) {
                        info = Some(u16::from_le_bytes([a[0], a[1]]));
                    }
                }
                _ => {}
            }
        }
        out.push((name, info));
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
            W3D_CHUNK_TEXTURES => {
                (mesh.textures, mesh.texture_infos) =
                    read_textures(chunk.data)?.into_iter().unzip();
            }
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
    pub emitters: Vec<EmitterDef>,
}

pub const W3D_CHUNK_EMITTER: u32 = 0x500;
const W3D_CHUNK_EMITTER_HEADER: u32 = 0x501;
const W3D_CHUNK_EMITTER_INFO: u32 = 0x503;
const W3D_CHUNK_EMITTER_INFOV2: u32 = 0x504;
const W3D_CHUNK_EMITTER_PROPS: u32 = 0x505;
const W3D_CHUNK_EMITTER_ROTATION_KEYFRAMES: u32 = 0x50a;
const W3D_CHUNK_EMITTER_FRAME_KEYFRAMES: u32 = 0x50b;

/// `Vector3Randomizer`'s volumes, as `ParticleEmitterDefClass::
/// Create_Randomizer` makes them from a `W3dVolumeRandomizerStruct`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Randomizer {
    /// `CLASSID_SOLIDBOX`: each axis within its extent either way.
    SolidBox([f32; 3]),
    SolidSphere(f32),
    HollowSphere(f32),
    /// Radius, then height.
    SolidCylinder(f32, f32),
    None,
}

/// A keyframed particle property (`ParticlePropertyStruct`): the value at
/// birth, then each later key's time in seconds and value, and the
/// randomizer's range.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Keys<T> {
    pub start: T,
    pub keys: Vec<(f32, T)>,
    pub random: T,
}

/// A particle emitter prototype (`ParticleEmitterDefClass`).
#[derive(Debug, Clone, PartialEq)]
pub struct EmitterDef {
    pub name: Vec<u8>,
    pub texture: Vec<u8>,
    /// Seconds.
    pub lifetime: f32,
    /// Bursts a second.
    pub emission_rate: f32,
    /// 0 for no limit.
    pub max_emissions: f32,
    /// World units a second, and a second squared.
    pub velocity: [f32; 3],
    pub acceleration: [f32; 3],
    pub burst_size: u32,
    pub creation_volume: Randomizer,
    pub velocity_random: Randomizer,
    pub outward_velocity: f32,
    pub velocity_inherit: f32,
    pub shader: Shader,
    /// `W3D_EMITTER_RENDER_MODE_*` and `W3D_EMITTER_FRAME_MODE_*`.
    pub render_mode: u32,
    pub frame_mode: u32,
    /// Colours 0 to 1.
    pub colors: Keys<[f32; 3]>,
    pub opacities: Keys<f32>,
    pub sizes: Keys<f32>,
    /// Rotational velocity keys (rotations a second) with the random
    /// initial rotational velocity, and the random initial orientation
    /// (rotations).
    pub rotations: Keys<f32>,
    pub orientation_random: f32,
    pub frames: Keys<f32>,
}

fn randomizer(r: &mut Reader<'_>) -> io::Result<Randomizer> {
    let class = r.u32()?;
    let v = [r.f32()?, r.f32()?, r.f32()?];
    r.bytes(16)?;
    Ok(match class {
        0 => Randomizer::SolidBox(v),
        1 => Randomizer::SolidSphere(v[0]),
        2 => Randomizer::HollowSphere(v[0]),
        3 => Randomizer::SolidCylinder(v[0], v[1]),
        _ => Randomizer::None,
    })
}

fn rgba(r: &mut Reader<'_>) -> io::Result<[u8; 4]> {
    Ok([r.u8()?, r.u8()?, r.u8()?, r.u8()?])
}

fn unit(c: [u8; 4]) -> [f32; 3] {
    [0, 1, 2].map(|i| f32::from(c[i]) / 255.0)
}

/// Keyframes as `Read_Props` reads them: the first is the start value.
fn read_keys(r: &mut Reader<'_>, count: u32, keys: &mut Keys<f32>) -> io::Result<()> {
    for i in 0..count {
        let t = r.f32()?;
        let v = r.f32()?;
        if i == 0 {
            keys.start = v;
        } else {
            keys.keys.push((t, v));
        }
    }
    Ok(())
}

impl Default for EmitterDef {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            texture: Vec::new(),
            lifetime: 0.0,
            emission_rate: 0.0,
            max_emissions: 0.0,
            velocity: [0.0; 3],
            acceleration: [0.0; 3],
            burst_size: 1,
            creation_volume: Randomizer::SolidBox([0.0; 3]),
            velocity_random: Randomizer::SolidBox([0.0; 3]),
            outward_velocity: 0.0,
            velocity_inherit: 0.0,
            shader: Shader::default(),
            render_mode: 0,
            frame_mode: 0,
            colors: Keys::default(),
            opacities: Keys::default(),
            sizes: Keys::default(),
            rotations: Keys::default(),
            orientation_random: 0.0,
            frames: Keys::default(),
        }
    }
}

/// `ParticleEmitterDefClass::Load_W3D`: the header, user data and info,
/// then for version 2 the second info and the properties (a version 1
/// emitter is converted as `Convert_To_Ver2` does), then the later
/// keyframe chunks.
pub fn read_emitter(data: &[u8]) -> io::Result<EmitterDef> {
    let mut def = EmitterDef::default();
    let mut version = 0;
    let mut info_v1 = None;
    for chunk in chunks(data) {
        let chunk = chunk?;
        let mut r = Reader { data: chunk.data };
        match chunk.id {
            W3D_CHUNK_EMITTER_HEADER => {
                version = r.u32()?;
                def.name = r.name(W3D_NAME_LEN)?;
            }
            W3D_CHUNK_EMITTER_INFO => {
                // The texture's file name without its path.
                let path = r.name(260)?;
                def.texture = path
                    .rsplit(|&b| b == b'\\')
                    .next()
                    .unwrap_or(&path)
                    .to_vec();
                let start_size = r.f32()?;
                let _end_size = r.f32()?;
                def.lifetime = r.f32()?;
                def.emission_rate = r.f32()?;
                def.max_emissions = r.f32()?;
                let velocity_random = r.f32()?;
                let position_random = r.f32()?;
                let fade_time = r.f32()?;
                let _gravity = r.f32()?;
                let _elasticity = r.f32()?;
                def.velocity = r.vector()?;
                def.acceleration = r.vector()?;
                let start = rgba(&mut r)?;
                let end = rgba(&mut r)?;
                info_v1 = Some((
                    start_size,
                    velocity_random,
                    position_random,
                    fade_time,
                    start,
                    end,
                ));
            }
            W3D_CHUNK_EMITTER_INFOV2 if version > 0x0001_0000 => {
                def.burst_size = r.u32()?;
                def.creation_volume = randomizer(&mut r)?;
                def.velocity_random = randomizer(&mut r)?;
                def.outward_velocity = r.f32()?;
                def.velocity_inherit = r.f32()?;
                def.shader = shader_of(r.bytes(16)?);
                def.render_mode = r.u32()?;
                def.frame_mode = r.u32()?;
            }
            W3D_CHUNK_EMITTER_PROPS if version > 0x0001_0000 => {
                let counts = [r.u32()?, r.u32()?, r.u32()?];
                let color_random = unit(rgba(&mut r)?);
                def.colors.random = color_random;
                def.opacities.random = r.f32()?;
                def.sizes.random = r.f32()?;
                r.bytes(16)?;
                for i in 0..counts[0] {
                    let t = r.f32()?;
                    let c = unit(rgba(&mut r)?);
                    if i == 0 {
                        def.colors.start = c;
                    } else {
                        def.colors.keys.push((t, c));
                    }
                }
                // A black last key under a colour randomizer goes below
                // zero, so that every randomized colour ends black.
                let n = def.colors.keys.len();
                if n > 1
                    && def.colors.keys[n - 1].1 == [0.0; 3]
                    && color_random.iter().any(|&c| c > 0.0)
                {
                    def.colors.keys[n - 1].1 = color_random.map(|c| -c);
                }
                read_keys(&mut r, counts[1], &mut def.opacities)?;
                read_keys(&mut r, counts[2], &mut def.sizes)?;
            }
            W3D_CHUNK_EMITTER_ROTATION_KEYFRAMES => {
                let count = r.u32()?;
                def.rotations.random = r.f32()?;
                def.orientation_random = r.f32()?;
                r.u32()?;
                read_keys(&mut r, count, &mut def.rotations)?;
            }
            W3D_CHUNK_EMITTER_FRAME_KEYFRAMES => {
                let count = r.u32()?;
                def.frames.random = r.f32()?;
                r.bytes(8)?;
                read_keys(&mut r, count, &mut def.frames)?;
            }
            _ => {}
        }
    }
    if version <= 0x0001_0000 {
        let Some((start_size, velocity_random, position_random, fade_time, start, end)) = info_v1
        else {
            return Err(invalid("an emitter without its info"));
        };
        // `Convert_To_Ver2`: an additive shader (alpha blended for a
        // texture with alpha, which is not looked at here), box
        // randomizers, and a fade from the start colour to the end one.
        def.shader = Shader {
            depth_compare: 3,
            dest_blend: 1,
            src_blend: 1,
            texturing: 1,
            ..Shader::default()
        };
        let p = position_random / 1000.0;
        def.creation_volume = Randomizer::SolidBox([p; 3]);
        def.velocity_random = Randomizer::SolidBox([velocity_random; 3]);
        def.colors = Keys {
            start: unit(start),
            keys: vec![(fade_time, unit(end))],
            random: [0.0; 3],
        };
        def.opacities = Keys {
            start: f32::from(start[3]) / 255.0,
            keys: vec![(fade_time, f32::from(end[3]) / 255.0)],
            random: 0.0,
        };
        def.sizes = Keys {
            start: start_size,
            keys: Vec::new(),
            random: 0.0,
        };
    }
    Ok(def)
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
            W3D_CHUNK_EMITTER => {
                if let Ok(e) = read_emitter(chunk) {
                    file.emitters.push(e);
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
        // Clamped on U, no LOD; an animation of 4 frames at 15 a second.
        let mut tex_info = vec![0x0c, 0, 0, 0, 4, 0, 0, 0];
        tex_info.extend(15f32.to_le_bytes());
        let tex = chunk(
            W3D_CHUNK_TEXTURE,
            &[
                chunk(W3D_CHUNK_TEXTURE_NAME, b"AVTank.tga\0", false),
                chunk(W3D_CHUNK_TEXTURE_INFO, &tex_info, false),
            ]
            .concat(),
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
        assert_eq!(m.texture_infos, vec![Some(0x0c)]);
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

    #[test]
    fn an_emitter_reads_its_info_and_keyframes() {
        let mut header = 0x0002_0000u32.to_le_bytes().to_vec();
        header.extend(name16(b"EXHydrant"));
        let mut info = b"art\\exhydrant.tga".to_vec();
        info.resize(260, 0);
        info.extend(f(&[0.0, 0.0, 1.5, 30.3, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]));
        info.extend(f(&[0.0, 0.0, 80.0, 0.0, 0.0, -100.0]));
        info.extend([0; 8]);
        let mut v2 = u(&[5, 0]);
        v2.extend(f(&[0.1, 0.1, 0.1]));
        v2.extend([0; 16]);
        v2.extend(u(&[1]));
        v2.extend(f(&[0.5, 0.0, 0.0]));
        v2.extend([0; 16]);
        v2.extend(f(&[7.0, 0.0]));
        v2.extend([3, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 1, 0, 0, 0]);
        v2.extend(u(&[1, 0, 0, 0, 0, 0, 0, 0]));
        let mut props = u(&[2, 1, 2]);
        props.extend([0, 0, 0, 0]);
        props.extend(f(&[0.0, 1.0]));
        props.extend([0; 16]);
        props.extend(f(&[0.0]));
        props.extend([154, 235, 255, 0]);
        props.extend(f(&[1.5]));
        props.extend([0, 0, 0, 0]);
        props.extend(f(&[0.0, 1.0, 0.0, 1.5, 1.5, 1.0]));
        let mut body = chunk(0x501, &header, false);
        body.extend(chunk(0x502, &[0; 12], false));
        body.extend(chunk(0x503, &info, false));
        body.extend(chunk(0x504, &v2, false));
        body.extend(chunk(0x505, &props, false));
        let file = read_model_file(&chunk(W3D_CHUNK_EMITTER, &body, true));
        let e = &file.emitters[0];
        assert_eq!(e.name, b"EXHydrant");
        assert_eq!(e.texture, b"exhydrant.tga");
        assert_eq!((e.lifetime, e.emission_rate, e.burst_size), (1.5, 30.3, 5));
        assert_eq!(e.velocity, [0.0, 0.0, 80.0]);
        assert_eq!(e.acceleration, [0.0, 0.0, -100.0]);
        assert_eq!(e.creation_volume, Randomizer::SolidBox([0.1; 3]));
        assert_eq!(e.velocity_random, Randomizer::SolidSphere(0.5));
        assert_eq!(e.outward_velocity, 7.0);
        assert_eq!((e.shader.src_blend, e.shader.alpha_test), (1, 1));
        assert_eq!(e.render_mode, 1);
        assert_eq!(e.colors.start, [154.0 / 255.0, 235.0 / 255.0, 1.0]);
        // A black last colour under no randomizer stays black.
        assert_eq!(e.colors.keys, [(1.5, [0.0; 3])]);
        assert_eq!(e.opacities.start, 1.0);
        assert_eq!(e.sizes.random, 1.0);
        assert_eq!(
            (e.sizes.start, e.sizes.keys.clone()),
            (1.5, vec![(1.5, 1.0)])
        );
    }
}
