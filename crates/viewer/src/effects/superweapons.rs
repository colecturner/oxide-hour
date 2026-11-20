//! Effects the logic leaves to the client, timed by its state: missile
//! launches, launcher doors, neutron blasts and aircraft crashes
//! ([`superweapon_effects`]), and the particle uplink cannon's client side
//! (`ParticleUplinkCannonUpdate`): its node flares, connector beams,
//! orbital and ground beams and launch pulses, following the logic's
//! status.

use super::*;

/// What [`superweapon_effects`] has played for an object.
#[derive(Debug, Clone, Default)]
pub(super) struct SuperweaponSeen {
    /// `NeutronMissileUpdate::doLaunch`'s first pass (`m_isLaunched`).
    pub(super) launched: bool,
    /// Its ignition (`m_isArmed`).
    pub(super) armed: bool,
    /// `NeutronMissileSlowDeathBehavior`'s scorch.
    pub(super) blast_scorch: bool,
    /// `MissileLauncherBuildingUpdate`'s door state when last seen.
    pub(super) door: Option<DoorState>,
    /// A jet's or helicopter's slow death begun (its initial FX, or the
    /// helicopter's smoke).
    pub(super) crash_begun: bool,
    /// `JetSlowDeathBehavior::m_timerDeathFrame` seen set, so its clearing
    /// is the secondary FX: the frame it falls due and the FX.
    pub(super) jet_secondary_due: Option<(u32, Option<NameKey>)>,
    /// The helicopter's blade countdown seen running.
    pub(super) blade_due: bool,
    /// On the ground (`m_timerOnGroundFrame`, `m_hitGroundFrame`): the
    /// hit-ground FX played, and the final blow-up FX due when the slow
    /// death destroys the object.
    pub(super) final_fx: Option<Option<NameKey>>,
    /// `FirestormDynamicGeometryInfoUpdate`'s `m_effectsFired`, its
    /// `m_myParticleSystemID`s still found, and `m_scorchPlaced`.
    pub(super) firestorm_fired: bool,
    pub(super) firestorm_systems: Vec<u32>,
    pub(super) firestorm_scorch: bool,
}

/// `SlowDeathBehavior`'s `SLOW_DEATH_ACTIVATED` flag (slow_death.rs).
pub(super) const SLOW_DEATH_ACTIVATED: u32 = 1 << 0;

impl Effects {
    /// `ParticleUplinkCannonUpdate`'s orbital beam (`ParticleBeamLaser`)
    /// while the logic says it exists: from 500 above the current target
    /// down to it (`initLaser` with no parent, each frame), as wide as the
    /// logic's copy of `LaserUpdate`'s widening or decaying scalar. With
    /// no parent its flares always start, and they follow both ends.
    pub(super) fn update_uplink_beams(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
    ) {
        let mut seen = Vec::new();
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            for m in &o.modules {
                let (ModuleState::Uplink(u), ModuleKind::Behavior(b)) = (&m.state, m.kind) else {
                    continue;
                };
                if !u.beam_exists {
                    continue;
                }
                let ModuleData::ParticleUplinkCannonUpdate(d) = behavior_data(ctx, o.template, b)
                else {
                    continue;
                };
                let Some(plan) = ctx.things.find_index(&d.particle_beam_laser_name) else {
                    continue;
                };
                let Some((update, draw)) = laser_data(ctx, plan) else {
                    continue;
                };
                let end = u.current_target_position;
                let start = [end[0], end[1], end[2] + 500.0];
                seen.push(o.id);
                if !self.uplink_beams.contains_key(&o.id) {
                    let texture = library.texture(fs, &draw.texture_name);
                    let aspect = texture
                        .and_then(|t| library.texture_aspect(t))
                        .unwrap_or(1.0);
                    let systems = self.laser_systems(update, start, end);
                    self.uplink_beams.insert(
                        o.id,
                        Laser {
                            object: o.id,
                            template: plan,
                            parent: None,
                            bone: Vec::new(),
                            start,
                            end,
                            systems,
                            texture,
                            aspect,
                            width_scale: u.laser_width_scalar,
                            widen: None,
                            decay: None,
                        },
                    );
                }
                let beam = self.uplink_beams.get_mut(&o.id).expect("beam");
                beam.start = start;
                beam.end = end;
                beam.width_scale = u.laser_width_scalar;
                let ends = [start, end];
                for (&s, at) in beam.systems.iter().zip(ends) {
                    self.particles.set_position(s, at);
                }
                break;
            }
        }
        let gone: Vec<ObjectId> = self
            .uplink_beams
            .keys()
            .filter(|id| !seen.contains(id))
            .copied()
            .collect();
        for id in gone {
            let beam = self.uplink_beams.remove(&id).expect("beam");
            for s in beam.systems {
                self.particles.destroy(s);
            }
        }
    }
}

