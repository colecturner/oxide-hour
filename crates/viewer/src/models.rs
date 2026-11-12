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
//!   `W3D_MESH_FLAG_HIDDEN` hide meshes; muzzle flashes start hidden
//!   (`hideAllMuzzleFlashes`).
//! - House colour (`W3DAssetManager::Recolor_Mesh`): a mesh whose own name
//!   starts with `HOUSECOLOR` takes the player's colour as its vertex
//!   materials' ambient and diffuse; a texture whose name starts with
//!   `ZHCA` is recoloured by its alpha (`remapAlphaTexture32Bit`: each
//!   pixel moves towards the colour by `1 - alpha` and turns opaque).
//!   `ZHCD` palette textures are drawn uncoloured here.
//!
//! Simplified: the top level of detail only, no animation (the base pose,
//! so turrets face forward and infantry stand in their skeleton's pose),
//! the first material pass and texture stage only, no tracks, recoil,
//! shadows, particle effects or bone attachments.

use iron_dunes_data::module::{ModelConditionInfo, ModuleData, W3DModelDrawModuleData};
use iron_dunes_formats::texture::{self, Rgba};
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_formats::w3d::{HLod, Hierarchy};
use iron_dunes_formats::w3d_render::{read_model_file, RenderMesh, Shader};
use std::collections::HashMap;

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

/// Floats per model vertex: position, normal, uv and RGBA colour.
pub const MODEL_VERTEX_FLOATS: usize = 12;

/// One draw call's worth of a model: one texture, blend and house mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// [`MODEL_VERTEX_FLOATS`] per vertex, in the model's space.
    pub vertices: Vec<f32>,
    pub indices: Vec<u32>,
    pub texture: Option<u32>,
    pub blend: Blend,
    pub house: House,
    pub emissive: [f32; 3],
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Model {
    pub parts: Vec<Part>,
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
    /// The model-to-world transform's three rows.
    pub rows: [[f32; 4]; 3],
    pub house: [f32; 3],
}

/// What a template's draw modules show for a given condition.
#[derive(Debug, Clone, PartialEq)]
struct DrawChoice {
    model_name: Vec<u8>,
    /// Lowercase sub-object names to hide or show.
    hide_show: Vec<(Vec<u8>, bool)>,
    muzzle_flashes: Vec<Vec<u8>>,
    texture_override: Option<Vec<u8>>,
}

