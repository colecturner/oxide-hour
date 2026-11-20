//! Where an object's parts are: its model's root transform and scale,
//! a module's pose with its turrets turned, bones of the posed or the
//! pristine model, and the wheels' airborne draw state. Effects attach to
//! these places.

use super::*;

/// An object's rotation and position.
pub fn object_rows(list: &ObjectList, object: usize) -> Rows {
    let o = &list.objects[object];
    let r = o
        .rotation
        .unwrap_or_else(|| orientation_rotation(o.orientation));
    [0, 1, 2].map(|i| [r[i][0], r[i][1], r[i][2], o.position[i]])
}

/// The template's `Scale`, 1 when unset.
pub fn asset_scale(ctx: &NewObjectContext<'_>, template: usize) -> f32 {
    let s = ctx.things.templates[template].asset_scale;
    if s == 0.0 {
        1.0
    } else {
        s
    }
}

/// Where a draw module's model stands: the object's transform scaled by
/// its template, a building lowered into the ground while it is built
/// (`adjustTransformMtx`).
pub fn model_root(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    object: usize,
    module: usize,
    state: StateRef,
) -> Rows {
    let o = &list.objects[object];
    let mut rows = object_rows(list, object);
    let info = library.state_info(crate::animate::drawn_template(list, object), module, state);
    if info.is_some_and(|i| i.flags & CONSTRUCTION_HEIGHT != 0) && o.construction_percent >= 0.0 {
        let h = max_height_above_position(&o.geometry);
        let dz = -h + h * o.construction_percent / 100.0;
        for row in &mut rows {
            row[3] += row[2] * dz;
        }
    }
    let s = asset_scale(ctx, o.template);
    for row in &mut rows {
        for c in &mut row[..3] {
            *c *= s;
        }
    }
    rows
}

/// The bones of the model the object's `module` shows, posed as it is
/// drawn now, under `root`: its animation's frame and its turret bones
/// turned to the logic's turret angles, the controlled bones
/// `handleClientTurretPositioning` leaves on the render object, which
/// `Get_Bone_Transform` then includes.
#[allow(clippy::too_many_arguments)]
pub(super) fn pose_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    animator: &Animator,
    index: usize,
    module: usize,
    root: &Rows,
    out: &mut Vec<Rows>,
) -> Option<u32> {
    let o = &list.objects[index];
    let m = animator.object(o.id)?.modules.get(module)?;
    let Shown::Model(model) = m.shown else {
        return None;
    };
    let played = m.play.map(|play| (library.anim(play.anim), play.frame));
    pose_with_turrets(
        library.skeleton(model),
        m.state.and_then(|s| {
            library.state_info(crate::animate::drawn_template(list, index), module, s)
        }),
        ctx.name_keys,
        crate::animate::turret_angles(list, index),
        root,
        played,
        out,
    );
    Some(model)
}

/// A skeleton posed under `root` at an animation's frame with the state's
/// turret bones turned to `angles`, as the draw poses it.
pub(super) fn pose_with_turrets(
    skeleton: &crate::models::Skeleton,
    info: Option<&ModelConditionInfo>,
    name_keys: &oxide_hour_core::name_key::NameKeyGenerator,
    angles: [(f32, f32); 2],
    root: &Rows,
    played: Option<(&oxide_hour_formats::w3d_anim::Animation, f32)>,
    out: &mut Vec<Rows>,
) {
    out.clear();
    let mut captures = Vec::new();
    if let Some(info) = info {
        crate::animate::turret_captures(info, skeleton, name_keys, angles, &mut captures);
    }
    skeleton.pose(root, played, &captures, out);
}

/// Divides a transform's rotation by `scale`.
pub(super) fn unscaled(mut rows: Rows, scale: f32) -> Rows {
    for row in &mut rows {
        for c in &mut row[..3] {
            *c /= scale;
        }
    }
    rows
}

