//! Queries on loaded models: bounds and object boxes, hierarchies, muzzle
//! and weapon bones, sub-objects, animations and models by name.

use super::*;

impl ModelLibrary {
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
    pub(super) fn object_box(&self, name: &[u8], skeleton: &Skeleton) -> ([f32; 3], [f32; 3]) {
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
}