/// A template's drawing modules, resolved once.
#[derive(Debug, Clone)]
enum DrawModule {
    Model(W3DModelDrawModuleData),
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

pub fn transform_point(m: &Rows, p: [f32; 3]) -> [f32; 3] {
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

/// `HTreeClass::Base_Update` from the identity: each bone's transform in
/// the model's space.
pub fn base_pose(tree: &Hierarchy) -> Vec<Rows> {
    let mut out: Vec<Rows> = Vec::with_capacity(tree.pivots.len());
    for pivot in &tree.pivots {
        let rows = match pivot.parent {
            None => IDENTITY,
            Some(p) if p < out.len() => {
                multiply(&out[p], &pivot_rows(pivot.translation, pivot.rotation))
            }
            Some(_) => pivot_rows(pivot.translation, pivot.rotation),
        };
        out.push(rows);
    }
    out
}

/// How the shader's blend reaches the screen, or `None` for blends the
/// viewer does not draw (multiplying the destination, as decals and
/// shadow meshes do).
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
    /// Upper-case file stems tried.
    files_tried: HashMap<Vec<u8>, bool>,
    hlods: HashMap<Vec<u8>, HLod>,
    trees: HashMap<Vec<u8>, Hierarchy>,
    meshes: HashMap<Vec<u8>, RenderMesh>,
    /// By key: model name, hidden meshes and texture override.
    models: HashMap<Vec<u8>, Option<u32>>,
    model_count: u32,
    textures: HashMap<Vec<u8>, Option<u32>>,
    texture_count: u32,
    /// Each template's draw modules.
    templates: HashMap<usize, Vec<DrawModule>>,
    pub new_models: Vec<(u32, Model)>,
    pub new_textures: Vec<(u32, TextureData)>,
    /// Templates whose model failed, reported once each.
    failed: HashMap<Vec<u8>, ()>,
    /// What each template shows under each condition met so far.
    chosen: HashMap<(usize, u128), Option<Vec<u32>>>,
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
            models: HashMap::new(),
            model_count: 0,
            textures: HashMap::new(),
            texture_count: 0,
            templates: HashMap::new(),
            new_models: Vec::new(),
            new_textures: Vec::new(),
            failed: HashMap::new(),
            chosen: HashMap::new(),
        }
    }

    /// `Load_3D_Assets` of `Art\W3D\<stem>.w3d`, once.
    fn load_file(&mut self, fs: &mut FileSystem, stem: &[u8]) {
        let key = upper(stem);
        if self.files_tried.contains_key(&key) {
            return;
        }
        let mut path = b"Art\\W3D\\".to_vec();
        path.extend_from_slice(stem);
        path.extend_from_slice(b".w3d");
        let mut bytes = Vec::new();
        let found = matches!(fs.copy(&path, &mut bytes), Ok(Some(_)));
        self.files_tried.insert(key, found);
        if !found {
            return;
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
    }

    /// A texture by the name a mesh or tree gives it: `Art\Textures\`, the
    /// `.dds` of the name tried before the name itself, as the texture
    /// loader does.
    fn texture(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<u32> {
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
        let mut candidates = Vec::new();
        for ext in [&b".dds"[..], b".tga"] {
            let mut p = b"Art\\Textures\\".to_vec();
            p.extend_from_slice(stem);
            p.extend_from_slice(ext);
            candidates.push(p);
        }
        let mut decoded: Option<Rgba> = None;
        for path in candidates {
            let mut bytes = Vec::new();
            if matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
                if let Ok(image) = texture::decode(&bytes) {
                    decoded = Some(image.into_top_down());
                    break;
                }
            }
        }
        let id = decoded.map(|image| {
            let id = self.texture_count;
            self.texture_count += 1;
            let (w, h) = (image.width as u32, image.height as u32);
            self.new_textures.push((
                id,
                TextureData {
                    width: w,
                    height: h,
                    levels: mip_levels(w, h, image.pixels),
                },
            ));
            id
        });
        self.textures.insert(key, id);
        id
    }

    fn draw_modules(
        &mut self,
        ctx_things: &iron_dunes_data::thing::ThingFactory,
        template: usize,
    ) -> &[DrawModule] {
        self.templates.entry(template).or_insert_with(|| {
            let t = &ctx_things.templates[template];
            let mut out = Vec::new();
            for nugget in &t.draw_modules {
                // Dependency draws follow their container, science draws
                // need a science: neither is shown here.
                if nugget.name == b"W3DDependencyModelDraw" || nugget.name == b"W3DScienceModelDraw"
                {
                    continue;
                }
                let data = &ctx_things.module_data[nugget.data].data;
                match data {
                    ModuleData::W3DTreeDraw(d) => out.push(DrawModule::Fixed {
                        model: d.model_name.clone(),
                        texture: (!d.texture_name.is_empty()).then(|| d.texture_name.clone()),
                    }),
                    ModuleData::W3DPropDraw(d) => out.push(DrawModule::Fixed {
                        model: d.model_name.clone(),
                        texture: None,
                    }),
                    other => {
                        if let Some(d) = iron_dunes_logic::art::model_draw_data(other) {
                            out.push(DrawModule::Model(d.clone()));
                        }
                    }
                }
            }
            out
        })
    }

    /// The models a drawable of `template` shows under `condition`, loaded
    /// as needed; `None` if it has drawing modules but none of their
    /// models loads (the caller draws a box), and an empty list if it
    /// draws nothing.
    pub fn models_for(
        &mut self,
        fs: &mut FileSystem,
        things: &iron_dunes_data::thing::ThingFactory,
        template: usize,
        condition: u128,
    ) -> Option<&[u32]> {
        if !self.chosen.contains_key(&(template, condition)) {
            let models = self.resolve(fs, things, template, condition);
            self.chosen.insert((template, condition), models);
        }
        self.chosen[&(template, condition)].as_deref()
    }

    fn resolve(
        &mut self,
        fs: &mut FileSystem,
        things: &iron_dunes_data::thing::ThingFactory,
        template: usize,
        condition: u128,
    ) -> Option<Vec<u32>> {
        let choices: Vec<DrawChoice> = self
            .draw_modules(things, template)
            .iter()
            .filter_map(|m| match m {
                DrawModule::Model(d) => {
                    let state = find_best_info(d, condition)?;
                    if state.model_name.is_empty() || state.model_name.eq_ignore_ascii_case(b"none")
                    {
                        return None;
                    }
                    Some(DrawChoice {
                        model_name: state.model_name.clone(),
                        hide_show: state
                            .hide_show
                            .iter()
                            .map(|h| (h.name.to_ascii_lowercase(), h.hide))
                            .collect(),
                        muzzle_flashes: state
                            .weapon_muzzle_flash
                            .iter()
                            .filter(|n| !n.is_empty())
                            .map(|n| n.to_ascii_lowercase())
                            .collect(),
                        texture_override: None,
                    })
                }
                DrawModule::Fixed { model, texture } => (!model.is_empty()
                    && !model.eq_ignore_ascii_case(b"none"))
                .then(|| DrawChoice {
                    model_name: model.to_ascii_lowercase(),
                    hide_show: Vec::new(),
                    muzzle_flashes: Vec::new(),
                    texture_override: texture.clone(),
                }),
            })
            .collect();
        if choices.is_empty() {
            return Some(Vec::new());
        }
        let mut out = Vec::new();
        for choice in &choices {
            if let Some(id) = self.model(fs, choice) {
                out.push(id);
            }
        }
        if out.is_empty() {
            let name = things.templates[template].name.clone();
            if self.failed.insert(name.clone(), ()).is_none() {
                eprintln!(
                    "model: {} ({}) did not load; drawn as a box",
                    String::from_utf8_lossy(&name),
                    String::from_utf8_lossy(&choices[0].model_name)
                );
            }
            return None;
        }
        Some(out)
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
        if let Some(t) = &choice.texture_override {
            key.push(b'#');
            key.extend_from_slice(&upper(t));
        }
        if let Some(id) = self.models.get(&key) {
            return *id;
        }
        let built = self.build(fs, choice);
        let id = built.map(|model| {
            let id = self.model_count;
            self.model_count += 1;
            self.new_models.push((id, model));
            id
        });
        self.models.insert(key, id);
        id
    }

    /// The model's meshes posed in its space, each with its bone transform.
    fn posed_meshes(
        &mut self,
        fs: &mut FileSystem,
        name: &[u8],
    ) -> Vec<(Vec<u8>, Vec<Rows>, Rows)> {
        let key = upper(name);
        let stem = name.split(|&b| b == b'.').next().unwrap_or(name);
        self.load_file(fs, stem);
        let Some(hlod) = self.hlods.get(&key).cloned() else {
            return if self.meshes.contains_key(&key) {
                vec![(key, vec![IDENTITY], IDENTITY)]
            } else {
                Vec::new()
            };
        };
        let pose = if hlod.hierarchy_name.is_empty() {
            vec![IDENTITY]
        } else {
            let tree_key = upper(&hlod.hierarchy_name);
            if !self.trees.contains_key(&tree_key) {
                let stem = hlod.hierarchy_name.clone();
                self.load_file(fs, &stem);
            }
            self.trees
                .get(&tree_key)
                .map_or_else(|| vec![IDENTITY], base_pose)
        };
        // The top level of detail is the last array.
        let mut subs = hlod.lods.last().cloned().unwrap_or_default();
        subs.extend(hlod.aggregates.iter().cloned());
        let mut out = Vec::new();
        for sub in subs {
            let mesh_key = upper(&sub.name);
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
                continue;
            }
            let bone = pose
                .get(sub.bone_index as usize)
                .copied()
                .unwrap_or(IDENTITY);
            out.push((mesh_key, pose.clone(), bone));
        }
        out
    }

    fn build(&mut self, fs: &mut FileSystem, choice: &DrawChoice) -> Option<Model> {
        let posed = self.posed_meshes(fs, &choice.model_name);
        let mut model = Model::default();
        for (mesh_key, pose, bone) in posed {
            let mesh = self.meshes.get(&mesh_key)?.clone();
            let own = mesh.mesh_name.to_ascii_lowercase();
            let full = mesh.name.to_ascii_lowercase();
            let named = |n: &Vec<u8>| *n == own || *n == full;
            let mut hidden = mesh.is_hidden();
            for (name, hide) in &choice.hide_show {
                if named(name) {
                    hidden = *hide;
                }
            }
            if choice.muzzle_flashes.iter().any(|m| own.starts_with(m))
                || own.windows(6).any(|w| w == b"muzzle")
            {
                hidden = true;
            }
            if hidden {
                continue;
            }
            self.bake_mesh(
                fs,
                &mesh,
                &pose,
                &bone,
                choice.texture_override.as_deref(),
                &mut model,
            );
        }
        (!model.parts.is_empty()).then_some(model)
    }

    /// The mesh's first pass split by texture and shader into parts.
    fn bake_mesh(
        &mut self,
        fs: &mut FileSystem,
        mesh: &RenderMesh,
        pose: &[Rows],
        bone: &Rows,
        texture_override: Option<&[u8]>,
        model: &mut Model,
    ) {
        let house_mesh = is_house_mesh(&mesh.mesh_name);
        let pass = mesh.passes.first().cloned().unwrap_or_default();
        let stage = pass.stages.first().cloned().unwrap_or_default();
        let skin = mesh.is_skin() && mesh.influences.len() == mesh.vertices.len();
        let bone_of = |v: usize| -> Rows {
            if skin {
                pose.get(mesh.influences[v] as usize)
                    .copied()
                    .unwrap_or(*bone)
            } else {
                *bone
            }
        };
        let positions: Vec<[f32; 3]> = mesh
            .vertices
            .iter()
            .enumerate()
            .map(|(i, &p)| transform_point(&bone_of(i), p))
            .collect();
        let normals: Vec<[f32; 3]> = (0..mesh.vertices.len())
            .map(|i| {
                transform_normal(
                    &bone_of(i),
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
        // Parts by (texture, shader).
        let mut groups: HashMap<(Option<u32>, u32), Vec<usize>> = HashMap::new();
        let mut order = Vec::new();
        for (t, _) in mesh.triangles.iter().enumerate() {
            let tex = stage.texture_for(t);
            let shader = pass.shader_for(t).unwrap_or(0);
            let entry = groups.entry((tex, shader)).or_insert_with(|| {
                order.push((tex, shader));
                Vec::new()
            });
            entry.push(t);
        }
        for key in order {
            let tris = &groups[&key];
            let (tex_id, shader_id) = key;
            let shader = mesh
                .shaders
                .get(shader_id as usize)
                .copied()
                .unwrap_or(Shader {
                    src_blend: 1,
                    texturing: 1,
                    ..Shader::default()
                });
            let Some(blend) = blend_of(&shader) else {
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
            let first_vertex = mesh.triangles[tris[0]][0] as usize;
            let vm = pass
                .vertex_material_for(first_vertex)
                .and_then(|i| mesh.vertex_materials.get(i as usize))
                .cloned()
                .unwrap_or_default();
            let emissive = vm.emissive.map(|c| f32::from(c) / 255.0);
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
                        let mut colour = [
                            f32::from(vmat.diffuse[0]) / 255.0,
                            f32::from(vmat.diffuse[1]) / 255.0,
                            f32::from(vmat.diffuse[2]) / 255.0,
                            vmat.opacity,
                        ];
                        if let Some(c) = pass.dcg.get(i) {
                            colour = [
                                f32::from(c[0]) / 255.0,
                                f32::from(c[1]) / 255.0,
                                f32::from(c[2]) / 255.0,
                                f32::from(c[3]) / 255.0 * vmat.opacity,
                            ];
                        }
                        let p = positions[i];
                        let n = normals[i];
                        let uv = uv_of(i);
                        part.vertices.extend_from_slice(&[
                            p[0], p[1], p[2], n[0], n[1], n[2], uv[0], uv[1], colour[0], colour[1],
                            colour[2], colour[3],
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
        let pose = base_pose(&tree);
        // The root takes the identity whatever its own pivot says.
        assert_eq!(transform_point(&pose[0], [0.0; 3]), [0.0; 3]);
        let p = transform_point(&pose[2], [0.0; 3]);
        assert!((p[0] - 10.0).abs() < 1e-5 && (p[1] - 5.0).abs() < 1e-5);
        let n = transform_normal(&pose[1], [1.0, 0.0, 0.0]);
        assert!(n[0].abs() < 1e-5 && (n[1] - 1.0).abs() < 1e-5);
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
        assert_eq!(blend_of(&s(0, 2, 0)), None);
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
}
