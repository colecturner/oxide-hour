//! Loading a model from its `.w3d` files and baking it into [`Part`]s:
//! meshes on their bones, each material pass split by texture and shader,
//! vertex colours, house colour and headlights.

use super::*;

/// Which of a material pass's vertex materials' colours are not black
/// (`MeshMatDescClass::Post_Load_Process`'s `diffuse_used`,
/// `ambient_used` and `emissive_used`), over the first vertex's material
/// and every vertex's.
pub(super) fn colours_used(mesh: &RenderMesh, pass: &MaterialPass) -> (bool, bool, bool) {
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
pub(super) fn vertex_colours(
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

/// `hideAllHeadlights`'s test of a sub-object: `strstr(Get_Name(),
/// "HEADLIGHT")` on its full name, case-sensitive.
pub(super) fn is_headlight(full_name: &[u8]) -> bool {
    full_name.windows(9).any(|w| w == b"HEADLIGHT")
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

/// `Recolor_Mesh`'s test: the mesh's own name starts with `HOUSECOLOR`.
pub fn is_house_mesh(mesh_name: &[u8]) -> bool {
    mesh_name.len() >= 10 && mesh_name[..10].eq_ignore_ascii_case(b"HOUSECOLOR")
}

impl ModelLibrary {
    /// `Load_3D_Assets` of `<stem>.w3d`, once, where `GameFileClass::
    /// Set_Name` finds it: the language's `Data\<Language>\Art\W3D\`
    /// first (localized models, such as the combat bike's terrorist
    /// rider), then `Art\W3D\`.
    pub(super) fn load_file(&mut self, fs: &mut FileSystem, stem: &[u8]) {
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

    pub(super) fn model(&mut self, fs: &mut FileSystem, choice: &DrawChoice) -> Option<u32> {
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
    pub(super) fn model_meshes(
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
    pub(super) fn build(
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
    pub(super) fn bake_mesh(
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
    pub(super) fn bake_pass(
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
