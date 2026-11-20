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
//!
//! # Layout
//!
//! This file keeps the baked model types ([`Model`], [`Part`],
//! [`ModelInstance`] and the rest) and [`ModelLibrary`]'s state and
//! construction. The children: `states` (which model and state a drawable
//! shows), `bake` (loading `.w3d` files and baking parts), `lookup`
//! (queries on loaded models), `textures`, `mapping` (texture coordinate
//! mappers) and `skeleton` ([`Skeleton`] and the transform maths).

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

mod bake;
mod lookup;
mod mapping;
mod skeleton;
mod states;
mod textures;

#[cfg(test)]
use bake::*;
#[cfg(test)]
use mapping::*;
pub use mapping::{stage_mapping, Mapping, StageMapper};
use skeleton::*;
pub use skeleton::{collapse_hidden_bones, multiply, transform_box, Rows, Skeleton, IDENTITY};
use states::*;
pub use states::{find_best_info, Shown, StateRef, SubObjectOverrides};
#[cfg(test)]
use textures::*;
pub use textures::{is_house_alpha_texture, mip_levels, TextureFilter};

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

fn upper(name: &[u8]) -> Vec<u8> {
    name.to_ascii_uppercase()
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

    /// A particle emitter prototype by its id.
    pub fn emitter(&self, id: u32) -> &EmitterDef {
        &self.emitters[id as usize]
    }
}

#[cfg(test)]
mod tests;
