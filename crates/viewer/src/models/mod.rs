//! The objects' W3D models for the 3D view, CPU side: which model a drawable
//! shows, loading it from the archives, posing it and baking it into draw
//! parts the GPU side ([`crate::render3d`]) uploads once.
//!
//! How the original picks and builds a drawable's model:
//! - Each of the template's draw modules (`W3DModelDraw` and the tank,
//!   truck, supply and overlord draws built on it) shows the condition
//!   state `W3DModelDrawModuleData::findBestInfo` picks for the drawable's
//!   model condition flags, and that state's `Model` (`None` is nothing).
//!   `W3DTreeDraw` and `W3DPropDraw` name one model each; a tree's
//!   `TextureName` replaces its mesh's texture.
//! - `W3DAssetManager::Create_Render_Obj` loads `Art\W3D\<model>.w3d`: an
//!   HLod of that name whose sub-objects (meshes, by their
//!   `CONTAINER.MESH` names) hang on its hierarchy's bones (the hierarchy
//!   may be in its own file, named after it); without an HLod, a mesh of
//!   that name alone.
//! - The bones take `HTreeClass::Base_Update`'s base pose: the root pivot
//!   the root transform, each other its parent's transform times its own
//!   translation and rotation. A rigid mesh moves with its sub-object's
//!   bone; a skin's vertices each with their influence's bone.
//! - A state's `HideSubObject`/`ShowSubObject` and the mesh's
//!   `W3D_MESH_FLAG_HIDDEN` hide meshes. Muzzle flashes are baked on their
//!   own bones, which the draw collapses while they are hidden
//!   (`hideAllMuzzleFlashes`, `handleClientRecoil`; see `visuals.rs`).
//! - House colour (`W3DAssetManager::Recolor_Mesh`): a mesh whose own name
//!   starts with `HOUSECOLOR` takes the player's colour as its vertex
//!   materials' ambient and diffuse; a texture whose name starts with
//!   `ZHCA` is recoloured by its alpha (`remapAlphaTexture32Bit`: each
//!   pixel moves towards the colour by `1 - alpha` and turns opaque).
//!   `ZHCD` palette textures are drawn uncoloured here.
//!
//! - Vertices stay in their bone's space with the bone's index; each frame
//!   [`Skeleton::pose`] poses an instance's bones (animation and turrets,
//!   see [`crate::animate`]) and the GPU moves each vertex by its bone.
//!
//! - Each material pass is drawn in turn over the one before (an
//!   environment-mapped chrome pass under an alpha-blended paint pass, as
//!   the Comanche's), its stage 0 mapper giving the coordinates.
//!
//! Simplified: the top level of detail only, the first texture stage of
//! each pass only, no tracks, recoil, shadows, particle effects or bone
//! attachments. An animation's visibility channels collapse the bones
//! they hide ([`collapse_hidden_bones`]).

use iron_dunes_data::module::{
    ModelConditionInfo, ModuleData, TireData, TreadData, W3DModelDrawModuleData,
};
use iron_dunes_formats::texture::{self, Rgba};
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_formats::w3d::{HLod, Hierarchy};
use iron_dunes_formats::w3d_anim::{read_animations, Animation};
use iron_dunes_formats::w3d_render::{
    read_model_file, EmitterDef, MaterialPass, RenderBox, RenderMesh, Shader, VertexMaterial,
};
use std::collections::{BTreeSet, HashMap, HashSet};

/// How a part's pixels reach the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Blend {
    Opaque,
    /// Opaque, dropping pixels whose alpha is under half.
    AlphaTest,
    /// Source alpha over the destination.
    Alpha,
    /// Added to the destination.
    Additive,
    /// Added to the destination scaled by one minus the source
    /// (`SRCBLEND_ONE`, `DSTBLEND_ONE_MINUS_SRC_COLOR`).
    Screen,
    /// The destination times the source (`SRCBLEND_ZERO`,
    /// `DSTBLEND_SRC_COLOR`).
    Multiply,
}

/// How a part takes its owner's house colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum House {
    None,
    /// A `HOUSECOLOR` mesh: the colour is its material's.
    Material,
    /// A `ZHCA` texture: the colour shows where its alpha is low.
    TextureAlpha,
}

/// How a part's first texture stage takes its coordinates
/// (`VertexMaterialClass::Init_From_Material3`'s stage 0 mapper).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mapping {
    /// The mesh's own coordinates.
    Uv,
    /// `EnvironmentMapperClass`: the camera space reflection vector,
    /// scaled by a half and moved by a half.
    Environment,
    /// `ClassicEnvironmentMapperClass`: the camera space normal, so.
    CheapEnvironment,
    /// `EdgeMapperClass`: u is half the camera space normal's (or with
    /// `UseReflect`, the reflection vector's) z plus a half, v the
    /// mapper's running `VOffset` ([`EdgeMapper`]).
    Edge { reflect: bool },
}

/// `W3DVERTMAT_STAGE*_MAPPING_EDGE`.
const MAPPING_EDGE: u32 = 17;
/// `W3DVERTMAT_STAGE*_MAPPING_GRID`.
const MAPPING_GRID: u32 = 7;

/// A stage's mapper (`Init_From_Material3`'s switches on
/// `W3DVERTMAT_STAGE0_MAPPING_MASK` and stage 1's) as far as it picks the
/// coordinates' source, with the stage's mapper arguments; the mappers
/// not drawn yet keep the mesh's coordinates.
pub fn stage_mapping(attributes: u32, args: &[u8], stage: usize) -> Mapping {
    let shift = if stage == 0 { 16 } else { 8 };
    match (attributes >> shift) & 0xff {
        1 => Mapping::Environment,
        2 => Mapping::CheapEnvironment,
        MAPPING_EDGE => Mapping::Edge {
            reflect: ini_bool(args, "UseReflect", false),
        },
        _ => Mapping::Uv,
    }
}

/// A texture stage's animated mapper: the texture matrix it computes
/// from the sync time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StageMapper {
    Linear(UvScroll),
    Grid(GridMapper),
    Edge(EdgeMapper),
}

impl StageMapper {
    /// The stage's mapper when it is one that moves with time.
    pub fn of(attributes: u32, args: &[u8], stage: usize) -> Option<Self> {
        let shift = if stage == 0 { 16 } else { 8 };
        match (attributes >> shift) & 0xff {
            MAPPING_GRID => Some(Self::Grid(GridMapper::of(args))),
            MAPPING_EDGE => Some(Self::Edge(EdgeMapper::of(args))),
            _ => UvScroll::of(attributes, args, stage).map(Self::Linear),
        }
    }

    /// The texture matrix's scale and offset after `ms` of sync time (an
    /// edge mapper's: the z scale, 0, the u offset, then v).
    pub fn at(&self, ms: f64) -> [f32; 4] {
        match self {
            Self::Linear(s) => s.at(ms),
            Self::Grid(g) => g.at(ms),
            Self::Edge(e) => e.at(ms),
        }
    }
}

/// `GridTextureMapperClass`: a texture of `2^Log2Width` square cells
/// played as frames, `FPS` a second, by moving the coordinates (the mesh
/// maps one cell) to the current frame's cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridMapper {
    /// `MSPerFrame`: `(unsigned int)(1000 / |fps|)`, 1 when still.
    pub ms_per_frame: u32,
    /// `Sign`: 1 forwards, -1 backwards, 0 still (`FPS=0`).
    pub sign: i32,
    pub log2_width: u32,
    /// `LastFrame`: `Last`, or every cell when 0.
    pub last_frame: u32,
    /// `Offset % LastFrame`, the first frame (counted from the end when
    /// backwards).
    pub offset: u32,
}

impl GridMapper {
    /// `GridTextureMapperClass(const INIClass &, ...)` and `initialize`.
    pub fn of(args: &[u8]) -> Self {
        let fps = ini_value(args, "FPS").map_or(1.0, atof);
        let log2_width = ini_int(args, "Log2Width", 1) as u32;
        let width = 1u32.wrapping_shl(log2_width);
        let mut last_frame = ini_int(args, "Last", 0) as u32;
        if last_frame == 0 {
            last_frame = width.wrapping_mul(width);
        }
        let offset = (ini_int(args, "Offset", 0) as u32)
            .checked_rem(last_frame)
            .unwrap_or(0);
        let (sign, ms_per_frame) = if fps == 0.0 {
            (0, 1)
        } else {
            (
                if fps < 0.0 { -1 } else { 1 },
                ((1000.0 / fps.abs()) as u32).max(1),
            )
        };
        Self {
            ms_per_frame,
            sign,
            log2_width,
            last_frame,
            offset,
        }
    }

    /// The frame after `ms`: `update_temporal_state` run on from the
    /// first frame, whole frames of `MSPerFrame` at a time.
    pub fn frame(&self, ms: f64) -> u32 {
        let last = i64::from(self.last_frame.max(1));
        let start = if self.sign >= 0 {
            i64::from(self.offset)
        } else {
            last - 1 - i64::from(self.offset)
        };
        let steps = (ms.max(0.0) as u64 / u64::from(self.ms_per_frame)) as i64;
        (start + steps.wrapping_mul(i64::from(self.sign))).rem_euclid(last) as u32
    }

    /// `calculate_uv_offset` of the frame: its cell's column and row
    /// over the grid's width.
    pub fn at(&self, ms: f64) -> [f32; 4] {
        let frame = self.frame(ms);
        let row_mask = !(u32::MAX.wrapping_shl(self.log2_width));
        let col_mask = row_mask.wrapping_shl(self.log2_width);
        let x = frame & row_mask;
        let y = (frame & col_mask).wrapping_shr(self.log2_width);
        let oo = 1.0 / 1u32.wrapping_shl(self.log2_width) as f32;
        [1.0, 1.0, x as f32 * oo, y as f32 * oo]
    }
}

/// `EdgeMapperClass`'s arguments: `VPerSec` and `VStart` (`UseReflect`
/// is in [`Mapping::Edge`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeMapper {
    pub v_per_sec: f32,
    pub v_start: f32,
}

impl EdgeMapper {
    pub fn of(args: &[u8]) -> Self {
        Self {
            v_per_sec: ini_value(args, "VPerSec").map_or(0.0, atof),
            v_start: ini_value(args, "VStart").map_or(0.0, atof),
        }
    }

    /// `Calculate_Texture_Matrix`: `VOffset` runs on at `VPerSec` and
    /// keeps its fraction; u is half of z plus a half.
    pub fn at(&self, ms: f64) -> [f32; 4] {
        let v = f64::from(self.v_start) + ms * 0.001 * f64::from(self.v_per_sec);
        [0.5, 0.0, 0.5, (v - v.floor()) as f32]
    }
}

/// How a texture is sampled (`TextureFilterClass`), as the meshes'
/// `W3D_CHUNK_TEXTURE_INFO` last set it: `Load_Texture` sets the shared
/// texture's U and V address modes from `W3DTEXTURE_CLAMP_U` and `_V`,
/// and turns its mip mapping off for `W3DTEXTURE_NO_LOD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureFilter {
    pub clamp_u: bool,
    pub clamp_v: bool,
    /// Mip mapping on (`FILTER_TYPE_DEFAULT`) or off (`FILTER_TYPE_NONE`).
    pub mips: bool,
}

impl Default for TextureFilter {
    fn default() -> Self {
        Self {
            clamp_u: false,
            clamp_v: false,
            mips: true,
        }
    }
}

/// `W3DTEXTURE_NO_LOD`, `_CLAMP_U`, `_CLAMP_V` and `_MIP_LEVELS_MASK`.
const W3DTEXTURE_NO_LOD: u16 = 0x0004;
const W3DTEXTURE_CLAMP_U: u16 = 0x0008;
const W3DTEXTURE_CLAMP_V: u16 = 0x0010;
const W3DTEXTURE_MIP_LEVELS_MASK: u16 = 0x00c0;

/// `MissingTexture::_Init`'s picture: every texel `0x7FFF00FF`
/// (A8R8G8B8), a half-transparent magenta, what retail draws for a texture
/// no file gives. Its 128 by 128 texels are all one colour, so one does.
pub const MISSING_TEXEL: [u8; 4] = [0xFF, 0x00, 0xFF, 0x7F];

fn missing_texture() -> Rgba {
    Rgba {
        width: 1,
        height: 1,
        top_down: true,
        pixels: MISSING_TEXEL.to_vec(),
    }
}

/// The mip levels `Load_Texture` asks a new texture for: 1 without LOD,
/// else `W3DTEXTURE_MIP_LEVELS_*` (None: all of them).
pub fn texture_info_levels(attributes: u16) -> Option<usize> {
    if attributes & W3DTEXTURE_NO_LOD != 0 {
        return Some(1);
    }
    match attributes & W3DTEXTURE_MIP_LEVELS_MASK {
        0x0040 => Some(2),
        0x0080 => Some(3),
        0x00c0 => Some(4),
        _ => None,
    }
}

/// `INIClass::Get_Bool`: the value's first letter, `Y`, `T` or `1` true
/// and `N`, `F` or `0` false, else the default.
fn ini_bool(args: &[u8], key: &str, default: bool) -> bool {
    match ini_value(args, key)
        .and_then(|v| v.first())
        .map(u8::to_ascii_uppercase)
    {
        Some(b'Y' | b'T' | b'1') => true,
        Some(b'N' | b'F' | b'0') => false,
        _ => default,
    }
}

/// `INIClass::Get_Int`: `atoi` of the value, else the default.
fn ini_int(args: &[u8], key: &str, default: i32) -> i32 {
    let Some(v) = ini_value(args, key) else {
        return default;
    };
    let (neg, digits) = match v.first() {
        Some(b'-') => (true, &v[1..]),
        Some(b'+') => (false, &v[1..]),
        _ => (false, v),
    };
    let n = digits
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .fold(0i32, |n, &b| {
            n.wrapping_mul(10).wrapping_add(i32::from(b - b'0'))
        });
    if neg {
        n.wrapping_neg()
    } else {
        n
    }
}

