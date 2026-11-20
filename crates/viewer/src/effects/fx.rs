//! Playing `FXList`s (`FXList::doFXPos`/`doFXObj`): their particle
//! system nuggets, a weapon's fire FX at its barrel, the lists the logic
//! recorded this frame, and tracers (`W3DTracerDraw`).

use super::*;

/// At most this many uplink scorch marks or ground hits play in one
/// draw, should the viewer have skipped logic frames.
pub(super) const MAX_PULSES_A_DRAW: u32 = 4;
/// Nested `FXListAtBonePos` lists stop here.
pub(super) const MAX_FX_DEPTH: u32 = 4;

impl Effects {
    /// `ParticleSystemFXNugget::reallyDoFX`.
    pub(super) fn particle_fx(
        &mut self,
        ctx: &NewObjectContext<'_>,
        p: &ParticleSystemFx,
        primary: [f32; 3],
        mtx: Option<&Rows>,
        attach_to: Option<ObjectId>,
    ) {
        let mut offset = [p.offset.x, p.offset.y, p.offset.z];
        if let Some(m) = mtx {
            offset =
                [0, 1, 2].map(|r| m[r][0] * offset[0] + m[r][1] * offset[1] + m[r][2] * offset[2]);
        }
        let Some(template) = self.particles.find(&p.name) else {
            return;
        };
        for _ in 0..p.count.max(0) {
            let sys = self.particles.create(template);
            self.played += 1;
            let radius = self.value(&p.radius);
            let angle = self.particles.rng.real(0.0, 2.0 * std::f32::consts::PI);
            let x = primary[0] + offset[0] + radius * angle.cos();
            let y = primary[1] + offset[1] + radius * angle.sin();
            let z = if p.create_at_ground_height {
                ctx.terrain.map_or(0.0, |t| t.ground_height(x, y))
            } else {
                primary[2] + offset[2] + self.value(&p.height)
            };
            if p.orient_to_object {
                if let Some(m) = mtx {
                    self.particles.set_local_transform(sys, *m);
                }
            }
            self.particles.rotate_local(sys, 0, p.rotate_x);
            self.particles.rotate_local(sys, 1, p.rotate_y);
            self.particles.rotate_local(sys, 2, p.rotate_z);
            match attach_to {
                Some(id) if p.attach_to_object => {
                    self.particles.attach(sys, Attach::Object(id));
                }
                _ => self.particles.set_position(sys, [x, y, z]),
            }
            let delay = self.value(&p.delay);
            if delay >= 0.0 {
                // ConvertDurationFromMsecsToFrames, rounded up.
                self.particles
                    .set_initial_delay(sys, (delay * 30.0 / 1000.0).ceil() as u32);
            }
        }
    }