/// The client calls the superweapons' own modules and the aircraft crashes
/// make, timed by their logic state (the logic leaves them to the client):
///
/// - `NeutronMissileUpdate::doLaunch`: `LaunchFX` on the object the first
///   pass, then `IgnitionFX` and the firing weapon's `ProjectileExhaust`
///   (for the launcher's veterancy) attached as it arms;
/// - `NeutronMissileSlowDeathBehavior`: `doBlast`'s one `SCORCH_1` of
///   `ScorchMarkSize` at the missile once a blast hurts (its activation's
///   `FXList` is the logic's [`FxEvent::Fx`]);
/// - `MissileLauncherBuildingUpdate::switchToState`: each door state's FX
///   at the building;
/// - `JetSlowDeathBehavior`: `FXInitialDeath` as the slow death begins,
///   `FXHitGround` as it lands, `FXSecondary` as its timer clears and
///   `FXFinalBlowUp` as the crash destroys it (its `FXOnGroundDeath`, for
///   a jet killed on the ground and destroyed at once, is not played);
/// - `HelicopterSlowDeathBehavior`: the attached smoke as it begins,
///   `FXBlade` at the blade bone as the blade flies off, `FXHitGround` and
///   `FXFinalBlowUp` likewise.
///
/// An object first seen in a later state plays nothing for the states it
/// has passed, but a door is only followed from its first sight.
#[allow(clippy::too_many_arguments)]
pub(super) fn superweapon_effects(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    (index, rows): (usize, Rows),
    seen: &mut SuperweaponSeen,
    particles: &mut ParticleSystems,
    scorches: &mut Scorches,
    (queued, bone_calls): (&mut Vec<Queued>, &mut Vec<BoneCall>),
) {
    let o = &list.objects[index];
    for m in &o.modules {
        let ModuleKind::Behavior(b) = m.kind else {
            continue;
        };
        match (&m.state, behavior_data(ctx, o.template, b)) {
            (ModuleState::NeutronMissile(n), ModuleData::NeutronMissileUpdate(d)) => {
                if n.is_launched && !seen.launched {
                    seen.launched = true;
                    if d.launch_fx.is_some() {
                        queued.push((d.launch_fx, o.position, Some(rows), Some(index), None));
                    }
                }
                if n.is_armed && !seen.armed {
                    seen.armed = true;
                    if d.ignition_fx.is_some() {
                        queued.push((d.ignition_fx, o.position, Some(rows), Some(index), None));
                    }
                    if let Some(template) = neutron_exhaust(list, ctx, o.template, n.launcher)
                        .and_then(|name| particles.find(name))
                    {
                        let sys = particles.create(template);
                        particles.attach(sys, Attach::Object(o.id));
                    }
                }
            }
            (ModuleState::SlowDeath(s), ModuleData::NeutronMissileSlowDeath(d)) => {
                // The activation's `FXList` is the logic's event.
                let n = &s.neutron_missile;
                if n.scorch_placed && !seen.blast_scorch {
                    seen.blast_scorch = true;
                    scorches.add(o.position, d.scorch_size, 0);
                }
            }
            (ModuleState::MissileLauncher(s), ModuleData::MissileLauncherBuildingUpdate(d)) => {
                let door = s.door_state;
                if seen.door.is_some_and(|was| was != door) {
                    let fx = match door {
                        DoorState::Closed => d.closed_fx,
                        DoorState::Opening => d.opening_fx,
                        DoorState::Open => d.open_fx,
                        DoorState::WaitingToClose => d.waiting_to_close_fx,
                        DoorState::Closing => d.closing_fx,
                    };
                    if fx.is_some() {
                        queued.push((fx, o.position, None, None, None));
                    }
                }
                seen.door = Some(door);
            }
            (ModuleState::SlowDeath(s), ModuleData::JetSlowDeath(d)) => {
                if s.flags & SLOW_DEATH_ACTIVATED == 0 {
                    continue;
                }
                let jet = &s.jet;
                let at = (o.position, Some(rows), Some(index), None);
                if !seen.crash_begun {
                    seen.crash_begun = true;
                    // `beginSlowDeath`'s `m_fxInitialDeath`.
                    if d.fx_initial_death.is_some() {
                        queued.push((d.fx_initial_death, at.0, at.1, at.2, at.3));
                    }
                }
                if jet.timer_on_ground_frame != 0 && seen.final_fx.is_none() {
                    seen.final_fx = Some(d.fx_final_blow_up);
                    if d.fx_hit_ground.is_some() {
                        queued.push((d.fx_hit_ground, at.0, at.1, at.2, at.3));
                    }
                }
                if jet.timer_death_frame != 0 {
                    seen.jet_secondary_due = Some((
                        jet.timer_death_frame
                            .wrapping_add(d.delay_secondary_from_initial_death),
                        d.fx_secondary,
                    ));
                } else if seen.jet_secondary_due.take().is_some() && d.fx_secondary.is_some() {
                    queued.push((d.fx_secondary, at.0, at.1, at.2, at.3));
                }
            }
            (
                ModuleState::DynamicGeometry(g),
                ModuleData::FirestormDynamicGeometryInfoUpdate(d),
            ) => {
                // Nothing until the starting delay has run out.
                if !g.started {
                    continue;
                }
                if !seen.firestorm_fired {
                    seen.firestorm_fired = true;
                    // On the ground, raised by ParticleOffsetZ so flat
                    // particles do not pop through the terrain.
                    let [x, y, _] = o.position;
                    let z =
                        d.particle_offset_z + ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
                    for name in d.particle_system.iter().filter(|n| !n.is_empty()) {
                        if let Some(template) = particles.find(name) {
                            let sys = particles.create(template);
                            particles.set_position(sys, [x, y, z]);
                            seen.firestorm_systems.push(sys);
                        }
                    }
                    if d.fx_list.is_some() {
                        queued.push((d.fx_list, o.position, Some(rows), Some(index), None));
                    }
                }
                // The running systems' volumes follow the geometry's major
                // radius; one not found stops being looked for.
                let radius = o.geometry.major_radius;
                seen.firestorm_systems
                    .retain(|&sys| particles.set_emission_volume_radius(sys, radius));
                // A scorch as it first runs backward.
                if g.switched_directions && !seen.firestorm_scorch {
                    seen.firestorm_scorch = true;
                    scorches.add(o.position, d.scorch_size, 0);
                }
            }
            (ModuleState::SlowDeath(s), ModuleData::HelicopterSlowDeath(d)) => {
                if s.flags & SLOW_DEATH_ACTIVATED == 0 {
                    continue;
                }
                let copter = &s.helicopter;
                if !seen.crash_begun {
                    seen.crash_begun = true;
                    bone_calls.push(BoneCall::HelicopterSmoke(index));
                }
                // The blade goes as its countdown reaches 0, in the air.
                if copter.hit_ground_frame == 0 {
                    if copter.blade_fly_off_frame > 0 {
                        seen.blade_due = true;
                    } else if std::mem::take(&mut seen.blade_due) {
                        bone_calls.push(BoneCall::HelicopterBlade(index));
                    }
                }
                if copter.hit_ground_frame != 0 && seen.final_fx.is_none() {
                    seen.final_fx = Some(d.fx_final_blow_up);
                    if d.fx_hit_ground.is_some() {
                        queued.push((d.fx_hit_ground, o.position, Some(rows), Some(index), None));
                    }
                }
            }
            _ => {}
        }
    }
}