/// `LinearOffsetTextureMapperClass`, a vertex material stage's
/// `W3DVERTMAT_STAGE*_MAPPING_LINEAR_OFFSET` mapper: its coordinates
/// scaled, then moved by an offset that runs on with the sync time
/// (`Calculate_Texture_Matrix`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvScroll {
    /// `UVOffsetDeltaPerMS`: `UPerSec` and `VPerSec` times -0.001 (the
    /// "horrible disgusting legacy" sign).
    pub per_ms: [f32; 2],
    /// `UOffset` and `VOffset`.
    pub start: [f32; 2],
    /// `UScale` and `VScale`.
    pub scale: [f32; 2],
    /// `ClampFix`: clamped to the scale rather than wrapped.
    pub clamp: bool,
}

/// `W3DVERTMAT_STAGE0_MAPPING_LINEAR_OFFSET`, shifted per stage.
const MAPPING_LINEAR_OFFSET: u32 = 4;

impl UvScroll {
    /// The stage's mapper when it is a linear offset one, read from its
    /// arguments as `VertexMaterialClass::Parse_Mapping_Args` reads them
    /// (the `[Args]` section of an `INIClass`).
    pub fn of(attributes: u32, args: &[u8], stage: usize) -> Option<Self> {
        let shift = if stage == 0 { 16 } else { 8 };
        if (attributes >> shift) & 0xff != MAPPING_LINEAR_OFFSET {
            return None;
        }
        let float = |key: &str, default: f32| ini_value(args, key).map_or(default, atof);
        Some(Self {
            per_ms: [
                float("UPerSec", 0.0) * -0.001,
                float("VPerSec", 0.0) * -0.001,
            ],
            start: [float("UOffset", 0.0), float("VOffset", 0.0)],
            scale: [float("UScale", 1.0), float("VScale", 1.0)],
            clamp: ini_value(args, "ClampFix")
                .is_some_and(|v| matches!(v.first(), Some(b'1' | b't' | b'T' | b'y' | b'Y'))),
        })
    }

    /// The texture matrix's scale and offset after `ms` of sync time:
    /// the offset wraps into [0, 1), or with `ClampFix` stays within the
    /// scale either way.
    pub fn at(&self, ms: f64) -> [f32; 4] {
        let offset = [0, 1].map(|i| {
            let o = f64::from(self.start[i]) + f64::from(self.per_ms[i]) * ms;
            if self.clamp {
                let s = f64::from(self.scale[i]).abs();
                o.clamp(-s, s) as f32
            } else {
                (o - o.floor()) as f32
            }
        });
        [self.scale[0], self.scale[1], offset[0], offset[1]]
    }
}

/// `INIClass::Get_String` of a key in mapper arguments: lines of
/// `Key=Value`, keys matched without case.
fn ini_value<'a>(args: &'a [u8], key: &str) -> Option<&'a [u8]> {
    args.split(|&b| b == b'\n' || b == b'\r').find_map(|line| {
        let eq = line.iter().position(|&b| b == b'=')?;
        line[..eq]
            .trim_ascii()
            .eq_ignore_ascii_case(key.as_bytes())
            .then(|| line[eq + 1..].trim_ascii())
    })
}

/// `atof`: the longest leading number, 0 when there is none.
fn atof(v: &[u8]) -> f32 {
    let end = v
        .iter()
        .position(|&b| !(b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')))
        .unwrap_or(v.len());
    (1..=end)
        .rev()
        .find_map(|n| std::str::from_utf8(&v[..n]).ok()?.parse::<f32>().ok())
        .unwrap_or(0.0)
}

/// `W3D_MESH_FLAG_TWO_SIDED`.
const W3D_MESH_FLAG_TWO_SIDED: u32 = 0x0000_2000;

/// `GameFileClass::Set_Name`'s `Data/%s/Art/W3D/` and
/// `Data/%s/Art/Textures/` for the registry language (English).
const LOCALIZED_W3D_DIR: &[u8] = b"Data\\English\\Art\\W3D\\";
const LOCALIZED_TEXTURE_DIR: &[u8] = b"Data\\English\\Art\\Textures\\";

/// Floats per model vertex: position, normal, uv, RGBA diffuse colour,
/// the index of the bone it moves with, the detail stage's uv, the RGB
/// ambient colour and the vertex's [`LIGHT_SOURCES`] bits.
pub const MODEL_VERTEX_FLOATS: usize = 19;

/// A vertex's lighting bits (its last float): its diffuse colour is the
/// vertex material's (`D3DMCS_MATERIAL`, which a house colour mesh's
/// recolouring replaces), its ambient colour is, and it is lit
/// (`D3DRS_LIGHTING`).
pub const LIGHT_SOURCES: [f32; 3] = [1.0, 2.0, 4.0];

/// Which of a material pass's vertex materials' colours are not black
/// (`MeshMatDescClass::Post_Load_Process`'s `diffuse_used`,
/// `ambient_used` and `emissive_used`), over the first vertex's material
/// and every vertex's.
fn colours_used(mesh: &RenderMesh, pass: &MaterialPass) -> (bool, bool, bool) {
    let mut used = (false, false, false);
    let mut add = |m: &VertexMaterial| {
        used.0 |= m.diffuse != [0; 3];
        used.1 |= m.ambient != [0; 3];
        used.2 |= m.emissive != [0; 3];
    };
    let default = VertexMaterial::default();
    let material = |v: usize| {
        pass.vertex_material_for(v)
            .and_then(|i| mesh.vertex_materials.get(i as usize))
            .unwrap_or(&default)
    };
    add(material(0));
    for v in 0..mesh.vertices.len() {
        add(material(v));
    }
    used
}

/// How `Post_Load_Process` sources a pass's vertex colours: with a
/// diffuse colour array (`DCGSource` `COLOR1`), the array scaled by the
/// one material colour in use (diffuse alone, diffuse and ambient,
/// ambient alone, or emissive alone, which turns lighting off when every
/// pass with an array asks for it); otherwise the material's colours.
/// Returns vertex `v`'s diffuse RGBA, ambient RGB and [`LIGHT_SOURCES`]
/// bits.
fn vertex_colours(
    vmat: &VertexMaterial,
    dcg: Option<[u8; 4]>,
    used: (bool, bool, bool),
    unlit: bool,
) -> ([f32; 4], [f32; 3], f32) {
    let unit = |c: [u8; 3]| c.map(|x| f32::from(x) / 255.0);
    let diffuse = unit(vmat.diffuse);
    let ambient = unit(vmat.ambient);
    let emissive = unit(vmat.emissive);
    let [d, a, on] = LIGHT_SOURCES;
    let lit = if unlit { 0.0 } else { on };
    let Some(c) = dcg else {
        let rgba = [diffuse[0], diffuse[1], diffuse[2], vmat.opacity];
        return (rgba, ambient, d + a + lit);
    };
    let colour = unit([c[0], c[1], c[2]]);
    let alpha = f32::from(c[3]) / 255.0;
    let scaled = |by: [f32; 3]| {
        [
            colour[0] * by[0],
            colour[1] * by[1],
            colour[2] * by[2],
            alpha * vmat.opacity,
        ]
    };
    match used {
        // Diffuse alone: the array is the diffuse colour.
        (true, false, false) => (scaled(diffuse), ambient, a + lit),
        // Diffuse and ambient: the array is both.
        (true, true, false) => {
            let s = scaled(diffuse);
            (s, [s[0], s[1], s[2]], lit)
        }
        // Ambient alone: the array is the ambient colour.
        (false, true, false) => {
            let s = scaled(ambient);
            let rgba = [diffuse[0], diffuse[1], diffuse[2], vmat.opacity];
            (rgba, [s[0], s[1], s[2]], d + lit)
        }
        // Emissive alone: the array is the diffuse colour.
        (false, false, true) => (scaled(emissive), ambient, a + lit),
        // Otherwise `Configure_Material` alone: the raw array as the
        // diffuse colour.
        _ => ([colour[0], colour[1], colour[2], alpha], ambient, a + lit),
    }
}

/// A pass's second texture stage as `ShaderClass::Apply` sets D3D's
/// stage 1 up: its texture and the shader's detail colour and alpha
/// functions (`DETAILCOLOR_*`, `DETAILALPHA_*`), applied to what stage 0
/// left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Detail {
    pub texture: u32,
    pub color: u8,
    pub alpha: u8,
}

/// `W3DTankDraw`'s `TreadType`, or no tread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tread {
    #[default]
    None,
    Left,
    Right,
    Middle,
}

impl Tread {
    /// `W3DTankDraw::updateTreadObjects`: a sub-object whose name after
    /// the container's starts `TREADS` (any case), with a linear offset
    /// mapper, is a tread: left or right by the letter after `TREADS`,
    /// else middle.
    pub fn of(mesh_name: &[u8], stage0: Option<StageMapper>) -> Self {
        if mesh_name.len() < 6
            || !mesh_name[..6].eq_ignore_ascii_case(b"TREADS")
            || !matches!(stage0, Some(StageMapper::Linear(_)))
        {
            return Self::None;
        }
        match mesh_name.get(6).map(u8::to_ascii_lowercase) {
            Some(b'l') => Self::Left,
            Some(b'r') => Self::Right,
            _ => Self::Middle,
        }
    }
}

/// One draw call's worth of a model: one texture, blend and house mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// [`MODEL_VERTEX_FLOATS`] per vertex, in its bone's space.
    pub vertices: Vec<f32>,
    pub indices: Vec<u32>,
    pub texture: Option<u32>,
    pub blend: Blend,
    pub house: House,
    pub emissive: [f32; 3],
    pub mapping: Mapping,
    /// `GRADIENT_DISABLE` with texturing: the texture alone (D3D's
    /// `SELECTARG1` of the texture), neither lit nor coloured.
    pub decal: bool,
    /// Of the mesh's first material pass: a pass pushed onto the render
    /// object (the heat vision's) is drawn once per mesh, over these.
    pub first_pass: bool,
    /// The second texture stage, when the shader has detail functions.
    pub detail: Option<Detail>,
    /// `W3D_MESH_FLAG_TWO_SIDED`: `Disable_Backface_Culling`.
    pub two_sided: bool,
    /// Each texture stage's mapper that moves with time.
    pub scroll: [Option<StageMapper>; 2],
    /// The second stage's coordinate source.
    pub detail_mapping: Mapping,
    /// A tank's tread sub-object, whose stage 0 offset a drawable's
    /// [`ModelInstance::treads`] overrides.
    pub tread: Tread,
    /// How the texture and the detail texture are sampled.
    pub filters: [TextureFilter; 2],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub parts: Vec<Part>,
    /// The meshes that cast a volume shadow, kept by the library.
    pub shadow: Vec<crate::shadow::ShadowMesh>,
}

/// A texture decoded with its mip levels (RGBA8, top row first).
#[derive(Debug, Clone, PartialEq)]
pub struct TextureData {
    pub width: u32,
    pub height: u32,
    pub levels: Vec<Vec<u8>>,
}

/// One object drawn with a model this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelInstance {
    pub model: u32,
    /// Where its bones' bone-to-world transforms start in the frame's
    /// palette, one per bone of the model's [`Skeleton`].
    pub bone_base: u32,
    pub house: [f32; 3],
    /// The drawable's effective opacity (`Drawable::getEffectiveOpacity`):
    /// below 1 it is drawn translucent after everything else.
    pub opacity: f32,
    /// `Drawable::getSecondMaterialPassOpacity`: the heat vision pass's
    /// emissive scale, drawn when not zero.
    pub heat: f32,
    /// `STEALTHLOOK_VISIBLE_DETECTED` with a heat pass: only the heat
    /// vision is drawn (`RINFO_OVERRIDE_ADDITIONAL_PASSES_ONLY`).
    pub heat_only: bool,
    /// What `W3DScene` adds to every light's diffuse colour and to the
    /// ambient (`Drawable::getTintColor` plus `getSelectionColor`).
    pub tint: [f32; 3],
    /// A tank draw's `Material_Override::customUVOffset.X` of its left,
    /// right and middle treads: `DX8MeshRendererClass` sets it as the
    /// tread's stage 0 mapper offset and lets no time pass for it. `None`
    /// for a draw that keeps its mappers (no `TreadAnimationRate`).
    pub treads: Option<[f32; 3]>,
    /// A KINDOF_INFANTRY drawable: `RTS3DScene::Customized_Render` lights
    /// it with `m_infantryLight` in place of the global lights.
    pub infantry: bool,
}

/// A model's hierarchy (`HTreeClass`): each pivot's parent, its base
/// transform relative to the parent, and its lowercase name.
#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub parents: Vec<Option<usize>>,
    pub base: Vec<Rows>,
    pub names: Vec<Vec<u8>>,
}

impl Skeleton {
    /// A single root bone, for a mesh without a hierarchy.
    pub fn single() -> Self {
        Self {
            parents: vec![None],
            base: vec![IDENTITY],
            names: vec![b"root".to_vec()],
        }
    }

    pub fn from_hierarchy(tree: &Hierarchy) -> Self {
        let mut s = Self {
            parents: Vec::with_capacity(tree.pivots.len()),
            base: Vec::with_capacity(tree.pivots.len()),
            names: Vec::with_capacity(tree.pivots.len()),
        };
        for (i, pivot) in tree.pivots.iter().enumerate() {
            s.parents.push(pivot.parent.filter(|&p| p < i));
            s.base.push(pivot_rows(pivot.translation, pivot.rotation));
            s.names.push(pivot.name.to_ascii_lowercase());
        }
        if s.parents.is_empty() {
            return Self::single();
        }
        s
    }