    /// `FXList::doFXPos` (`object` is `None`) or `doFXObj`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn do_fx(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        fx: Option<NameKey>,
        at: ([f32; 3], Option<Rows>),
        object: Option<usize>,
        depth: u32,
    ) {
        let Some(fx_list) = fx.and_then(|k| ctx.fx_lists.lists.get(&k)) else {
            return;
        };
        #[cfg(test)]
        self.fx_log.extend(fx);
        let (pos, mtx) = at;
        if fx_trace() {
            let name = fx
                .and_then(|k| ctx.name_keys.key_to_name(k))
                .unwrap_or(b"?");
            eprintln!(
                "fx: frame {} {} at {pos:?}",
                ctx.frame,
                String::from_utf8_lossy(name)
            );
        }
        for nugget in &fx_list.nuggets {
            match nugget {
                FxNugget::ParticleSystem(p) => {
                    let attach = object.map(|o| list.objects[o].id);
                    self.particle_fx(ctx, p, pos, mtx.as_ref(), attach);
                }
                FxNugget::Tracer(t) => {
                    // `TracerFXNugget::doFXPos`: towards the victim.
                    let Some((victim, primary_speed)) = self.secondary else {
                        continue;
                    };
                    if t.probability <= self.particles.rng.real(0.0, 1.0) {
                        continue;
                    }
                    let d = [0, 1, 2].map(|i| victim[i] - pos[i]);
                    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    if dist <= 0.0 {
                        continue;
                    }
                    let speed = if t.speed == 0.0 {
                        primary_speed
                    } else {
                        t.speed
                    };
                    let to_go = dist - t.length;
                    let frames = if to_go >= 0.0 && speed >= 0.0 {
                        to_go / speed
                    } else {
                        1.0
                    };
                    let left = (frames * t.decay_at).ceil().max(0.0) as u32;
                    self.tracers.push(Tracer {
                        pos,
                        dir: d.map(|c| c / dist),
                        speed,
                        length: t.length,
                        width: t.width,
                        colour: [t.color.red, t.color.green, t.color.blue],
                        opacity: 1.0,
                        left,
                    });
                }
                FxNugget::TerrainScorch(t) => {
                    // `TerrainScorchFXNugget::doFXPos`: a random one of
                    // `SCORCH_1`..`SCORCH_4` unless given.
                    let kind = if t.scorch < 0 {
                        self.particles.rng.int(0, 3)
                    } else {
                        t.scorch
                    };
                    self.scorches.add(pos, t.radius, kind);
                }
                FxNugget::ViewShake(s) => {
                    // `ViewShakeFXNugget::doFXPos`: the tactical view's.
                    if let Some(shakes) = &mut self.shakes {
                        shakes.push((pos, s.shake));
                    }
                }
                FxNugget::FxListAtBonePos(b) if depth < MAX_FX_DEPTH => {
                    // doFXObj only: at each of the pristine model's bones.
                    let Some(object) = object else { continue };
                    let o = &list.objects[object];
                    let id = o.id;
                    let Some(anim) = animator.object(id) else {
                        continue;
                    };
                    let shown = anim
                        .modules
                        .iter()
                        .enumerate()
                        .find_map(|(i, m)| match m.shown {
                            Shown::Model(model) => Some((i, model, m.state)),
                            _ => None,
                        });
                    let Some((module, model, Some(state))) = shown else {
                        continue;
                    };
                    let root = model_root(list, ctx, library, object, module, state);
                    let s = asset_scale(ctx, o.template);
                    let skeleton = library.skeleton(model);
                    let mut bones = std::mem::take(&mut self.bones);
                    bones.clear();
                    skeleton.pose(&root, None, &[], &mut bones);
                    let mut found = Vec::new();
                    for n in 1..=99 {
                        let mut name = b.bone_name.clone();
                        name.extend_from_slice(format!("{n:02}").as_bytes());
                        match skeleton.bone(&name) {
                            Some(i) => found.push(bones[i]),
                            None => break,
                        }
                    }
                    if found.is_empty() {
                        if let Some(i) = skeleton.bone(&b.bone_name) {
                            found.push(bones[i]);
                        }
                    }
                    self.bones = bones;
                    for m in found {
                        let m = unscaled(m, s);
                        let p = [m[0][3], m[1][3], m[2][3]];
                        let mtx = b
                            .orient_to_bone
                            .then_some(m)
                            .or(Some(object_rows(list, object)));
                        self.do_fx(
                            list,
                            ctx,
                            library,
                            animator,
                            b.fx,
                            (p, mtx),
                            None,
                            depth + 1,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// Where `handleWeaponFireFX` plays a weapon's list on the firer: at
    /// its barrel's `WeaponFireFXBone` (the barrel that fired last), else
    /// (`W3DModelDraw` returning false) at the target for a contact weapon
    /// and the drawable otherwise, with the drawable's transform.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn weapon_fx_at(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        index: usize,
        slot: usize,
        contact: bool,
        target: [f32; 3],
    ) -> ([f32; 3], Option<Rows>) {
        let o = &list.objects[index];
        let rows = object_rows(list, index);
        let fallback = (if contact { target } else { o.position }, Some(rows));
        if o.contained_by.is_some() {
            return fallback;
        }
        let Some(anim) = animator.object(o.id) else {
            return fallback;
        };
        let barrel = o.weapon_set.weapons[slot]
            .as_ref()
            .map_or(0, |w| crate::visuals::fired_barrel(w, ctx));
        for (module, m) in anim.modules.iter().enumerate() {
            let (Shown::Model(model), Some(state)) = (m.shown, m.state) else {
                continue;
            };
            let Some(info) =
                library.state_info(crate::animate::drawn_template(list, index), module, state)
            else {
                continue;
            };
            let name = &info.weapon_fire_fx_bone[slot];
            if name.is_empty() {
                continue;
            }
            let Some(bone) = library.weapon_bone(model, name, barrel + 1) else {
                continue;
            };
            let root = model_root(list, ctx, library, index, module, state);
            let mut bones = std::mem::take(&mut self.bones);
            pose_module(
                list, ctx, library, animator, index, module, &root, &mut bones,
            );
            let at = bones.get(bone).map(|m| {
                let m = unscaled(*m, asset_scale(ctx, o.template));
                ([m[0][3], m[1][3], m[2][3]], Some(m))
            });
            self.bones = bones;
            if let Some(at) = at {
                return at;
            }
            break;
        }
        fallback
    }

    /// The lists the frame's record calls for, in its order: a weapon's
    /// fire or detonation list (`fireWeaponTemplate`), and the death,
    /// slow death and collapse lists the logic picked (`doFXObj` at the
    /// object, else `doFXPos`). A laser weapon's shot waits for its laser.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn recorded(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        queued: &mut Vec<Queued>,
    ) {
        for event in list.fx_events.iter() {
            match event {
                FxEvent::WeaponFx {
                    weapon,
                    fx,
                    source,
                    slot,
                    source_position,
                    target,
                    projectile_detonation,
                    hidden_when_stealthed,
                    player,
                } => {
                    let projectile_detonation = *projectile_detonation;
                    let Some(template) = ctx.weapons.get(*weapon) else {
                        continue;
                    };
                    let Some(fx) = *fx else { continue };
                    let found = list.find(*source);
                    // `getSuspendFXFrame`: the firing weapon's creation
                    // frame plus `SuspendFXDelay`. A weapon of the set was
                    // made when the set was; any other (a detonation's or
                    // another temporary weapon) is made as it fires.
                    if template.suspend_fx_delay > 0 {
                        let now = ctx.frame;
                        let made = found
                            .filter(|_| !projectile_detonation)
                            .and_then(|i| {
                                let o = &list.objects[i];
                                let w = o.weapon_set.weapons.get(*slot)?.as_ref()?;
                                (w.template == *weapon).then_some(o)
                            })
                            .map_or(now, |o| {
                                self.tracked
                                    .get(&o.id)
                                    .filter(|t| t.weapon_set.0 == o.weapon_set.set)
                                    .map_or(now, |t| t.weapon_set.1)
                            });
                        if now < made + template.suspend_fx_delay {
                            continue;
                        }
                    }
                    // A stealthed, undetected firer the viewer does not
                    // control shows nothing (but a mine, a disguised one or
                    // a weapon marked `PlayFXWhenStealthed`), as it was
                    // when it fired.
                    if *hidden_when_stealthed && self.local_player != Some(*player) {
                        continue;
                    }
                    let contact = is_contact_weapon(template.attack_range);
                    let at = match found {
                        Some(index) => self.weapon_fx_at(
                            list, ctx, library, animator, index, *slot, contact, *target,
                        ),
                        None => (if contact { *target } else { *source_position }, None),
                    };
                    let secondary = Some((*target, template.weapon_speed));
                    queued.push((Some(fx), at.0, at.1, None, secondary));
                }
                // Drawn from the slow death's state (`observe_modules`);
                // the event is for its sounds.
                FxEvent::Fx {
                    cause:
                        oxide_hour_logic::fx_events::FxCause::JetSlowDeath
                        | oxide_hour_logic::fx_events::FxCause::HelicopterSlowDeath,
                    ..
                } => {}
                FxEvent::Fx {
                    fx,
                    cause,
                    position,
                    orientation,
                    primary,
                    ..
                } => {
                    let Some(id) = *primary else {
                        queued.push((Some(*fx), *position, None, None, None));
                        continue;
                    };
                    if *cause == oxide_hour_logic::fx_events::FxCause::PropagandaPulse
                        && self.propaganda_pulse_hidden(list, ctx, id)
                    {
                        continue;
                    }
                    match list.find(id) {
                        Some(index) => {
                            let alive = list.objects[index].status & OBJECT_STATUS_DESTROYED == 0;
                            let mut rows = object_rows(list, index);
                            for (r, p) in rows.iter_mut().zip(position) {
                                r[3] = *p;
                            }
                            queued.push((
                                Some(*fx),
                                *position,
                                Some(rows),
                                alive.then_some(index),
                                None,
                            ));
                        }
                        None => {
                            let r = orientation_rotation(*orientation);
                            let rows = [0, 1, 2].map(|i| [r[i][0], r[i][1], r[i][2], position[i]]);
                            queued.push((Some(*fx), *position, Some(rows), None, None));
                        }
                    }
                }
                FxEvent::DamageFx { object, .. } => {
                    let Some(store) = self.damage_fxs.as_ref() else {
                        continue;
                    };
                    let fx = damage_fx_list(store, &mut self.damage_fx_throttle, event, ctx.frame);
                    let (Some(fx), Some(index)) = (fx, list.find(*object)) else {
                        continue;
                    };
                    let o = &list.objects[index];
                    let alive = o.status & OBJECT_STATUS_DESTROYED == 0;
                    let rows = object_rows(list, index);
                    queued.push((
                        Some(fx),
                        o.position,
                        Some(rows),
                        alive.then_some(index),
                        None,
                    ));
                }
                _ => {}
            }
        }
    }

    /// `PropagandaTowerBehavior::doScan`'s `doFX`: another player's tower
    /// plays no pulse while it, or the Overlord it rides, is stealthed and
    /// undetected ("so they don't give up their position").
    pub(super) fn propaganda_pulse_hidden(
        &self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        tower: ObjectId,
    ) -> bool {
        let Some(index) = list.find(tower) else {
            return false;
        };
        let o = &list.objects[index];
        if self.local_player == Some(owner(ctx, o)) {
            return false;
        }
        let hidden = |status: u128| {
            status & OBJECT_STATUS_STEALTHED != 0 && status & OBJECT_STATUS_DETECTED == 0
        };
        o.contained_by
            .is_some_and(|c| hidden(list.objects[c].status))
            || hidden(o.status)
    }
}

/// A list to play, where, with what transform, for which object.
pub(super) type Queued = (
    Option<NameKey>,
    [f32; 3],
    Option<Rows>,
    Option<usize>,
    Option<([f32; 3], f32)>,
);

/// `W3DTracerDraw`'s line (a `Line3DClass`): from its position `length`
/// along its direction, moving `speed` a frame, its opacity running down
/// to its expiration frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Tracer {
    pub pos: [f32; 3],
    pub dir: [f32; 3],
    pub speed: f32,
    pub length: f32,
    pub width: f32,
    pub colour: [f32; 3],
    pub opacity: f32,
    /// The frames left to its expiration date.
    pub left: u32,
}

impl Tracer {
    /// `doDrawModule` once a frame: the decay, then the move.
    pub(super) fn step(&mut self) {
        if self.left > 0 {
            self.opacity -= self.opacity / self.left as f32;
        }
        for (p, d) in self.pos.iter_mut().zip(self.dir) {
            *p += d * self.speed;
        }
    }

    /// The line's ends.
    pub fn ends(&self) -> ([f32; 3], [f32; 3]) {
        let b = [0, 1, 2].map(|i| self.pos[i] + self.dir[i] * self.length);
        (self.pos, b)
    }
}

/// `WeaponTemplate::isContactWeapon` (`RATIONALIZE_ATTACK_RANGE`): its
/// range, less a quarter cell, is under a cell.
pub(super) fn is_contact_weapon(attack_range: f32) -> bool {
    const PATHFIND_CELL_SIZE_F: f32 = 10.0;
    attack_range - PATHFIND_CELL_SIZE_F * 0.25 < PATHFIND_CELL_SIZE_F
}