impl Effects {
    /// `getLocalEffectPos`: a bone of the pristine model (one of the
    /// numbered set, picked on the client's stream, for a random bone,
    /// which the record otherwise gives) in the object's space,
    /// else the given place.
    pub(super) fn local_effect_pos(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        index: usize,
        loc: &oxide_hour_data::module::FxLocInfo,
    ) -> [f32; 3] {
        if !loc.is_bone {
            return loc.loc;
        }
        let o = &list.objects[index];
        let Some(anim) = animator.object(o.id) else {
            return loc.loc;
        };
        let Some(model) = anim.modules.iter().find_map(|m| match m.shown {
            Shown::Model(model) => Some(model),
            _ => None,
        }) else {
            return loc.loc;
        };
        let s = asset_scale(ctx, o.template);
        let root: Rows = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]];
        let skeleton = library.skeleton(model);
        let mut bones = std::mem::take(&mut self.bones);
        bones.clear();
        skeleton.pose(&root, None, &[], &mut bones);
        let mut found = Vec::new();
        if loc.random_bone {
            for n in 1..=32 {
                let mut name = loc.bone_name.clone();
                name.extend_from_slice(format!("{n:02}").as_bytes());
                match skeleton.bone(&name).and_then(|i| bones.get(i)) {
                    Some(m) => found.push([m[0][3], m[1][3], m[2][3]]),
                    None => break,
                }
            }
        } else if let Some(m) = skeleton.bone(&loc.bone_name).and_then(|i| bones.get(i)) {
            found.push([m[0][3], m[1][3], m[2][3]]);
        }
        self.bones = bones;
        match found.len() {
            0 => loc.loc,
            1 => found[0],
            n => found[self.particles.rng.int(0, n as i32 - 1) as usize],
        }
    }
}

impl Effects {
    /// The object's shown model's pristine (unanimated) bone `name`, in
    /// the object's space.
    pub(super) fn pristine_bone_local(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        index: usize,
        name: &[u8],
    ) -> Option<[f32; 3]> {
        let o = &list.objects[index];
        let anim = animator.object(o.id)?;
        let (module, model, state) =
            anim.modules
                .iter()
                .enumerate()
                .find_map(|(i, m)| match (m.shown, m.state) {
                    (Shown::Model(model), Some(state)) => Some((i, model, state)),
                    _ => None,
                })?;
        let root = model_root(list, ctx, library, index, module, state);
        let skeleton = library.skeleton(model);
        let bone = skeleton.bone(name)?;
        let mut bones = std::mem::take(&mut self.bones);
        bones.clear();
        skeleton.pose(&root, None, &[], &mut bones);
        let world = bones.get(bone).map(|m| [m[0][3], m[1][3], m[2][3]]);
        self.bones = bones;
        // Back through the object's rotation and position.
        let rows = object_rows(list, index);
        world.map(|w| {
            let d = [0, 1, 2].map(|i| w[i] - rows[i][3]);
            [0, 1, 2].map(|c| rows[0][c] * d[0] + rows[1][c] * d[1] + rows[2][c] * d[2])
        })
    }

    /// A bone of the object's drawn model as it is now posed, in the
    /// world (`getCurrentClientBonePositions`, `convertBonePosToWorldPos`).
    pub(super) fn posed_bone(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        index: usize,
        name: &[u8],
    ) -> Option<[f32; 3]> {
        let o = &list.objects[index];
        let anim = animator.object(o.id)?;
        // `Drawable::getCurrentClientBonePositions`: the first draw module
        // whose model has the bone.
        for (module, m) in anim.modules.iter().enumerate() {
            let (Shown::Model(model), Some(state)) = (m.shown, m.state) else {
                continue;
            };
            let Some(bone) = library.skeleton(model).bone(name) else {
                continue;
            };
            let root = model_root(list, ctx, library, index, module, state);
            let mut bones = std::mem::take(&mut self.bones);
            pose_module(
                list, ctx, library, animator, index, module, &root, &mut bones,
            );
            let at = bones.get(bone).map(|m| [m[0][3], m[1][3], m[2][3]]);
            self.bones = bones;
            return at;
        }
        None
    }
}

#[cfg(test)]
mod pose_tests {
    use super::*;
    use crate::models::Skeleton;