    /// Whether `bone` lies below `ancestor` (`doHideShowBoneSubObjs`' walk
    /// up the parents from the bone, which stops at the root).
    pub fn below(&self, bone: usize, ancestor: usize) -> bool {
        let mut b = bone;
        while b != 0 {
            b = self.parents.get(b).copied().flatten().unwrap_or(0);
            if b == ancestor {
                return true;
            }
        }
        false
    }

    pub fn bone_count(&self) -> usize {
        self.parents.len()
    }

    /// The pivot named `name` (any case), as `HTreeClass::Get_Bone_Index`.
    pub fn bone(&self, name: &[u8]) -> Option<usize> {
        self.names.iter().position(|n| n.eq_ignore_ascii_case(name))
    }

    /// `HTreeClass::Base_Update` / `Anim_Update` from `root`, appending each
    /// bone's world transform to `out`: the root pivot takes `root`; every
    /// other its parent's transform times its base transform, then (with
    /// an animation) translated by and rotated by the animation's values at
    /// `frame`, then times its captured control transform, if any.
    pub fn pose(
        &self,
        root: &Rows,
        anim: Option<(&Animation, f32)>,
        captures: &[(usize, Rows)],
        out: &mut Vec<Rows>,
    ) {
        let start = out.len();
        for i in 0..self.bone_count() {
            let mut m = match (i, self.parents[i]) {
                (0, _) => *root,
                (_, Some(p)) => multiply(&out[start + p], &self.base[i]),
                (_, None) => multiply(root, &self.base[i]),
            };
            if i > 0 {
                if let Some((a, frame)) = anim {
                    let (t, q) = a.sample(i, frame);
                    m = multiply(&m, &pivot_rows(t, q));
                }
                for (bone, cap) in captures {
                    if *bone == i {
                        m = multiply(&m, cap);
                    }
                }
            }
            out.push(m);
        }
    }
}

/// `HLodClass::Update_Sub_Object_Transforms`' `Set_Animation_Hidden`: the
/// sub-objects on a bone the animation hides at `frame` are not drawn, so
/// the posed bone (`bones`, from the root) collapses. A captured bone
/// (a turret's) is always shown.
pub fn collapse_hidden_bones(
    anim: &Animation,
    frame: f32,
    captures: &[(usize, Rows)],
    bones: &mut [Rows],
) {
    for (i, rows) in bones.iter_mut().enumerate().skip(1) {
        if !anim.visible(i, frame) && !captures.iter().any(|(b, _)| *b == i) {
            *rows = [[0.0; 4]; 3];
        }
    }
}

/// `hideAllHeadlights`'s test of a sub-object: `strstr(Get_Name(),
/// "HEADLIGHT")` on its full name, case-sensitive.
fn is_headlight(full_name: &[u8]) -> bool {
    full_name.windows(9).any(|w| w == b"HEADLIGHT")
}

/// What a template's draw modules show for a given condition.
#[derive(Debug, Clone, PartialEq)]
struct DrawChoice {
    model_name: Vec<u8>,
    /// Lowercase sub-object names to hide or show.
    hide_show: Vec<(Vec<u8>, bool)>,
    /// Lowercase muzzle flash names of every state that shows this model
    /// (see [`model_muzzle_flashes`]).
    muzzle_flashes: Vec<Vec<u8>>,
    texture_override: Option<Vec<u8>>,
    /// `W3DModelDraw::hideAllHeadlights`: a model draw hides every
    /// sub-object whose name has `HEADLIGHT` in it unless the drawable is
    /// at `NIGHT`. Other draws' render objects keep theirs.
    hide_headlights: bool,
}

/// The lowercase muzzle flash names a render object of `model` hides and
/// shows: those of every condition and transition state of the module
/// that shows the same model. `W3DModelDraw::setModelState` keeps one
/// render object across states with the same model (and turret names), and
/// `hideAllMuzzleFlashes` and `handleClientRecoil` only ever touch the
/// current state's flashes. A flash that one state shows and hides
/// therefore stays as the last of them left it, which is hidden once its
/// recoil is over, in a state that does not name it. ShockWave's Ravage
/// tank (Spec_ChinaTankBattleMaster, NVT80) names `PRIMARY TurretFX` in
/// its plain states, but not in `USING_WEAPON_C` (its Ramjet Shells, which
/// name a `MuzzleFX` the model lacks) or `USER_2`. Keying the flash on the
/// current state alone drew TURRETFX01 as solid there: a cannon flash stuck
/// at the barrel after the ramjet shot.
///
/// A render object created directly in a state that does not name its flash
/// shows it in retail, since nothing has hidden it yet; that case is not
/// modelled.
fn model_muzzle_flashes(draw: &W3DModelDrawModuleData, model: &[u8]) -> Vec<Vec<u8>> {
    let mut names = BTreeSet::new();
    let states = draw
        .condition_states
        .iter()
        .chain(draw.transition_map.values());
    for s in states.filter(|s| s.model_name.eq_ignore_ascii_case(model)) {
        for n in s.weapon_muzzle_flash.iter().filter(|n| !n.is_empty()) {
            names.insert(n.to_ascii_lowercase());
        }
    }
    names.into_iter().collect()
}

/// A model's sub-objects: lowercase full name, mesh name and bone.
type SubObjects = Vec<(Vec<u8>, Vec<u8>, usize)>;

/// A drawable's `m_subObjectVec`: lowercase sub-object names and whether
/// each is hidden, in the order `showSubObject` first named them.
pub type SubObjectOverrides = Vec<(Vec<u8>, bool)>;

/// A template's drawing modules, resolved once.
#[derive(Debug, Clone)]
enum DrawModule {
    /// A model draw, a tank draw's tread fields (`W3DTankDraw`,
    /// `W3DOverlordTankDraw`, `W3DTankTruckDraw`) and a truck draw's tire
    /// effects (`W3DTruckDraw` and its kin, `W3DTankTruckDraw`).
    Model(
        W3DModelDrawModuleData,
        Option<Box<TreadData>>,
        Option<Box<TireData>>,
    ),
    Fixed {
        model: Vec<u8>,
        texture: Option<Vec<u8>>,
    },
}

/// `W3DModelDrawModuleData::findBestInfo`: without the module's ignored
/// conditions, the state with the most of the bits among its condition
/// sets, then the fewest bits not asked for; the first of equals, each
/// state's sets tried last first.
pub fn find_best_info(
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

fn upper(name: &[u8]) -> Vec<u8> {
    name.to_ascii_uppercase()
}

/// A rigid transform's three rows (rotation and translation).
pub type Rows = [[f32; 4]; 3];

pub const IDENTITY: Rows = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

/// `AABoxClass::Transform`: the centre moved, the extents the box's
/// rotated corners reach.
pub fn transform_box(m: &Rows, (c, e): ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
    let center = [0, 1, 2].map(|r| m[r][0] * c[0] + m[r][1] * c[1] + m[r][2] * c[2] + m[r][3]);
    let extent =
        [0, 1, 2].map(|r| m[r][0].abs() * e[0] + m[r][1].abs() * e[1] + m[r][2].abs() * e[2]);
    (center, extent)
}

pub fn multiply(a: &Rows, b: &Rows) -> Rows {
    let mut out = [[0.0; 4]; 3];
    for r in 0..3 {
        for c in 0..4 {
            let mut v = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
            if c == 3 {
                v += a[r][3];
            }
            out[r][c] = v;
        }
    }
    out
}

#[cfg(test)]
fn transform_point(m: &Rows, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3])
}

fn transform_normal(m: &Rows, n: [f32; 3]) -> [f32; 3] {
    let v = [0, 1, 2].map(|r| m[r][0] * n[0] + m[r][1] * n[1] + m[r][2] * n[2]);
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 {
        v.map(|c| c / l)
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// A pivot's translation and quaternion (x, y, z, w) as rows.
fn pivot_rows(t: [f32; 3], q: [f32; 4]) -> Rows {
    let [x, y, z, w] = q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (z * x + y * w),
            t[0],
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (z * z + x * x),
            2.0 * (y * z - x * w),
            t[1],
        ],
        [
            2.0 * (z * x - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (y * y + x * x),
            t[2],
        ],
    ]
}

/// How the shader's blend reaches the screen, or `None` for blends the
/// viewer does not draw.
pub fn blend_of(shader: &Shader) -> Option<Blend> {
    // `W3DSHADER_SRCBLENDFUNC_*` / `W3DSHADER_DESTBLENDFUNC_*`.
    match (shader.src_blend, shader.dest_blend) {
        (1, 0) | (2, 0) => Some(if shader.alpha_test != 0 {
            Blend::AlphaTest
        } else {
            Blend::Opaque
        }),
        (2, 5) => Some(if shader.alpha_test != 0 {
            Blend::AlphaTest
        } else {
            Blend::Alpha
        }),
        (_, 1) => Some(Blend::Additive),
        (1, 3) => Some(Blend::Screen),
        (0, 2) => Some(Blend::Multiply),
        (0, _) | (_, 2) | (_, 3) => None,
        _ => Some(Blend::Opaque),
    }
}

/// `remapAlphaTexture32Bit`'s test: a texture `ZHCA...`.
pub fn is_house_alpha_texture(name: &[u8]) -> bool {
    name.len() >= 4 && name[..4].eq_ignore_ascii_case(b"ZHCA")
}

/// `Recolor_Mesh`'s test: the mesh's own name starts with `HOUSECOLOR`.
pub fn is_house_mesh(mesh_name: &[u8]) -> bool {
    mesh_name.len() >= 10 && mesh_name[..10].eq_ignore_ascii_case(b"HOUSECOLOR")
}

/// Box-filtered mip levels of an RGBA8 picture, down to 1x1.
pub fn mip_levels(width: u32, height: u32, top: Vec<u8>) -> Vec<Vec<u8>> {
    let mut levels = vec![top];
    let (mut w, mut h) = (width as usize, height as usize);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = levels.last().unwrap();
        let mut dst = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        sum += u32::from(src[(sy * w + sx) * 4 + c]);
                    }
                    dst[(y * nw + x) * 4 + c] = (sum / 4) as u8;
                }
            }
        }
        levels.push(dst);
        w = nw;
        h = nh;
    }
    levels
}

/// The models and textures loaded so far, and those the GPU has not had.
pub struct ModelLibrary {
    /// The debris models drawables have been given, lowercased.
    debris_names: Vec<Vec<u8>>,
    /// Upper-case file stems tried.
    files_tried: HashMap<Vec<u8>, bool>,
    hlods: HashMap<Vec<u8>, HLod>,
    trees: HashMap<Vec<u8>, Hierarchy>,
    meshes: HashMap<Vec<u8>, RenderMesh>,
    /// Box render objects by upper-case `Container.Box` name.
    boxes: HashMap<Vec<u8>, RenderBox>,
    /// Particle emitter prototypes by upper-case name, and by id.
    emitter_names: HashMap<Vec<u8>, u32>,
    emitters: Vec<EmitterDef>,
    /// Each model's object-space box (centre, half extents), by model id.
    bounds: Vec<([f32; 3], [f32; 3])>,
    /// Each model's volume shadow geometry, by model id.
    shadows: Vec<Vec<crate::shadow::ShadowMesh>>,
    /// Animations by upper-case `HIERARCHY.ANIMATION` name.
    animation_names: HashMap<Vec<u8>, u32>,
    animations: Vec<Animation>,
    /// By key: model name, hidden meshes and texture override.
    models: HashMap<Vec<u8>, Option<u32>>,
    /// Each model's hierarchy, by model id.
    skeletons: Vec<Skeleton>,
    /// Each model's muzzle flash bones and their meshes' lowercase names:
    /// bones only muzzle flashes hang on, which the draw collapses while a
    /// flash is hidden.
    muzzles: Vec<Vec<(usize, Vec<u8>)>>,
    /// Each model's sub-objects in order: lowercase full name
    /// (`MODEL.MESH`), lowercase mesh name and bone, for
    /// `RenderObjClass::Get_Sub_Object_By_Name`.
    sub_objects: Vec<SubObjects>,
    /// The models that draw a `HEADLIGHT` sub-object
    /// ([`Self::draws_headlights`]).
    headlights: HashSet<u32>,
    textures: HashMap<Vec<u8>, Option<u32>>,
    texture_count: u32,
    /// Each texture's width and height.
    texture_sizes: HashMap<u32, (u32, u32)>,
    /// The textures whose filter a texture info set ([`TextureFilter`]).
    texture_filters: HashMap<u32, TextureFilter>,
    /// Each template's draw modules.
    templates: HashMap<usize, Vec<DrawModule>>,
    pub new_models: Vec<(u32, Model)>,
    pub new_textures: Vec<(u32, TextureData)>,
    /// Templates whose model failed, reported once each.
    failed: HashMap<Vec<u8>, ()>,
    /// The model each (template, module, state) shows.
    /// Keyed by the drawable's upgrade sub-object overrides too
    /// (`m_subObjectVec`, see [`ModelLibrary::state_model_with`]).
    state_models: HashMap<(usize, usize, StateRef, SubObjectOverrides, bool), Shown>,
    /// What the models built so far could not resolve.
    pub unresolved: Unresolved,
    /// Textures are only looked for, not decoded (the model sweep).
    pub check_only: bool,
    /// Each `W3DScienceModelDraw` module's `RequiredScience`, by
    /// (template, module).
    sciences: HashMap<(usize, usize), iron_dunes_data::science::ScienceType>,
    /// Each `W3DSupplyDraw` module's `SupplyBonePrefix`, by (template,
    /// module).
    supply_prefixes: HashMap<(usize, usize), Vec<u8>>,
    /// Each `W3DDependencyModelDraw` module's `AttachToBoneInContainer`
    /// (empty without one), by (template, module).
    dependencies: HashMap<(usize, usize), Vec<u8>>,
}