/// `Weapon::fireWeaponTemplate`'s `exhaustSysOverride` for a neutron
/// missile: the `ProjectileExhaust` (for the launcher's veterancy) of the
/// launcher's weapon that throws this missile's template.
pub(super) fn neutron_exhaust<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    missile_template: usize,
    launcher: ObjectId,
) -> Option<&'a [u8]> {
    let launcher = &list.objects[list.find(launcher)?];
    let name = &ctx.things.templates[missile_template].name;
    launcher
        .weapon_set
        .weapons
        .iter()
        .flatten()
        .filter_map(|w| ctx.weapons.get(w.template))
        .find(|w| w.projectile_name.eq_ignore_ascii_case(name))
        .and_then(|w| w.projectile_exhausts.get(launcher.veterancy_level))
        .map(Vec::as_slice)
        .filter(|name| !name.is_empty())
}

pub(super) fn behavior_data<'a>(
    ctx: &NewObjectContext<'a>,
    template: usize,
    behavior: usize,
) -> &'a ModuleData {
    let nugget = &ctx.things.templates[template].behavior_modules[behavior];
    &ctx.things.module_data[nugget.data].data
}

impl Effects {
    /// `ParticleUplinkCannonUpdate`'s client effects: a change of the
    /// logic's status remakes them (`setClientStatus`); they go while the
    /// cannon is not clear to the viewer and come back when it is again
    /// (`revealThisFrame`); a gone cannon takes them.
    pub(super) fn update_uplink_clients(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        animator: &Animator,
    ) {
        let mut seen = Vec::new();
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            for m in &o.modules {
                let (ModuleState::Uplink(u), ModuleKind::Behavior(b)) = (&m.state, m.kind) else {
                    continue;
                };
                let ModuleData::ParticleUplinkCannonUpdate(d) = behavior_data(ctx, o.template, b)
                else {
                    continue;
                };
                seen.push(o.id);
                let mut c = self.uplinks.remove(&o.id).unwrap_or_default();
                if !c.invalid && u.status != c.status {
                    let at = (index, d);
                    self.set_client_status(
                        list, ctx, fs, library, animator, at, &mut c, u.status, false,
                    );
                }
                c.status = u.status;
                if let (false, Some(player)) = (c.invalid, self.local_player) {
                    let shrouded = !clear_for(list, ctx, index, player);
                    if shrouded {
                        self.remove_uplink_effects(&mut c);
                    } else if c.shrouded != shrouded {
                        let at = (index, d);
                        self.set_client_status(
                            list, ctx, fs, library, animator, at, &mut c, u.status, true,
                        );
                    }
                    c.shrouded = shrouded;
                }
                for l in &mut c.lasers {
                    l.client_update(ctx.frame);
                }
                self.uplink_pulse_fx(list, ctx, library, animator, (index, d), u, &mut c);
                self.uplinks.insert(o.id, c);
                break;
            }
        }
        let gone: Vec<ObjectId> = self
            .uplinks
            .keys()
            .filter(|id| !seen.contains(id))
            .copied()
            .collect();
        for id in gone {
            let mut c = self.uplinks.remove(&id).expect("uplink");
            self.remove_uplink_effects(&mut c);
        }
    }

    /// `ParticleUplinkCannonUpdate::update`'s client calls, timed by the
    /// logic's counters: each scorch mark the orbital beam makes
    /// (`m_scorchMarksMade`) is a `SCORCH_1`..`SCORCH_4` scorch of the
    /// beam's current radius times `ScorchMarkScalar` and a `GroundHitFX`
    /// at the target; each refresh of the launch timer while firing
    /// (`m_nextLaunchFXFrame`) is a `BeamLaunchFX` at the laser origin
    /// (the fire bone, else the object). A cannon first seen mid-fire
    /// starts counting from there.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn uplink_pulse_fx(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        (index, d): (usize, &ParticleUplinkCannonUpdateModuleData),
        u: &oxide_hour_logic::particle_uplink::Uplink,
        c: &mut UplinkClient,
    ) {
        let made = u.scorch_marks_made;
        let new_marks = match c.scorch_marks_made {
            // The count restarts at each firing.
            Some(seen) if made < seen => made,
            Some(seen) => made - seen,
            None => 0,
        };
        c.scorch_marks_made = Some(made);
        if new_marks > 0 {
            let radius = ctx
                .things
                .find_index(&d.particle_beam_laser_name)
                .and_then(|t| laser_data(ctx, t))
                .map_or(0.0, |(_, draw)| draw.outer_beam_width * 0.5)
                * u.laser_width_scalar
                * d.scorch_mark_scalar;
            let at = u.current_target_position;
            for _ in 0..new_marks.min(MAX_PULSES_A_DRAW) {
                let kind = self.particles.rng.int(0, 3);
                self.scorches.add(at, radius, kind);
                self.do_fx(
                    list,
                    ctx,
                    library,
                    animator,
                    d.ground_hit_fx,
                    (at, None),
                    None,
                    0,
                );
            }
        }
        let launch = u.next_launch_fx_frame;
        let refreshed = c.launch_fx_frame.is_some_and(|f| f != launch);
        c.launch_fx_frame = Some(launch);
        if refreshed && u.status == UplinkStatus::Firing {
            let origin = c.up.map_or(list.objects[index].position, |up| up.1);
            self.do_fx(
                list,
                ctx,
                library,
                animator,
                d.beam_launch_fx,
                (origin, None),
                None,
                0,
            );
        }
    }

    /// `removeAllEffects`: the node, connector and base flares and the
    /// connector and ground-to-orbit beams (not the orbital beam).
    pub(super) fn remove_uplink_effects(&mut self, c: &mut UplinkClient) {
        for s in c.systems.drain(..) {
            self.particles.destroy(s);
        }
        for l in c.lasers.drain(..) {
            for s in l.systems {
                self.particles.destroy(s);
            }
        }
    }

    /// `setClientStatus`: caches the outer nodes' places once (no full set
    /// of them makes the cannon's settings invalid), removes everything
    /// and makes the new status's effects.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn set_client_status(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        animator: &Animator,
        (index, d): (usize, &ParticleUplinkCannonUpdateModuleData),
        c: &mut UplinkClient,
        status: UplinkStatus,
        reveal: bool,
    ) {
        if c.nodes.is_none() {
            let nodes = self.uplink_nodes(list, ctx, library, animator, index, d);
            if nodes.len() != d.outer_effect_num_bones as usize {
                c.invalid = true;
                return;
            }
            c.nodes = Some(nodes);
        }
        self.remove_uplink_effects(c);
        // `m_connectorNodePosition` and `m_laserOriginPosition` until
        // `createConnectorLasers` first caches the bones: the object's
        // place (`onObjectCreated`). A cannon fired at once (a script, an
        // instant special power) makes its ground-to-orbit beam first.
        let here = list.objects[index].position;
        let up = |c: &UplinkClient| c.up.unwrap_or((here, here));
        use Intensity::*;
        use UplinkStatus::*;
        let grow = d.width_grow_frames;
        match status {
            Charging => self.outer_flares(c, d, Light),
            Preparing => self.outer_flares(c, d, Medium),
            AlmostReady | ReadyToFire => {
                self.outer_flares(c, d, Medium);
                self.connector_lasers(list, ctx, fs, library, animator, index, d, c, Medium);
                self.connector_flare(c, d, Medium, up(c).0);
                if status == ReadyToFire {
                    self.base_flare(c, d, Light, up(c).1);
                }
            }
            Firing => {
                let frames = if reveal { 0 } else { grow };
                self.ground_to_orbit(ctx, fs, library, d, c, frames, up(c).1);
                self.outer_flares(c, d, Intense);
                self.connector_lasers(list, ctx, fs, library, animator, index, d, c, Intense);
                self.connector_flare(c, d, Intense, up(c).0);
                self.base_flare(c, d, Intense, up(c).1);
            }
            Postfire => {
                self.outer_flares(c, d, Medium);
                self.connector_lasers(list, ctx, fs, library, animator, index, d, c, Medium);
                self.connector_flare(c, d, Medium, up(c).0);
                self.base_flare(c, d, Medium, up(c).1);
                self.ground_to_orbit(ctx, fs, library, d, c, 0, up(c).1);
                // `setDecayFrames`: none when revealed this frame.
                if let (false, true, Some(beam)) = (reveal, grow > 0, c.lasers.last_mut()) {
                    beam.decay = Some((ctx.frame, ctx.frame + grow));
                    beam.width_scale = 1.0;
                }
            }
            Idle | Prefire | Packing => {}
        }
    }

    /// `calculateDefaultInformation`: the outer nodes
    /// (`OuterEffectBoneName01`..), the drawn model's bones without
    /// animation, in the world.
    pub(super) fn uplink_nodes(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        index: usize,
        d: &ParticleUplinkCannonUpdateModuleData,
    ) -> Vec<Rows> {
        let o = &list.objects[index];
        let Some(anim) = animator.object(o.id) else {
            return Vec::new();
        };
        // `getMultiLogicalBonePosition` asks the drawable's modules in
        // turn (`getPristineBonePositions`): the first model with the
        // first outer bone.
        let mut first = d.outer_effect_base_bone_name.clone();
        first.extend_from_slice(b"01");
        let Some((module, model, state)) =
            anim.modules
                .iter()
                .enumerate()
                .find_map(|(i, m)| match (m.shown, m.state) {
                    (Shown::Model(model), Some(state))
                        if library.skeleton(model).bone(&first).is_some() =>
                    {
                        Some((i, model, state))
                    }
                    _ => None,
                })
        else {
            return Vec::new();
        };
        let root = model_root(list, ctx, library, index, module, state);
        let s = asset_scale(ctx, o.template);
        let skeleton = library.skeleton(model);
        let mut bones = std::mem::take(&mut self.bones);
        bones.clear();
        skeleton.pose(&root, None, &[], &mut bones);
        let mut out = Vec::new();
        for n in 1..=d.outer_effect_num_bones {
            let mut name = d.outer_effect_base_bone_name.clone();
            name.extend_from_slice(format!("{n:02}").as_bytes());
            match skeleton.bone(&name).and_then(|i| bones.get(i)) {
                Some(m) => out.push(unscaled(*m, s)),
                None => break,
            }
        }
        self.bones = bones;
        out
    }

    /// Each particle uplink cannon's client beams (connectors and the
    /// ground-to-orbit beam) as start and end points, for the draw checks.
    pub(crate) fn uplink_lasers(&self) -> Vec<UplinkBeams> {
        let mut out: Vec<_> = self
            .uplinks
            .iter()
            .map(|(&id, c)| (id, c.lasers.iter().map(|l| (l.start, l.end)).collect()))
            .collect();
        out.sort_by_key(|(id, _)| *id);
        out
    }

    /// `createOuterNodeParticleSystems`: a flare at each outer node, turned
    /// as it is.
    pub(super) fn outer_flares(
        &mut self,
        c: &mut UplinkClient,
        d: &ParticleUplinkCannonUpdateModuleData,
        intensity: Intensity,
    ) {
        let name = match intensity {
            Intensity::Light => &d.outer_nodes_light_flare_particle_system_name,
            Intensity::Medium => &d.outer_nodes_medium_flare_particle_system_name,
            Intensity::Intense => &d.outer_nodes_intense_flare_particle_system_name,
        };
        let Some(template) = self.particles.find(name) else {
            return;
        };
        for node in c.nodes.clone().unwrap_or_default() {
            let sys = self.particles.create(template);
            self.particles
                .set_position(sys, [node[0][3], node[1][3], node[2][3]]);
            self.particles.set_local_transform(sys, node);
            c.systems.push(sys);
        }
    }

    /// `createConnectorLasers`: once, the connector's and the fire bone's
    /// places as the model now poses them (`calculateUpBonePositions`,
    /// which looks for the fire bone only with a connector bone named);
    /// then a beam from each outer node to the connector.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn connector_lasers(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        animator: &Animator,
        index: usize,
        d: &ParticleUplinkCannonUpdateModuleData,
        c: &mut UplinkClient,
        intensity: Intensity,
    ) {
        if c.up.is_none() {
            // `m_connectorNodePosition` and `m_laserOriginPosition` start
            // at the object (`onObjectCreated`), and keep it for a bone the
            // drawable lacks. At the world origin, as before, every
            // connector beam ran from the dish across the map to (0, 0).
            let here = list.objects[index].position;
            let mut up = (here, here);
            if !d.connector_bone_name.is_empty() {
                let at = |e: &mut Self, name: &[u8]| {
                    e.posed_bone(list, ctx, library, animator, index, name)
                };
                if let Some(p) = at(self, &d.connector_bone_name) {
                    up.0 = p;
                }
                if let Some(p) = at(self, &d.fire_bone_name) {
                    up.1 = p;
                }
            }
            c.up = Some(up);
        }
        let name = match intensity {
            Intensity::Light => return,
            Intensity::Medium => &d.connector_medium_laser_name,
            Intensity::Intense => &d.connector_intense_laser_name,
        };
        let connector = c.up.expect("cached").0;
        for node in c.nodes.clone().unwrap_or_default() {
            let start = [node[0][3], node[1][3], node[2][3]];
            if let Some(l) = self.free_laser(ctx, fs, library, name, start, connector) {
                c.lasers.push(l);
            }
        }
    }

    /// `createConnectorFlare`: at the connector.
    pub(super) fn connector_flare(
        &mut self,
        c: &mut UplinkClient,
        d: &ParticleUplinkCannonUpdateModuleData,
        intensity: Intensity,
        at: [f32; 3],
    ) {
        let name = match intensity {
            Intensity::Light => return,
            Intensity::Medium => &d.connector_medium_flare_particle_system_name,
            Intensity::Intense => &d.connector_intense_flare_particle_system_name,
        };
        self.flare(c, name, at);
    }

    /// `createLaserBaseFlare`: at the fire bone.
    pub(super) fn base_flare(
        &mut self,
        c: &mut UplinkClient,
        d: &ParticleUplinkCannonUpdateModuleData,
        intensity: Intensity,
        at: [f32; 3],
    ) {
        let name = match intensity {
            Intensity::Light => &d.laser_base_light_flare_particle_system_name,
            Intensity::Medium => &d.laser_base_medium_flare_particle_system_name,
            Intensity::Intense => &d.laser_base_intense_flare_particle_system_name,
        };
        self.flare(c, name, at);
    }

    pub(super) fn flare(&mut self, c: &mut UplinkClient, name: &[u8], at: [f32; 3]) {
        if let Some(template) = self.particles.find(name) {
            let sys = self.particles.create(template);
            self.particles.set_position(sys, at);
            c.systems.push(sys);
        }
    }

    /// `createGroundToOrbitLaser`: the beam from the fire bone 500 up,
    /// widening over `frames`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ground_to_orbit(
        &mut self,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        d: &ParticleUplinkCannonUpdateModuleData,
        c: &mut UplinkClient,
        frames: u32,
        origin: [f32; 3],
    ) {
        let orbit = [origin[0], origin[1], origin[2] + 500.0];
        let name = &d.particle_beam_laser_name;
        if let Some(mut l) = self.free_laser(ctx, fs, library, name, origin, orbit) {
            if frames > 0 {
                l.widen = Some((ctx.frame, ctx.frame + frames));
                l.width_scale = 0.0;
            }
            c.lasers.push(l);
        }
    }
}

/// `IntensityTypes` (`IT_FINISH` makes nothing).
#[derive(Debug, Clone, Copy)]
pub(super) enum Intensity {
    Light,
    Medium,
    Intense,
}

/// A particle uplink cannon's client side.
#[derive(Debug, Default)]
pub(super) struct UplinkClient {
    pub(super) status: UplinkStatus,
    /// `m_clientShroudedLastFrame`.
    pub(super) shrouded: bool,
    /// `m_invalidSettings` from too few outer nodes.
    pub(super) invalid: bool,
    /// The outer nodes' transforms, cached once.
    pub(super) nodes: Option<Vec<Rows>>,
    /// The connector's and the fire bone's places, cached once.
    pub(super) up: Option<([f32; 3], [f32; 3])>,
    /// The flares.
    pub(super) systems: Vec<u32>,
    /// The connector beams and the ground-to-orbit beam.
    pub(super) lasers: Vec<Laser>,
    /// The logic's `m_scorchMarksMade` when last seen.
    pub(super) scorch_marks_made: Option<u32>,
    /// The logic's `m_nextLaunchFXFrame` when last seen.
    pub(super) launch_fx_frame: Option<u32>,
}