    /// A tank whose muzzle bone hangs off its turret: a weapon's fire list
    /// plays at the muzzle with the turret turned to the logic's angle
    /// (the controlled bone `Get_Bone_Transform` includes), not at the
    /// muzzle of the unturned model, ahead of the hull.
    #[test]
    fn a_muzzle_on_a_turret_follows_the_turrets_angle() {
        let translate = |x: f32, y: f32, z: f32| -> Rows {
            [[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]]
        };
        let skeleton = Skeleton {
            parents: vec![None, Some(0), Some(1)],
            base: vec![
                translate(0.0, 0.0, 0.0),
                translate(0.0, 0.0, 10.0),
                translate(20.0, 0.0, 0.0),
            ],
            names: vec![b"root".to_vec(), b"turret".to_vec(), b"muzzle".to_vec()],
        };
        let mut name_keys = oxide_hour_core::name_key::NameKeyGenerator::default();
        let mut info = ModelConditionInfo::default();
        info.turrets[0].angle_key = name_keys.name_to_key(b"turret");
        let root = translate(100.0, 50.0, 0.0);
        let angles = [(std::f32::consts::FRAC_PI_2, 0.0), (0.0, 0.0)];
        let mut bones = Vec::new();
        pose_with_turrets(
            &skeleton,
            Some(&info),
            &name_keys,
            angles,
            &root,
            None,
            &mut bones,
        );
        let at = [bones[2][0][3], bones[2][1][3], bones[2][2][3]];
        assert!((at[0] - 100.0).abs() < 1e-4, "{at:?}");
        assert!((at[1] - 70.0).abs() < 1e-4, "{at:?}");
        assert!((at[2] - 10.0).abs() < 1e-4, "{at:?}");
        // Without a turret state the muzzle stays ahead of the hull.
        pose_with_turrets(&skeleton, None, &name_keys, angles, &root, None, &mut bones);
        assert!((bones[2][0][3] - 120.0).abs() < 1e-4);
    }
}

/// One draw of `calcPhysicsXformWheels`' airborne count: `state` is
/// (`m_framesAirborneCounter`, `m_framesAirborne`). An airborne draw
/// counts and clears the landing; a grounded one takes the count as the
/// landing's (0 after the first grounded draw).
pub(super) fn wheels_airborne_draw(state: &mut (u32, u32), airborne: bool) {
    let (counter, frames) = state;
    if airborne {
        *frames = 0;
        *counter += 1;
    } else {
        *frames = std::mem::take(counter);
    }
}

/// `locomotor->hasSuspension()` for the current locomotor of an object
/// whose appearance `calcPhysicsXform` gives the wheels' physics
/// (`LOCO_WHEELS_FOUR`, `LOCO_MOTORCYCLE`).
pub(super) fn suspended_wheels(
    o: &oxide_hour_logic::object::Object,
    ctx: &NewObjectContext<'_>,
) -> bool {
    use oxide_hour_data::locomotor::APPEARANCE_NAMES;
    let Some(ai) = o.modules.iter().rev().find_map(|m| match &m.state {
        ModuleState::Ai(ai) => Some(ai),
        _ => None,
    }) else {
        return false;
    };
    let Some(locomotor) = ai
        .current_locomotor
        .and_then(|i| ai.locomotor_set.locomotors.get(i))
    else {
        return false;
    };
    let Some(t) = ctx.locomotors.templates.get(&locomotor.template) else {
        return false;
    };
    matches!(
        APPEARANCE_NAMES.get(t.appearance).copied(),
        Some("FOUR_WHEELS" | "MOTORCYCLE")
    ) && t.has_suspension
}

#[cfg(test)]
mod wheel_tests {
    use super::wheels_airborne_draw;

    /// A truck lands with the count of its airborne draws for that one
    /// draw, which the next grounded draw clears.
    #[test]
    fn a_landing_holds_its_airborne_draws_for_one_draw() {
        let mut state = (0, 0);
        for _ in 0..5 {
            wheels_airborne_draw(&mut state, true);
            assert_eq!(state.1, 0);
        }
        wheels_airborne_draw(&mut state, false);
        assert_eq!(state, (0, 5));
        wheels_airborne_draw(&mut state, false);
        assert_eq!(state, (0, 0));
    }
}