/// What building the models could not resolve, for the model sweep.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Unresolved {
    /// Upper-case model names with no prototype in any file.
    pub models: BTreeSet<Vec<u8>>,
    /// HLod sub-objects with no mesh prototype: model, sub-object.
    pub sub_objects: BTreeSet<(Vec<u8>, Vec<u8>)>,
    /// Mesh material passes drawn without what they name: the mesh, and
    /// a shader without a blend, or a shader or vertex material id past
    /// the mesh's.
    pub materials: BTreeSet<(Vec<u8>, String)>,
    /// Muzzle flash meshes on a bone that also carries other meshes: model,
    /// mesh. Retail hides and shows the bone's first sub-object; the port
    /// keeps such a flash hidden.
    pub shared_flashes: BTreeSet<(Vec<u8>, Vec<u8>)>,
}

/// Which of a draw module's states a drawable is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateRef {
    /// A tree or prop draw's one model.
    Fixed,
    /// An index into the module's condition states.
    State(usize),
    /// A transition state, by its signature.
    Transition(u64),
    /// A debris draw's model, an index into the library's debris names
    /// (`W3DDebrisDraw::setModelName`, per drawable).
    Debris(u32),
}

/// What a draw module's state shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// No model (`None`).
    Nothing,
    Model(u32),
    /// A particle emitter prototype (`ParticleEmitterClass`).
    Emitter(u32),
    /// A model that does not load.
    Failed,
}

impl Default for ModelLibrary {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelLibrary {
    pub fn new() -> Self {
        Self {
            files_tried: HashMap::new(),
            hlods: HashMap::new(),
            trees: HashMap::new(),
            meshes: HashMap::new(),
            boxes: HashMap::new(),
            emitter_names: HashMap::new(),
            emitters: Vec::new(),
            bounds: Vec::new(),
            shadows: Vec::new(),
            animation_names: HashMap::new(),
            animations: Vec::new(),
            models: HashMap::new(),
            skeletons: Vec::new(),
            muzzles: Vec::new(),
            sub_objects: Vec::new(),
            headlights: HashSet::new(),
            textures: HashMap::new(),
            texture_count: 0,
            texture_sizes: HashMap::new(),
            texture_filters: HashMap::new(),
            templates: HashMap::new(),
            new_models: Vec::new(),
            new_textures: Vec::new(),
            failed: HashMap::new(),
            state_models: HashMap::new(),
            unresolved: Unresolved::default(),
            check_only: false,
            sciences: HashMap::new(),
            supply_prefixes: HashMap::new(),
            dependencies: HashMap::new(),
            debris_names: Vec::new(),
        }
    }

    /// `Load_3D_Assets` of `<stem>.w3d`, once, where `GameFileClass::
    /// Set_Name` finds it: the language's `Data\<Language>\Art\W3D\`
    /// first (localized models, such as the combat bike's terrorist
    /// rider), then `Art\W3D\`.
    fn load_file(&mut self, fs: &mut FileSystem, stem: &[u8]) {
        let key = upper(stem);
        if self.files_tried.contains_key(&key) {
            return;
        }
        let mut bytes = Vec::new();
        let found = [LOCALIZED_W3D_DIR, &b"Art\\W3D\\"[..]].iter().any(|dir| {
            let mut path = dir.to_vec();
            path.extend_from_slice(stem);
            path.extend_from_slice(b".w3d");
            bytes.clear();
            matches!(fs.copy(&path, &mut bytes), Ok(Some(_)))
        });
        self.files_tried.insert(key, found);
        if !found {
            return;
        }
        for anim in read_animations(&bytes) {
            let name = upper(&anim.full_name());
            if !self.animation_names.contains_key(&name) {
                self.animation_names
                    .insert(name, self.animations.len() as u32);
                self.animations.push(anim);
            }
        }
        let file = read_model_file(&bytes);
        for h in file.hierarchies {
            self.trees.entry(upper(&h.name)).or_insert(h);
        }
        for h in file.hlods {
            self.hlods.entry(upper(&h.name)).or_insert(h);
        }
        for m in file.meshes {
            self.meshes.entry(upper(&m.name)).or_insert(m);
        }
        for b in file.boxes {
            self.boxes.entry(upper(&b.name)).or_insert(b);
        }
        for e in file.emitters {
            let id = self.emitters.len() as u32;
            if let std::collections::hash_map::Entry::Vacant(v) =
                self.emitter_names.entry(upper(&e.name))
            {
                v.insert(id);
                self.emitters.push(e);
            }
        }
    }

    /// The texture names looked up that no file has.
    pub fn missing_textures(&self) -> BTreeSet<Vec<u8>> {
        self.textures
            .iter()
            .filter(|(_, id)| id.is_none())
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// A particle emitter prototype by its id.
    pub fn emitter(&self, id: u32) -> &EmitterDef {
        &self.emitters[id as usize]
    }

    /// A texture by the name a mesh or tree gives it: `Art\Textures\`, the
    /// `.dds` of the name tried before the name itself, as the texture
    /// loader does.
    pub fn texture(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<u32> {
        self.texture_with_levels(fs, name, None)
    }

    /// A texture's sampling, as the texture infos loaded so far left it.
    pub fn filter(&self, id: u32) -> TextureFilter {
        self.texture_filters.get(&id).copied().unwrap_or_default()
    }

    /// `Load_Texture` of a texture with a `W3dTextureInfoStruct`: the
    /// asset manager's `Get_Texture` with its mip count (which only a
    /// texture not loaded yet takes), then the filter's address modes and,
    /// without LOD, no mip mapping. `W3DTEXTURE_TYPE_BUMPMAP`'s format is
    /// not made: only `BumpEnvTextureMapperClass` reads it.
    fn apply_texture_info(&mut self, fs: &mut FileSystem, name: &[u8], attributes: u16) {
        if let Some(id) = self.texture_with_levels(fs, name, texture_info_levels(attributes)) {
            self.set_texture_filter(id, attributes);
        }
    }

    /// The filter part of `Load_Texture` on a loaded texture.
    fn set_texture_filter(&mut self, id: u32, attributes: u16) {
        let filter = self.texture_filters.entry(id).or_default();
        if attributes & W3DTEXTURE_NO_LOD != 0 {
            filter.mips = false;
        }
        filter.clamp_u = attributes & W3DTEXTURE_CLAMP_U != 0;
        filter.clamp_v = attributes & W3DTEXTURE_CLAMP_V != 0;
    }

    /// [`Self::texture`], a new texture keeping at most `levels` mip
    /// levels.
    fn texture_with_levels(
        &mut self,
        fs: &mut FileSystem,
        name: &[u8],
        levels: Option<usize>,
    ) -> Option<u32> {
        let file = name
            .rsplit(|&b| b == b'\\' || b == b'/')
            .next()
            .unwrap_or(name);
        let key = upper(file);
        if let Some(id) = self.textures.get(&key) {
            return *id;
        }
        let stem = match file.iter().rposition(|&b| b == b'.') {
            Some(dot) => &file[..dot],
            None => file,
        };
        // Each name `GameFileClass::Set_Name` tries the language's
        // `Data\<Language>\Art\Textures\` for first, then
        // `Art\Textures\`.
        let mut candidates = Vec::new();
        for ext in [&b".dds"[..], b".tga"] {
            for dir in [LOCALIZED_TEXTURE_DIR, &b"Art\\Textures\\"[..]] {
                let mut p = dir.to_vec();
                p.extend_from_slice(stem);
                p.extend_from_slice(ext);
                candidates.push(p);
            }
        }
        if self.check_only {
            // The sweep only asks whether a file is there.
            let found = candidates
                .iter()
                .any(|p| matches!(fs.resolve(p), Ok(Some(_))));
            let id = found.then(|| {
                self.texture_count += 1;
                self.texture_count - 1
            });
            self.textures.insert(key, id);
            return id;
        }
        let mut decoded: Option<Rgba> = None;
        let mut undecoded = Vec::new();
        for path in &candidates {
            let mut bytes = Vec::new();
            if matches!(fs.copy(path, &mut bytes), Ok(Some(_))) {
                match texture::decode(&bytes) {
                    Ok(image) => {
                        decoded = Some(image.into_top_down());
                        break;
                    }
                    Err(e) => undecoded.push(format!("{} ({e})", String::from_utf8_lossy(path))),
                }
            }
        }
        if decoded.is_none() {
            if undecoded.is_empty() {
                // `Begin_Load` finds no file, so the load task applies
                // `MissingTexture` (`Apply_Missing_Texture`).
                eprintln!("texture: {} has no file", String::from_utf8_lossy(file));
                decoded = Some(missing_texture());
            } else {
                // A file this decoder cannot read: drawn untextured.
                eprintln!("texture: {} did not decode", undecoded.join(", "));
            }
        }
        let id = decoded.map(|image| {
            let id = self.texture_count;
            self.texture_count += 1;
            let (w, h) = (image.width as u32, image.height as u32);
            self.texture_sizes.insert(id, (w, h));
            self.new_textures.push((
                id,
                TextureData {
                    width: w,
                    height: h,
                    levels: {
                        let mut all = mip_levels(w, h, image.pixels);
                        all.truncate(levels.unwrap_or(usize::MAX).max(1));
                        all
                    },
                },
            ));
            id
        });
        self.textures.insert(key, id);
        id
    }

    /// A loaded texture's width over its height.
    pub fn texture_aspect(&self, id: u32) -> Option<f32> {
        self.texture_sizes
            .get(&id)
            .filter(|(_, h)| *h > 0)
            .map(|&(w, h)| w as f32 / h as f32)
    }

    fn draw_modules(
        &mut self,
        ctx_things: &iron_dunes_data::thing::ThingFactory,
        template: usize,
    ) -> &[DrawModule] {
        let sciences = &mut self.sciences;
        let supply_prefixes = &mut self.supply_prefixes;
        let dependencies = &mut self.dependencies;
        self.templates.entry(template).or_insert_with(|| {
            let t = &ctx_things.templates[template];
            let mut out = Vec::new();
            for nugget in &t.draw_modules {
                let data = &ctx_things.module_data[nugget.data].data;
                // A dependency draw draws only when its container's draw
                // clears it (`W3DDependencyModelDraw::doDrawModule`).
                if let ModuleData::W3DDependencyModelDraw(d) = data {
                    dependencies.insert(
                        (template, out.len()),
                        d.attach_to_drawable_bone_in_container.clone(),
                    );
                }
                if let ModuleData::W3DScienceModelDraw(d) = data {
                    sciences.insert((template, out.len()), d.required_science);
                }
                if let ModuleData::W3DSupplyDraw(d) = data {
                    supply_prefixes.insert((template, out.len()), d.supply_bone_prefix.clone());
                }
                match data {
                    ModuleData::W3DTreeDraw(d) => out.push(DrawModule::Fixed {
                        model: d.model_name.clone(),
                        texture: (!d.texture_name.is_empty()).then(|| d.texture_name.clone()),
                    }),
                    ModuleData::W3DPropDraw(d) => out.push(DrawModule::Fixed {
                        model: d.model_name.clone(),
                        texture: None,
                    }),
                    // Its model is the drawable's, from the object
                    // creation list (`StateRef::Debris`).
                    _ if nugget.name == b"W3DDebrisDraw" => out.push(DrawModule::Fixed {
                        model: Vec::new(),
                        texture: None,
                    }),
                    other => {
                        if let Some(d) = iron_dunes_logic::art::model_draw_data(other) {
                            let tread = match other {
                                ModuleData::W3DTankDraw(t) => Some(Box::new(t.tread.clone())),
                                ModuleData::W3DTankTruckDraw(t) => Some(Box::new(t.tread.clone())),
                                _ => None,
                            };
                            let tires = match other {
                                ModuleData::W3DTruckDraw(t) => Some(Box::new(t.tires.clone())),
                                ModuleData::W3DTankTruckDraw(t) => Some(Box::new(t.tires.clone())),
                                _ => None,
                            };
                            out.push(DrawModule::Model(d.clone(), tread, tires));
                        }
                    }
                }
            }
            out
        })
    }

    /// The science a `W3DScienceModelDraw` module needs the local player
    /// to have; `None` for any other module.
    pub fn required_science(
        &self,
        template: usize,
        module: usize,
    ) -> Option<iron_dunes_data::science::ScienceType> {
        self.sciences.get(&(template, module)).copied()
    }

    /// A `W3DDependencyModelDraw` module's `AttachToBoneInContainer`
    /// (empty when it names none); `None` for any other module.
    pub fn dependency_bone(&self, template: usize, module: usize) -> Option<&[u8]> {
        self.dependencies
            .get(&(template, module))
            .map(Vec::as_slice)
    }

    /// A `W3DSupplyDraw` module's `SupplyBonePrefix`; `None` for any other
    /// module.
    pub fn supply_bone_prefix(&self, template: usize, module: usize) -> Option<&[u8]> {
        self.supply_prefixes
            .get(&(template, module))
            .map(Vec::as_slice)
    }

    /// How many draw modules a template shows.
    pub fn module_count(
        &mut self,
        things: &iron_dunes_data::thing::ThingFactory,
        template: usize,
    ) -> usize {
        self.draw_modules(things, template).len()
    }

    /// A `W3DModelDraw`-like module's data; `None` for a tree or prop.
    pub fn module_data(&self, template: usize, module: usize) -> Option<&W3DModelDrawModuleData> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(d, _, _) => Some(d),
            DrawModule::Fixed { .. } => None,
        }
    }

    /// A truck draw's tire fields: the dust and sprays it kicks up.
    pub fn tire_data(&self, template: usize, module: usize) -> Option<&TireData> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(_, _, t) => t.as_deref(),
            DrawModule::Fixed { .. } => None,
        }
    }

    /// A tank draw's tread fields: the debris its treads kick up.
    /// A tank draw's tread fields and whether it is a `W3DTankDraw`, whose
    /// treads also scroll as it pivots (a `W3DTankTruckDraw` has tires too,
    /// and its pivot scrolling is commented out).
    pub fn tread_draw(&self, template: usize, module: usize) -> Option<(&TreadData, bool)> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(_, t, tires) => t.as_deref().map(|t| (t, tires.is_none())),
            DrawModule::Fixed { .. } => None,
        }
    }

    pub fn tread_data(&self, template: usize, module: usize) -> Option<&TreadData> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(_, t, _) => t.as_deref(),
            DrawModule::Fixed { .. } => None,
        }
    }

    /// The state that shows debris model `name` (lowercased, interned).
    pub fn debris_state(&mut self, name: &[u8]) -> StateRef {
        let name = name.to_ascii_lowercase();
        let i = match self.debris_names.iter().position(|n| *n == name) {
            Some(i) => i,
            None => {
                self.debris_names.push(name);
                self.debris_names.len() - 1
            }
        };
        StateRef::Debris(i as u32)
    }

    /// The state `findBestInfo` picks for the module under `condition`.
    pub fn best_state(&self, template: usize, module: usize, condition: u128) -> Option<StateRef> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(d, _, _) => {
                let info = find_best_info(d, condition)?;
                let index = d
                    .condition_states
                    .iter()
                    .position(|s| std::ptr::eq(s, info))?;
                Some(StateRef::State(index))
            }
            DrawModule::Fixed { .. } => Some(StateRef::Fixed),
        }
    }

    /// A module's condition or transition state.
    pub fn state_info(
        &self,
        template: usize,
        module: usize,
        state: StateRef,
    ) -> Option<&ModelConditionInfo> {
        let d = self.module_data(template, module)?;
        match state {
            StateRef::Fixed | StateRef::Debris(_) => None,
            StateRef::State(i) => d.condition_states.get(i),
            StateRef::Transition(sig) => d.transition_map.get(&sig),
        }
    }

    /// The model a module's state shows, loaded as needed.
    pub fn state_model(
        &mut self,
        fs: &mut FileSystem,
        things: &iron_dunes_data::thing::ThingFactory,
        template: usize,
        module: usize,
        state: StateRef,
    ) -> Shown {
        self.state_model_with(fs, things, template, module, state, &[], false)
    }

    /// [`Self::state_model`] for a drawable whose `m_subObjectVec` holds
    /// `overrides` (lowercase sub-object names and whether each is hidden,
    /// as `SubObjectsUpgrade` sets them with `showSubObject`):
    /// `doHideShowSubObjs` hides and shows the state's sub-objects, then
    /// `updateSubObjects` applies the overrides over them. A model draw's
    /// headlights show only at `night` (`hideAllHeadlights`, which
    /// `setModelState` runs after them).
    #[allow(clippy::too_many_arguments)]
    pub fn state_model_with(
        &mut self,
        fs: &mut FileSystem,
        things: &iron_dunes_data::thing::ThingFactory,
        template: usize,
        module: usize,
        state: StateRef,
        overrides: &[(Vec<u8>, bool)],
        night: bool,
    ) -> Shown {
        let key = (template, module, state, overrides.to_vec(), night);
        if let Some(shown) = self.state_models.get(&key) {
            return *shown;
        }
        self.draw_modules(things, template);
        let choice = match self.templates[&template].get(module) {
            Some(DrawModule::Model(d, _, _)) => {
                let info = match state {
                    StateRef::State(i) => d.condition_states.get(i),
                    StateRef::Transition(sig) => d.transition_map.get(&sig),
                    StateRef::Fixed | StateRef::Debris(_) => None,
                };
                info.filter(|s| {
                    !s.model_name.is_empty() && !s.model_name.eq_ignore_ascii_case(b"none")
                })
                .map(|s| DrawChoice {
                    model_name: s.model_name.clone(),
                    hide_show: s
                        .hide_show
                        .iter()
                        .map(|h| (h.name.to_ascii_lowercase(), h.hide))
                        .chain(overrides.iter().cloned())
                        .collect(),
                    muzzle_flashes: model_muzzle_flashes(d, &s.model_name),
                    texture_override: None,
                    hide_headlights: !night,
                })
            }
            Some(DrawModule::Fixed { .. }) if matches!(state, StateRef::Debris(_)) => {
                let StateRef::Debris(i) = state else {
                    unreachable!()
                };
                self.debris_names.get(i as usize).map(|name| DrawChoice {
                    model_name: name.clone(),
                    hide_show: Vec::new(),
                    muzzle_flashes: Vec::new(),
                    texture_override: None,
                    hide_headlights: false,
                })
            }
            Some(DrawModule::Fixed { model, texture }) => {
                (!model.is_empty() && !model.eq_ignore_ascii_case(b"none")).then(|| DrawChoice {
                    model_name: model.to_ascii_lowercase(),
                    hide_show: Vec::new(),
                    muzzle_flashes: Vec::new(),
                    texture_override: texture.clone(),
                    hide_headlights: false,
                })
            }
            None => None,
        };
        let shown = match choice {
            None => Shown::Nothing,
            Some(choice) => match self.model(fs, &choice) {
                Some(id) => Shown::Model(id),
                None if self.emitter_names.contains_key(&upper(&choice.model_name)) => {
                    Shown::Emitter(self.emitter_names[&upper(&choice.model_name)])
                }
                None => {
                    self.unresolved.models.insert(upper(&choice.model_name));
                    let name = things.templates[template].name.clone();
                    if self.failed.insert(name.clone(), ()).is_none() {
                        eprintln!(
                            "model: {} ({}) did not load; nothing is drawn for it",
                            String::from_utf8_lossy(&name),
                            String::from_utf8_lossy(&choice.model_name)
                        );
                    }
                    Shown::Failed
                }
            },
        };
        self.state_models.insert(key, shown);
        shown
    }

    /// The model's object-space box (`Get_Obj_Space_Bounding_Box`):
    /// centre and half extents.
    pub fn shadow(&self, model: u32) -> &[crate::shadow::ShadowMesh] {
        self.shadows.get(model as usize).map_or(&[], Vec::as_slice)
    }

    /// The model draws a sub-object `hideAllHeadlights` would hide by day.
    pub fn draws_headlights(&self, model: u32) -> bool {
        self.headlights.contains(&model)
    }

    pub fn bounds(&self, model: u32) -> ([f32; 3], [f32; 3]) {
        self.bounds
            .get(model as usize)
            .copied()
            .unwrap_or(([0.0; 3], [0.0; 3]))
    }

    /// `HLodClass::Get_Obj_Space_Bounding_Box` of a loaded model in its
    /// base pose: its top level's oriented `BOUNDINGBOX` box if it has one
    /// (the last found from the end), else
    /// `Update_Obj_Space_Bounding_Volumes`' union of every level's and
    /// aggregate's sub-object box, each moved by its bone. A bare mesh is
    /// its own header box.
    fn object_box(&self, name: &[u8], skeleton: &Skeleton) -> ([f32; 3], [f32; 3]) {
        let key = upper(name);
        let mesh_box = |m: &RenderMesh| {
            (
                [0, 1, 2].map(|i| (m.max[i] + m.min[i]) * 0.5),
                [0, 1, 2].map(|i| (m.max[i] - m.min[i]) * 0.5),
            )
        };
        let Some(hlod) = self.hlods.get(&key) else {
            return self.meshes.get(&key).map_or(([0.0; 3], [1.0; 3]), mesh_box);
        };
        let mut bones = Vec::new();
        skeleton.pose(&IDENTITY, None, &[], &mut bones);
        let bone = |b: u32| bones[(b as usize).min(bones.len() - 1)];
        let sub_box = |sub: &iron_dunes_formats::w3d::SubObject| {
            let k = upper(&sub.name);
            let b = if let Some(m) = self.meshes.get(&k) {
                mesh_box(m)
            } else {
                let b = self.boxes.get(&k)?;
                (b.center, b.extent)
            };
            Some(transform_box(&bone(sub.bone_index), b))
        };
        if let Some(top) = hlod.lods.last() {
            let bounding = top.iter().rev().find(|sub| {
                self.boxes.get(&upper(&sub.name)).is_some_and(|b| {
                    // The name after its first period.
                    let own = match sub.name.iter().position(|&c| c == b'.') {
                        Some(dot) => &sub.name[dot + 1..],
                        None => &sub.name[..],
                    };
                    b.is_oriented() && own.eq_ignore_ascii_case(b"BOUNDINGBOX")
                })
            });
            if let Some(b) = bounding.and_then(sub_box) {
                return b;
            }
        }
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let mut any = false;
        for sub in hlod.lods.iter().flatten().chain(&hlod.aggregates) {
            if let Some((c, e)) = sub_box(sub) {
                any = true;
                for i in 0..3 {
                    lo[i] = lo[i].min(c[i] - e[i]);
                    hi[i] = hi[i].max(c[i] + e[i]);
                }
            }
        }
        if !any {
            return ([0.0; 3], [0.0; 3]);
        }
        (
            [0, 1, 2].map(|i| (hi[i] + lo[i]) * 0.5),
            [0, 1, 2].map(|i| (hi[i] - lo[i]) * 0.5),
        )
    }

    /// A model's hierarchy.
    pub fn skeleton(&self, model: u32) -> &Skeleton {
        &self.skeletons[model as usize]
    }

    /// The model's muzzle flash bones, with their meshes' names.
    pub fn muzzles(&self, model: u32) -> &[(usize, Vec<u8>)] {
        self.muzzles.get(model as usize).map_or(&[], Vec::as_slice)
    }

    /// `RenderObjClass::Get_Sub_Object_By_Name`'s bone: the first
    /// sub-object whose full name, else whose name after the period,
    /// matches `name` in any case.
    pub(crate) fn sub_object_bone(&self, model: u32, name: &[u8]) -> Option<usize> {
        let subs = self.sub_objects.get(model as usize)?;
        subs.iter()
            .find(|(full, _, _)| full.eq_ignore_ascii_case(name))
            .or_else(|| {
                subs.iter()
                    .find(|(_, own, _)| own.eq_ignore_ascii_case(name))
            })
            .map(|&(_, _, bone)| bone)
    }

    /// Every sub-object name of the HLod `model_name` in
    /// `HLodClass::Get_Sub_Object` order: each level of detail from the
    /// lowest, then the aggregates (`RenderObjClass::Get_Sub_Object_By_Name`
    /// searches them all). Lowercase full names (`MODEL.MESH`). Empty if
    /// the model is no HLod or not loaded.
    pub(crate) fn hlod_sub_object_names(&self, model_name: &[u8]) -> Vec<Vec<u8>> {
        self.hlods
            .get(&upper(model_name))
            .map_or_else(Vec::new, |h| {
                h.lods
                    .iter()
                    .flatten()
                    .chain(h.aggregates.iter())
                    .map(|s| s.name.to_ascii_lowercase())
                    .collect()
            })
    }

    /// The bone a weapon bone name (`WeaponFireFXBone`, `WeaponMuzzleFlash`
    /// and the like) gives `barrel` (from 1), as `validateWeaponBarrelInfo`
    /// looks it up among the state's pristine bones: `<name>NN`, else the
    /// plain name. `doSingleBoneName` caches the name's plain and numbered
    /// (`01` on, up to the first missing) hierarchy bones, or, when the
    /// model has none of those, its plain and numbered sub-objects by name
    /// (at the sub-object's bone). Bone 0 counts as none (`findSingleBone`,
    /// `m_muzzleFlashBone != 0`).
    pub fn weapon_bone(&self, model: u32, name: &[u8], barrel: usize) -> Option<usize> {
        let skeleton = self.skeleton(model);
        let numbered = |i: usize| {
            let mut n = name.to_vec();
            n.extend_from_slice(format!("{i:02}").as_bytes());
            n
        };
        let as_bone = |n: &[u8]| skeleton.bone(n).filter(|&b| b != 0);
        let as_sub = |n: &[u8]| self.sub_object_bone(model, n).filter(|&b| b != 0);
        let find: &dyn Fn(&[u8]) -> Option<usize> =
            if as_bone(name).is_some() || as_bone(&numbered(1)).is_some() {
                &as_bone
            } else {
                &as_sub
            };
        // The numbered names are cached from 01 up to the first missing.
        let mut cached = None;
        for i in 1..=barrel.min(99) {
            cached = find(&numbered(i));
            if cached.is_none() {
                break;
            }
        }
        cached.or_else(|| find(name))
    }

    /// `W3DAssetManager::Get_HAnim`: the animation `HIERARCHY.ANIMATION`,
    /// loaded from `Art\W3D\<ANIMATION>.w3d` if not yet known.
    pub fn animation(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<u32> {
        let key = upper(name);
        if let Some(&id) = self.animation_names.get(&key) {
            return Some(id);
        }
        let stem = match name.iter().position(|&b| b == b'.') {
            Some(dot) => name[dot + 1..].to_vec(),
            None => name.to_vec(),
        };
        self.load_file(fs, &stem);
        let found = self.animation_names.get(&key).copied();
        if found.is_none() && self.failed.insert(key, ()).is_none() {
            eprintln!("animation: {} did not load", String::from_utf8_lossy(name));
        }
        found
    }

    /// A model loaded by its name alone, as `WW3DAssetManager::
    /// Create_Render_Obj` makes one (`W3DWaypointBuffer`'s `SCMNode`).
    pub fn named_model(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<u32> {
        self.model(
            fs,
            &DrawChoice {
                model_name: name.to_ascii_lowercase(),
                hide_show: Vec::new(),
                muzzle_flashes: Vec::new(),
                texture_override: None,
                hide_headlights: false,
            },
        )
    }

    pub fn anim(&self, id: u32) -> &Animation {
        &self.animations[id as usize]
    }

    /// `Create_Render_Obj` of `name`: whether it makes an HLod (rather
    /// than a mesh or a box), or `None` when it makes nothing.
    pub(crate) fn render_object_is_hlod(
        &mut self,
        fs: &mut FileSystem,
        name: &[u8],
    ) -> Option<bool> {
        let key = upper(name);
        let known = |l: &Self| {
            l.hlods.contains_key(&key) || l.meshes.contains_key(&key) || l.boxes.contains_key(&key)
        };
        if !known(self) {
            let stem = name.split(|&b| b == b'.').next().unwrap_or(name);
            self.load_file(fs, stem);
        }
        if self.hlods.contains_key(&key) {
            Some(true)
        } else {
            known(self).then_some(false)
        }
    }

    /// A test animation of `frames` frames at `frame_rate`; its id.
    #[cfg(test)]
    pub(crate) fn add_test_animation(&mut self, frames: u32, frame_rate: f32) -> u32 {
        self.animations.push(Animation {
            name: Vec::new(),
            hierarchy_name: Vec::new(),
            num_frames: frames,
            frame_rate,
            raw: true,
            pivots: Vec::new(),
        });
        self.animations.len() as u32 - 1
    }

    fn model(&mut self, fs: &mut FileSystem, choice: &DrawChoice) -> Option<u32> {
        let mut key = upper(&choice.model_name);
        for (name, hide) in &choice.hide_show {
            key.push(if *hide { b'-' } else { b'+' });
            key.extend_from_slice(name);
        }
        for name in &choice.muzzle_flashes {
            key.push(b'~');
            key.extend_from_slice(name);
        }
        if choice.hide_headlights {
            key.extend_from_slice(b"!H");
        }
        if let Some(t) = &choice.texture_override {
            key.push(b'#');
            key.extend_from_slice(&upper(t));
        }
        if let Some(id) = self.models.get(&key) {
            return *id;
        }
        let built = self.build(fs, choice);
        let id = built.map(|(mut model, skeleton, muzzles, subs, headlights)| {
            let id = self.skeletons.len() as u32;
            let bounds = self.object_box(&choice.model_name, &skeleton);
            self.bounds.push(bounds);
            self.shadows.resize_with(id as usize, Vec::new);
            self.shadows.push(std::mem::take(&mut model.shadow));
            self.skeletons.push(skeleton);
            self.muzzles.resize_with(id as usize, Vec::new);
            self.muzzles.push(muzzles);
            self.sub_objects.resize_with(id as usize, Vec::new);
            self.sub_objects.push(subs);
            if headlights {
                self.headlights.insert(id);
            }
            self.new_models.push((id, model));
            id
        });
        self.models.insert(key, id);
        id
    }

    /// The model's hierarchy and its meshes, each with its sub-object bone,
    /// or `None` without a prototype of that name
    /// (`W3DAssetManager::Create_Render_Obj`: `Find_Prototype` among
    /// everything loaded so far, from any file, else `Load_3D_Assets` of
    /// the name up to its first period plus `.w3d` and a second look).
    #[allow(clippy::type_complexity)]
    fn model_meshes(
        &mut self,
        fs: &mut FileSystem,
        name: &[u8],
    ) -> Option<(Skeleton, Vec<(Vec<u8>, usize)>, Vec<(Vec<u8>, usize)>)> {
        let key = upper(name);
        let known = |l: &Self| {
            l.hlods.contains_key(&key)
                || l.meshes.contains_key(&key)
                || l.boxes.contains_key(&key)
                || l.emitter_names.contains_key(&key)
        };
        if !known(self) {
            let stem = name.split(|&b| b == b'.').next().unwrap_or(name);
            self.load_file(fs, stem);
        }
        let Some(hlod) = self.hlods.get(&key).cloned() else {
            if self.meshes.contains_key(&key) {
                return Some((Skeleton::single(), vec![(key, 0)], Vec::new()));
            }
            // A box prototype draws nothing here.
            return self
                .boxes
                .contains_key(&key)
                .then(|| (Skeleton::single(), Vec::new(), Vec::new()));
        };
        let skeleton = if hlod.hierarchy_name.is_empty() {
            Skeleton::single()
        } else {
            let tree_key = upper(&hlod.hierarchy_name);
            if !self.trees.contains_key(&tree_key) {
                let stem = hlod.hierarchy_name.clone();
                self.load_file(fs, &stem);
            }
            self.trees
                .get(&tree_key)
                .map_or_else(Skeleton::single, Skeleton::from_hierarchy)
        };
        // The top level of detail is the last array.
        let mut subs = hlod.lods.last().cloned().unwrap_or_default();
        subs.extend(hlod.aggregates.iter().cloned());
        let mut out = Vec::new();
        // Every sub-object, boxes too, by name, with its bone: what a
        // HideSubObject finds (`Get_Sub_Object_By_Name`).
        let mut named = Vec::new();
        for sub in subs {
            let mesh_key = upper(&sub.name);
            named.push((
                mesh_key.to_ascii_lowercase(),
                (sub.bone_index as usize).min(skeleton.bone_count() - 1),
            ));
            if !self.meshes.contains_key(&mesh_key) {
                let stem = sub
                    .name
                    .split(|&b| b == b'.')
                    .next()
                    .unwrap_or(&sub.name)
                    .to_vec();
                self.load_file(fs, &stem);
            }
            if !self.meshes.contains_key(&mesh_key) {
                // A box (a collision or pick box) is not drawn.
                if !self.boxes.contains_key(&mesh_key) {
                    self.unresolved.sub_objects.insert((key.clone(), mesh_key));
                }
                continue;
            }
            let bone = (sub.bone_index as usize).min(skeleton.bone_count() - 1);
            out.push((mesh_key, bone));
        }
        Some((skeleton, out, named))
    }

    #[allow(clippy::type_complexity)]
    fn build(
        &mut self,
        fs: &mut FileSystem,
        choice: &DrawChoice,
    ) -> Option<(Model, Skeleton, Vec<(usize, Vec<u8>)>, SubObjects, bool)> {
        let (skeleton, meshes, named_subs) = self.model_meshes(fs, &choice.model_name)?;
        // `doHideShowSubObjs`: each HideSubObject or ShowSubObject (and
        // each upgrade's, `updateSubObjects`) sets the named sub-object and,
        // through `doHideShowBoneSubObjs`, every sub-object on a bone below
        // that sub-object's bone. ShockWave's quad tank hides the TURRET of
        // its hull model this way, and with it the hull's barrels and their
        // flashes, which its turret module draws instead.
        let entries: Vec<(&Vec<u8>, bool, Option<usize>)> = choice
            .hide_show
            .iter()
            .map(|(name, hide)| {
                let bone = named_subs
                    .iter()
                    .find(|(full, _)| {
                        full == name
                            || full
                                .rsplit(|&b| b == b'.')
                                .next()
                                .is_some_and(|own| own == &name[..])
                    })
                    .map(|&(_, bone)| bone);
                (name, *hide, bone)
            })
            .collect();
        let mut subs = Vec::with_capacity(meshes.len());
        let mut model = Model::default();
        // `hideAllMuzzleFlashes` hides them; a fire shows its barrel's
        // (`handleClientRecoil`). They are baked on their bones, and the
        // draw collapses a bone whose flash is hidden.
        let mut shown = Vec::new();
        let mut solid_bones = HashSet::new();
        for (mesh_key, bone) in meshes {
            let mesh = self.meshes.get(&mesh_key)?.clone();
            let own = mesh.mesh_name.to_ascii_lowercase();
            let full = mesh.name.to_ascii_lowercase();
            subs.push((full.clone(), own.clone(), bone));
            let named = |n: &Vec<u8>| *n == own || *n == full;
            // `setMuzzleFlashHidden` hides the sub-object on the flash's bone
            // (`Get_Sub_Object_On_Bone(0, m_muzzleFlashBone)`), whatever the
            // mesh is called; the bone is the flash name, numbered or plain.
            let bone_name = skeleton.names.get(bone).map_or(&[][..], Vec::as_slice);
            let muzzle = choice
                .muzzle_flashes
                .iter()
                .any(|m| own.starts_with(m) || bone_name.starts_with(m))
                || own.windows(6).any(|w| w == b"muzzle");
            // Neither a flash's own hidden flag nor a state's HideSubObject
            // keeps a fire from showing it: `setModelState` runs
            // `doHideShowSubObjs` once, and a fire's `setMuzzleFlashHidden`
            // shows the flash after it (GLATankMarauder's states hide their
            // own BarrelFX01, the flash they name). A flash is collapsed
            // whenever it is not firing, so a hide changes nothing for it.
            let mut hidden = !muzzle && mesh.is_hidden();
            for &(name, hide, sub_bone) in &entries {
                if named(name) || sub_bone.is_some_and(|b| skeleton.below(bone, b)) {
                    hidden = hide;
                }
            }
            // `hideAllHeadlights`: `strstr(Get_Name(), "HEADLIGHT")`, case
            // and all, on the sub-object's full name, after the state's
            // hides; it hides them by day and shows them at night.
            if is_headlight(&mesh.name) {
                hidden = choice.hide_headlights;
            }
            if hidden && !muzzle {
                continue;
            }
            if !muzzle {
                solid_bones.insert(bone);
            }
            shown.push((mesh, bone, muzzle, own));
        }
        let headlights = shown.iter().any(|(mesh, ..)| is_headlight(&mesh.name));
        let mut muzzles: Vec<(usize, Vec<u8>)> = Vec::new();
        for (mesh, bone, muzzle, own) in shown {
            if muzzle {
                // A bone that also carries other meshes cannot collapse:
                // that flash stays hidden.
                if solid_bones.contains(&bone) {
                    self.unresolved
                        .shared_flashes
                        .insert((upper(&choice.model_name), own.clone()));
                    continue;
                }
                muzzles.push((bone, own));
            }
            model
                .shadow
                .extend(crate::shadow::ShadowMesh::new(&mesh, bone));
            self.bake_mesh(
                fs,
                &mesh,
                bone,
                skeleton.bone_count(),
                choice.texture_override.as_deref(),
                &mut model,
            );
        }
        // A render object whose meshes are all hidden, or an HLod with
        // none (ShockWave's AVConstDoz_B, which only carries bones and an
        // animation), exists and draws nothing.
        Some((model, skeleton, muzzles, subs, headlights))
    }

    /// Each of the mesh's material passes, in order, split by texture and
    /// shader into parts.
    fn bake_mesh(
        &mut self,
        fs: &mut FileSystem,
        mesh: &RenderMesh,
        bone: usize,
        bones: usize,
        texture_override: Option<&[u8]>,
        model: &mut Model,
    ) {
        // `Load_Texture`: each texture with a texture info is asked for
        // with its mip levels and sets the shared texture's filter.
        for (name, info) in mesh.textures.iter().zip(&mesh.texture_infos) {
            if let Some(attributes) = *info {
                self.apply_texture_info(fs, name, attributes);
            }
        }
        let start = model.parts.len();
        if mesh.passes.is_empty() {
            let pass = MaterialPass::default();
            self.bake_pass(fs, mesh, &pass, bone, bones, texture_override, model);
        }
        for (n, pass) in mesh.passes.iter().enumerate() {
            if n == 1 {
                for part in &mut model.parts[start..] {
                    part.first_pass = true;
                }
            }
            self.bake_pass(fs, mesh, pass, bone, bones, texture_override, model);
        }
        if mesh.passes.len() < 2 {
            for part in &mut model.parts[start..] {
                part.first_pass = true;
            }
        }
    }

    /// One material pass of the mesh split by texture and shader into
    /// parts.
    #[allow(clippy::too_many_arguments)]
    fn bake_pass(
        &mut self,
        fs: &mut FileSystem,
        mesh: &RenderMesh,
        pass: &MaterialPass,
        bone: usize,
        bones: usize,
        texture_override: Option<&[u8]>,
        model: &mut Model,
    ) {
        let house_mesh = is_house_mesh(&mesh.mesh_name);
        let stage = pass.stages.first().cloned().unwrap_or_default();
        let used = colours_used(mesh, pass);
        // `set_lighting_to_false`: every pass with a colour array uses
        // the emissive colour alone (a lone pass always counts).
        let emissive_alone = |p: &MaterialPass| colours_used(mesh, p) == (false, false, true);
        let unlit = !pass.dcg.is_empty()
            && used == (false, false, true)
            && (mesh.passes.len() < 2
                || mesh
                    .passes
                    .iter()
                    .all(|p| p.dcg.is_empty() || emissive_alone(p)));
        // A rigid mesh's vertices are in its sub-object bone's space, a
        // skin's each in its influence bone's.
        let skin = mesh.is_skin() && mesh.influences.len() == mesh.vertices.len();
        let bone_of = |v: usize| -> f32 {
            let b = if skin {
                let b = mesh.influences[v] as usize;
                if b < bones {
                    b
                } else {
                    bone
                }
            } else {
                bone
            };
            b as f32
        };
        let positions = &mesh.vertices;
        let normals: Vec<[f32; 3]> = (0..mesh.vertices.len())
            .map(|i| {
                transform_normal(
                    &IDENTITY,
                    mesh.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]),
                )
            })
            .collect();
        let uv_of = |i: usize| -> [f32; 2] {
            if stage.texcoords.is_empty() {
                mesh.texcoords
                    .get(i)
                    .map_or([0.0, 0.0], |&[u, v]| [u, 1.0 - v])
            } else {
                stage.uv(i)
            }
        };
        // Stage 1 (`MeshMatDescClass`'s second texture stage) and its
        // coordinates, else stage 0's.
        let detail_stage = pass.stages.get(1);
        let detail_uv_of = |i: usize| -> [f32; 2] {
            match detail_stage {
                Some(d) if !d.texcoords.is_empty() => d.uv(i),
                _ => uv_of(i),
            }
        };
        // Parts by (texture, shader, detail texture).
        #[allow(clippy::type_complexity)]
        let mut groups: HashMap<(Option<u32>, u32, Option<u32>), Vec<usize>> = HashMap::new();
        let mut order = Vec::new();
        for (t, _) in mesh.triangles.iter().enumerate() {
            let tex = stage.texture_for(t);
            let shader = pass.shader_for(t).unwrap_or(0);
            let detail = detail_stage.and_then(|d| d.texture_for(t));
            let entry = groups.entry((tex, shader, detail)).or_insert_with(|| {
                order.push((tex, shader, detail));
                Vec::new()
            });
            entry.push(t);
        }
        for key in order {
            let tris = &groups[&key];
            let (tex_id, shader_id, detail_id) = key;
            let shader = mesh
                .shaders
                .get(shader_id as usize)
                .copied()
                .unwrap_or(Shader {
                    src_blend: 1,
                    texturing: 1,
                    ..Shader::default()
                });
            if !mesh.shaders.is_empty() && shader_id as usize >= mesh.shaders.len() {
                self.unresolved
                    .materials
                    .insert((upper(&mesh.name), format!("shader {shader_id}")));
            }
            let Some(blend) = blend_of(&shader) else {
                self.unresolved.materials.insert((
                    upper(&mesh.name),
                    format!(
                        "shader blend src {} dest {}",
                        shader.src_blend, shader.dest_blend
                    ),
                ));
                continue;
            };
            let texture_name = match texture_override {
                Some(t) => Some(t.to_vec()),
                None => tex_id.and_then(|i| mesh.textures.get(i as usize).cloned()),
            };
            let house_texture = texture_name.as_deref().is_some_and(is_house_alpha_texture);
            let texture = if shader.texturing == 0 && texture_override.is_none() {
                None
            } else {
                texture_name.as_deref().and_then(|n| self.texture(fs, n))
            };
            // `ShaderClass::Apply`: stage 1 only with texturing on and a
            // detail function set.
            let detail = if shader.texturing != 0
                && (shader.detail_color_func != 0 || shader.detail_alpha_func != 0)
            {
                detail_id
                    .and_then(|i| mesh.textures.get(i as usize).cloned())
                    .and_then(|n| self.texture(fs, &n))
                    .map(|texture| Detail {
                        texture,
                        color: shader.detail_color_func,
                        alpha: shader.detail_alpha_func,
                    })
            } else {
                None
            };
            let first_vertex = mesh.triangles[tris[0]][0] as usize;
            if let Some(i) = pass
                .vertex_material_for(first_vertex)
                .filter(|&i| i as usize >= mesh.vertex_materials.len())
            {
                self.unresolved
                    .materials
                    .insert((upper(&mesh.name), format!("vertex material {i}")));
            }
            let vm = pass
                .vertex_material_for(first_vertex)
                .and_then(|i| mesh.vertex_materials.get(i as usize))
                .cloned()
                .unwrap_or_default();
            let emissive = vm.emissive.map(|c| f32::from(c) / 255.0);
            let mapping = stage_mapping(vm.attributes, &vm.mapper_args[0], 0);
            let detail_mapping = stage_mapping(vm.attributes, &vm.mapper_args[1], 1);
            let scroll = [0, 1].map(|s| StageMapper::of(vm.attributes, &vm.mapper_args[s], s));
            let tread = Tread::of(&mesh.mesh_name, scroll[0]);
            let mut part = Part {
                vertices: Vec::with_capacity(tris.len() * 3 * MODEL_VERTEX_FLOATS),
                indices: Vec::with_capacity(tris.len() * 3),
                texture,
                blend,
                house: if house_mesh {
                    House::Material
                } else if house_texture && texture.is_some() {
                    House::TextureAlpha
                } else {
                    House::None
                },
                emissive,
                mapping,
                decal: shader.pri_gradient == 0 && texture.is_some(),
                first_pass: false,
                detail,
                two_sided: mesh.attributes & W3D_MESH_FLAG_TWO_SIDED != 0,
                scroll,
                detail_mapping,
                tread,
                filters: [
                    texture.map_or_else(TextureFilter::default, |t| self.filter(t)),
                    detail.map_or_else(TextureFilter::default, |d| self.filter(d.texture)),
                ],
            };
            let mut remap: HashMap<u32, u32> = HashMap::new();
            for &t in tris {
                for &v in &mesh.triangles[t] {
                    let next = (part.vertices.len() / MODEL_VERTEX_FLOATS) as u32;
                    let index = *remap.entry(v).or_insert_with(|| {
                        let i = v as usize;
                        let vmat = pass
                            .vertex_material_for(i)
                            .and_then(|m| mesh.vertex_materials.get(m as usize))
                            .unwrap_or(&vm);
                        let (colour, ambient, sources) =
                            vertex_colours(vmat, pass.dcg.get(i).copied(), used, unlit);
                        let p = positions[i];
                        let n = normals[i];
                        let uv = uv_of(i);
                        let detail_uv = detail_uv_of(i);
                        part.vertices.extend_from_slice(&[
                            p[0],
                            p[1],
                            p[2],
                            n[0],
                            n[1],
                            n[2],
                            uv[0],
                            uv[1],
                            colour[0],
                            colour[1],
                            colour[2],
                            colour[3],
                            bone_of(i),
                            detail_uv[0],
                            detail_uv[1],
                            ambient[0],
                            ambient[1],
                            ambient[2],
                            sources,
                        ]);
                        next
                    });
                    part.indices.push(index);
                }
            }
            if !part.indices.is_empty() {
                model.parts.push(part);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_formats::w3d::Pivot;

    #[test]
    fn a_texture_no_file_gives_is_retails_missing_texture() {
        // `Begin_Load` fails, so `Apply_Missing_Texture` gives it
        // `MissingTexture`: half-transparent magenta, not untextured white
        // (a machine gun's `TracerCore.tga` lens flare draws with it).
        let dir = std::env::temp_dir().join(format!("iron-dunes-missing-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Art").join("Textures")).unwrap();
        let mut fs = iron_dunes_formats::vfs::FileSystem::open(&dir, None).unwrap();
        let mut library = ModelLibrary::new();
        let id = library.texture(&mut fs, b"TracerCore.tga");
        assert_eq!(id, Some(0));
        let (_, data) = library.new_textures.drain(..).next().unwrap();
        assert_eq!(data.levels[0], MISSING_TEXEL.to_vec());
        // Asked again, the same texture.
        assert_eq!(library.texture(&mut fs, b"tracercore.tga"), id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vertex_colours_follow_post_load_process() {
        let vmat = VertexMaterial {
            ambient: [255, 0, 0],
            diffuse: [128, 128, 128],
            emissive: [0; 3],
            opacity: 0.5,
            ..VertexMaterial::default()
        };
        // No colour array: both colours are the material's, lit.
        let (d, a, s) = vertex_colours(&vmat, None, (true, true, false), false);
        assert_eq!(d, [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 0.5]);
        assert_eq!(a, [1.0, 0.0, 0.0]);
        assert_eq!(s, 7.0);
        // Diffuse and ambient with an array: the array scaled by the
        // diffuse colour is both, and the alpha is scaled by the opacity.
        let (d, a, s) = vertex_colours(&vmat, Some([255, 0, 255, 255]), (true, true, false), false);
        assert_eq!(d, [128.0 / 255.0, 0.0, 128.0 / 255.0, 0.5]);
        assert_eq!(a, [128.0 / 255.0, 0.0, 128.0 / 255.0]);
        assert_eq!(s, 4.0);
        // Diffuse alone: the ambient colour stays the material's.
        let (_, a, s) = vertex_colours(&vmat, Some([255; 4]), (true, false, false), true);
        assert_eq!(a, [1.0, 0.0, 0.0]);
        assert_eq!(s, 2.0);
        // Every colour in use: the raw array, alpha unscaled.
        let (d, _, _) = vertex_colours(&vmat, Some([255; 4]), (true, true, true), false);
        assert_eq!(d, [1.0; 4]);
    }

    fn pivot(parent: Option<usize>, t: [f32; 3], q: [f32; 4]) -> Pivot {
        Pivot {
            name: Vec::new(),
            parent,
            translation: t,
            rotation: q,
        }
    }

    #[test]
    fn the_base_pose_chains_each_pivot_to_its_parent() {
        let half = std::f32::consts::FRAC_1_SQRT_2;
        // A root, a child 10 along x turned a quarter about z, and its child
        // 5 along its own x.
        let tree = Hierarchy {
            name: b"T".to_vec(),
            version: 0,
            pivots: vec![
                pivot(None, [3.0, 3.0, 3.0], [0.0, 0.0, 0.0, 1.0]),
                pivot(Some(0), [10.0, 0.0, 0.0], [0.0, 0.0, half, half]),
                pivot(Some(1), [5.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
            ],
        };
        let skeleton = Skeleton::from_hierarchy(&tree);
        let mut pose = Vec::new();
        skeleton.pose(&IDENTITY, None, &[], &mut pose);
        // The root takes the identity whatever its own pivot says.
        assert_eq!(transform_point(&pose[0], [0.0; 3]), [0.0; 3]);
        let p = transform_point(&pose[2], [0.0; 3]);
        assert!((p[0] - 10.0).abs() < 1e-5 && (p[1] - 5.0).abs() < 1e-5);
        let n = transform_normal(&pose[1], [1.0, 0.0, 0.0]);
        assert!(n[0].abs() < 1e-5 && (n[1] - 1.0).abs() < 1e-5);

        // A captured bone turns its children with it: a quarter turn
        // back about z on pivot 1 puts pivot 2 at 15 along x.
        let back = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let mut root = IDENTITY;
        root[2][3] = 7.0;
        pose.clear();
        skeleton.pose(&root, None, &[(1, back)], &mut pose);
        let p = transform_point(&pose[2], [0.0; 3]);
        assert!((p[0] - 15.0).abs() < 1e-5 && p[1].abs() < 1e-5 && (p[2] - 7.0).abs() < 1e-5);

        // An animation translates in the pivot's base frame, then rotates.
        let anim = Animation {
            name: b"A".to_vec(),
            hierarchy_name: b"T".to_vec(),
            num_frames: 1,
            frame_rate: 30.0,
            raw: true,
            pivots: vec![
                Default::default(),
                iron_dunes_formats::w3d_anim::PivotMotion {
                    x: Some(iron_dunes_formats::w3d_anim::Channel::Raw {
                        first: 0,
                        last: 0,
                        len: 1,
                        data: vec![2.0],
                    }),
                    ..Default::default()
                },
            ],
        };
        pose.clear();
        skeleton.pose(&IDENTITY, Some((&anim, 0.0)), &[], &mut pose);
        // Pivot 1's x is +y after its base turn: (10, 2), then 5 along y.
        let p = transform_point(&pose[2], [0.0; 3]);
        assert!(
            (p[0] - 10.0).abs() < 1e-5 && (p[1] - 7.0).abs() < 1e-5,
            "{p:?}"
        );
    }

    #[test]
    fn blends_follow_the_shader() {
        let s = |src, dest, test| Shader {
            src_blend: src,
            dest_blend: dest,
            alpha_test: test,
            ..Shader::default()
        };
        assert_eq!(blend_of(&s(1, 0, 0)), Some(Blend::Opaque));
        assert_eq!(blend_of(&s(1, 0, 1)), Some(Blend::AlphaTest));
        assert_eq!(blend_of(&s(2, 5, 0)), Some(Blend::Alpha));
        assert_eq!(blend_of(&s(2, 5, 1)), Some(Blend::AlphaTest));
        assert_eq!(blend_of(&s(1, 1, 0)), Some(Blend::Additive));
        assert_eq!(blend_of(&s(1, 3, 0)), Some(Blend::Screen));
        assert_eq!(blend_of(&s(0, 2, 0)), Some(Blend::Multiply));
        assert_eq!(blend_of(&s(0, 3, 0)), None);
    }

    #[test]
    fn a_linear_offset_mapper_scrolls_as_its_arguments_say() {
        // Stage 0 LINEAR_OFFSET (0x0004_0000), stage 1 UV.
        let args = b"UPerSec=0.5\r\nvpersec = -2\r\nUScale=2\r\n";
        let s = UvScroll::of(0x0004_0000, args, 0).expect("stage 0 scrolls");
        assert_eq!(s.per_ms, [0.5 * -0.001, -2.0 * -0.001]);
        assert_eq!(s.scale, [2.0, 1.0]);
        assert!(!s.clamp);
        assert_eq!(UvScroll::of(0x0004_0000, args, 1), None);
        // After 1 s: u = -0.5 wraps to 0.5, v = 2 wraps to 0.
        let m = s.at(1000.0);
        assert_eq!(m[..2], [2.0, 1.0]);
        assert!((m[2] - 0.5).abs() < 1e-5 && m[3].abs() < 1e-5, "{m:?}");
        // ClampFix holds the offset within the scale instead.
        let c = UvScroll::of(0x0000_0400, b"UPerSec=-3\nClampFix=yes", 1).expect("stage 1");
        assert!(c.clamp);
        assert_eq!(c.at(1000.0)[2], 1.0);
        // Unparsable values read as atof does.
        assert_eq!(atof(b"1.5abc"), 1.5);
        assert_eq!(atof(b"x"), 0.0);
    }

    #[test]
    fn stage_zero_mappers_come_from_the_vertex_material() {
        let mapping_of = |a| stage_mapping(a, b"", 0);
        // The Comanche's chrome pass, then its paint pass.
        assert_eq!(mapping_of(0x0001_0000), Mapping::Environment);
        assert_eq!(mapping_of(0), Mapping::Uv);
        assert_eq!(mapping_of(0x0002_0000), Mapping::CheapEnvironment);
        // Stage 1's mapper bits are not stage 0's.
        assert_eq!(mapping_of(0x0100_0000), Mapping::Uv);
        assert_eq!(mapping_of(0x0000_0100), Mapping::Uv);
        assert_eq!(stage_mapping(0x0000_0100, b"", 1), Mapping::Environment);
        // EDGE (17) reads UseReflect from its own stage's arguments.
        assert_eq!(
            stage_mapping(0x0000_1100, b"VPerSec=0.5\nUseReflect=TRUE", 1),
            Mapping::Edge { reflect: true }
        );
        assert_eq!(
            stage_mapping(0x0011_0000, b"UseReflect=no", 0),
            Mapping::Edge { reflect: false }
        );
    }

    #[test]
    fn a_tread_is_a_treads_sub_object_with_a_linear_offset_mapper() {
        let linear = StageMapper::of(0x0004_0000, b"UPerSec=-1", 0);
        assert!(matches!(linear, Some(StageMapper::Linear(_))));
        assert_eq!(Tread::of(b"TREADSL", linear), Tread::Left);
        assert_eq!(Tread::of(b"treadsr01", linear), Tread::Right);
        assert_eq!(Tread::of(b"TREADS", linear), Tread::Middle);
        assert_eq!(Tread::of(b"TREADS02", linear), Tread::Middle);
        assert_eq!(Tread::of(b"TREAD", linear), Tread::None);
        assert_eq!(Tread::of(b"XTREADSL", linear), Tread::None);
        assert_eq!(Tread::of(b"TREADSL", None), Tread::None);
        let grid = StageMapper::of(0x0007_0000, b"", 0);
        assert_eq!(Tread::of(b"TREADSL", grid), Tread::None);
    }

    #[test]
    fn a_grid_mapper_steps_through_its_cells() {
        // exempsphere.w3d's arguments: its "Log1Width" is no key, so the
        // grid is Log2Width's default 2 x 2, four frames at 30 a second.
        let args = b"FPS=30; The frames per second \r\nLog1Width=1; So 0=width 1\r\nLast=4\0";
        let Some(StageMapper::Grid(g)) = StageMapper::of(0x0007_0000, args, 0) else {
            panic!("a grid mapper");
        };
        assert_eq!(
            (g.ms_per_frame, g.sign, g.log2_width, g.last_frame),
            (33, 1, 1, 4)
        );
        assert_eq!(g.at(0.0), [1.0, 1.0, 0.0, 0.0]);
        assert_eq!(g.at(32.0), [1.0, 1.0, 0.0, 0.0]);
        // Frame 1 is the top right cell, 2 the bottom left, then 3 and 0.
        assert_eq!(g.at(33.0), [1.0, 1.0, 0.5, 0.0]);
        assert_eq!(g.at(66.0), [1.0, 1.0, 0.0, 0.5]);
        assert_eq!(g.at(99.0), [1.0, 1.0, 0.5, 0.5]);
        assert_eq!(g.at(132.0), [1.0, 1.0, 0.0, 0.0]);
        // Backwards from the last frame less the offset; still at FPS 0.
        let b = GridMapper::of(b"FPS=-10\nLog2Width=2\nOffset=1");
        assert_eq!((b.ms_per_frame, b.last_frame, b.frame(0.0)), (100, 16, 14));
        assert_eq!(b.frame(1500.0), 15);
        assert_eq!(GridMapper::of(b"FPS=0\nOffset=6").frame(1e6), 2);
    }

    #[test]
    fn an_edge_mapper_runs_its_v_offset_on() {
        let Some(StageMapper::Edge(e)) =
            StageMapper::of(0x0000_1100, b"VPerSec=0.25\nVStart=0.9", 1)
        else {
            panic!("an edge mapper");
        };
        let m = e.at(1000.0);
        assert_eq!(m[..3], [0.5, 0.0, 0.5]);
        assert!((m[3] - 0.15).abs() < 1e-5, "{m:?}");
        assert!(StageMapper::of(0x0000_1100, b"", 0).is_none());
    }

    #[test]
    fn a_texture_info_sets_mip_levels_and_address_modes() {
        // NO_LOD: one level, whatever the mip level bits.
        assert_eq!(texture_info_levels(0x0004 | 0x0080), Some(1));
        assert_eq!(texture_info_levels(0x0040), Some(2));
        assert_eq!(texture_info_levels(0x00c0), Some(4));
        // ALPHA_BITMAP (most of the game's texture infos) changes nothing.
        assert_eq!(texture_info_levels(0x0020), None);
        let mut lib = ModelLibrary::default();
        lib.set_texture_filter(3, 0x0004 | 0x0008);
        let f = lib.filter(3);
        assert!(f.clamp_u && !f.clamp_v && !f.mips);
        // A later info sets the address modes again; mip mapping stays off.
        lib.set_texture_filter(3, 0x0010);
        let f = lib.filter(3);
        assert!(!f.clamp_u && f.clamp_v && !f.mips);
        assert_eq!(lib.filter(4), TextureFilter::default());
    }

    #[test]
    fn house_colour_names() {
        assert!(is_house_mesh(b"HouseColor01"));
        assert!(!is_house_mesh(b"HOUSE"));
        assert!(is_house_alpha_texture(b"ZHCA_AVTank.tga"));
        assert!(!is_house_alpha_texture(b"ZHCD_x.tga"));
    }

    #[test]
    fn mips_halve_down_to_one_texel() {
        let top = vec![
            0, 0, 0, 255, 255, 255, 255, 255, //
            255, 255, 255, 255, 0, 0, 0, 255,
        ];
        let levels = mip_levels(2, 2, top);
        assert_eq!(levels.len(), 2);
        assert_eq!(levels[1], vec![127, 127, 127, 255]);
    }

    #[test]
    fn the_best_state_matches_the_most_bits() {
        let state = |bits: &[u128], name: &[u8]| ModelConditionInfo {
            conditions_yes: bits.to_vec(),
            model_name: name.to_vec(),
            ..ModelConditionInfo::default()
        };
        let draw = W3DModelDrawModuleData {
            condition_states: vec![
                state(&[0], b"a"),
                state(&[1], b"damaged"),
                state(&[3], b"both"),
            ],
            ..W3DModelDrawModuleData::default()
        };
        assert_eq!(find_best_info(&draw, 0).unwrap().model_name, b"a");
        assert_eq!(find_best_info(&draw, 1).unwrap().model_name, b"damaged");
        assert_eq!(find_best_info(&draw, 3).unwrap().model_name, b"both");
        // Extra bits nobody asks for change nothing.
        assert_eq!(find_best_info(&draw, 1 | 8).unwrap().model_name, b"damaged");
    }

    #[test]
    fn a_flash_named_by_one_state_of_a_model_is_a_flash_in_all_of_them() {
        // ShockWave's Ravage: the plain state names PRIMARY TurretFX, its
        // USING_WEAPON_C state only TERTIARY MuzzleFX, on the same NVT80
        // render object; the damaged model's states name TurretFX.
        let state = |model: &[u8], slot: usize, flash: &[u8]| {
            let mut info = ModelConditionInfo {
                model_name: model.to_vec(),
                ..ModelConditionInfo::default()
            };
            info.weapon_muzzle_flash[slot] = flash.to_vec();
            info
        };
        let draw = W3DModelDrawModuleData {
            condition_states: vec![
                state(b"NVT80", 0, b"TurretFX"),
                state(b"NVT80", 2, b"MuzzleFX"),
                state(b"NVT80_D", 0, b"TurretFX"),
                state(b"NVT80", 1, b""),
            ],
            ..W3DModelDrawModuleData::default()
        };
        assert_eq!(
            model_muzzle_flashes(&draw, b"nvt80"),
            vec![b"muzzlefx".to_vec(), b"turretfx".to_vec()]
        );
        assert_eq!(
            model_muzzle_flashes(&draw, b"NVT80_D"),
            vec![b"turretfx".to_vec()]
        );
        assert!(model_muzzle_flashes(&draw, b"other").is_empty());
    }

    /// `doHideShowBoneSubObjs`: a hidden sub-object takes every sub-object
    /// on a bone below its own with it, not those on its bone or beside
    /// it. ShockWave's UVQuadTnk hull hides TURRET, and with it the barrels
    /// and their flashes (BARRELFX01) that hang below.
    #[test]
    fn a_hidden_sub_object_hides_the_bones_below_it() {
        let skeleton = Skeleton {
            // ROOT, CHASSIS, TURRET, BARREL01, BARRELFX01, TURRETEL01.
            parents: vec![None, Some(0), Some(0), Some(2), Some(3), Some(2)],
            base: vec![IDENTITY; 6],
            names: [
                "root",
                "chassis",
                "turret",
                "barrel01",
                "barrelfx01",
                "turretel01",
            ]
            .iter()
            .map(|n| n.as_bytes().to_vec())
            .collect(),
        };
        assert!(skeleton.below(3, 2));
        assert!(skeleton.below(4, 2));
        assert!(skeleton.below(5, 2));
        assert!(!skeleton.below(2, 2));
        assert!(!skeleton.below(1, 2));
        assert!(!skeleton.below(0, 2));
        // Everything but the root lies below the root.
        assert!(skeleton.below(1, 0));
        assert!(!skeleton.below(0, 0));
    }

    #[test]
    fn a_weapon_bone_is_a_bone_else_a_sub_object_by_name() {
        let skeleton = |names: &[&str]| Skeleton {
            parents: vec![None; names.len()],
            base: vec![IDENTITY; names.len()],
            names: names
                .iter()
                .map(|n| n.to_ascii_lowercase().into_bytes())
                .collect(),
        };
        let mut library = ModelLibrary::new();
        // AIRNGR_SKN: the flash is the sub-object MUZZLEFX01 on the
        // skeleton's MUZZLE01; no bone is called MuzzleFX.
        library
            .skeletons
            .push(skeleton(&["ROOTTRANSFORM", "BIP01", "MUZZLE01"]));
        library.sub_objects.push(vec![
            (b"airngr_skn.airngr-skn".to_vec(), b"airngr-skn".to_vec(), 0),
            (b"airngr_skn.muzzlefx01".to_vec(), b"muzzlefx01".to_vec(), 2),
        ]);
        assert_eq!(library.weapon_bone(0, b"MuzzleFX", 1), Some(2));
        // A sub-object on the root bone counts as none.
        assert_eq!(library.weapon_bone(0, b"airngr-skn", 1), None);
        // A model with the name's bones uses them, never its sub-objects;
        // numbered bones count from 01 up to the first missing.
        library.skeletons.push(skeleton(&[
            "ROOT",
            "TURRETFX01",
            "TURRETFX02",
            "MUZZLE",
            "FX04",
        ]));
        library
            .sub_objects
            .push(vec![(b"m.muzzle".to_vec(), b"muzzle".to_vec(), 1)]);
        assert_eq!(library.weapon_bone(1, b"TurretFX", 1), Some(1));
        assert_eq!(library.weapon_bone(1, b"turretfx", 2), Some(2));
        assert_eq!(library.weapon_bone(1, b"muzzle", 1), Some(3));
        assert_eq!(library.weapon_bone(1, b"fx", 4), None);
    }

    /// `hideAllHeadlights` finds a headlight by `strstr`, so only an
    /// upper-case `HEADLIGHT` anywhere in the full name counts.
    #[test]
    fn headlights_are_named_in_upper_case() {
        assert!(is_headlight(b"CVSUPPLYTK.HEADLIGHT01"));
        assert!(is_headlight(b"HEADLIGHTS"));
        assert!(!is_headlight(b"NVDEVA_U2.headlight01"));
        assert!(!is_headlight(b"CVSUPPLYTK.HEADLITE"));
    }

    /// A China supply truck's model draw shows its headlight cones only
    /// at night (`replaceModelConditionState`'s `m_hideHeadlights`).
    #[test]
    #[cfg_attr(debug_assertions, ignore = "loads the game data")]
    fn a_supply_trucks_headlights_show_only_at_night() {
        let Ok(paths) = iron_dunes_tools::headless::InstallPaths::from_env() else {
            eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
            return;
        };
        let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
        let data = iron_dunes_tools::headless::load_game_data(&mut fs).expect("the game data");
        let truck = data
            .things
            .templates
            .iter()
            .position(|t| t.name == b"ChinaVehicleSupplyTruck")
            .expect("the supply truck");
        let mut library = ModelLibrary::new();
        let modules = library.module_count(&data.things, truck);
        let mut lit = [0, 0];
        for module in 0..modules {
            let states = library
                .module_data(truck, module)
                .map_or(0, |d| d.condition_states.len());
            for state in 0..states {
                for (night, count) in [false, true].into_iter().zip(&mut lit) {
                    let shown = library.state_model_with(
                        &mut fs,
                        &data.things,
                        truck,
                        module,
                        StateRef::State(state),
                        &[],
                        night,
                    );
                    if let Shown::Model(model) = shown {
                        *count += usize::from(library.draws_headlights(model));
                    }
                }
            }
        }
        assert_eq!(lit[0], 0, "headlights drawn by day");
        assert!(lit[1] > 0, "no headlights at night");
    }
}
