//! Effects that follow an object's body and draw state: each draw state's
//! `ParticleSysBone`s, the damage-state transitions' FX lists and
//! particle systems (`TransitionDamageFX`), the burning body's systems,
//! and a structure's collapse (`StructureCollapseUpdate`).

use super::*;

/// `BoneFXUpdate`'s particle system slots, the client's half of the
/// module: the logic keeps the FX list and OCL timers, while these
/// (`m_nextParticleSystemFrame`) draw their delays from the client stream
/// (`gameClientDelay`). They start with the module's first update and
/// restart with each body damage state, which also kills the systems made
/// (`killRunningParticleSystems`, `m_particleSystemIDs`).
#[derive(Debug, Clone)]
pub(super) struct BoneFxClient {
    pub(super) body_state: usize,
    pub(super) next: [i32; oxide_hour_data::module::BONE_FX_MAX_BONES],
    pub(super) systems: Vec<u32>,
}

/// The state `ActiveBody`'s calls to `updateBodyParticleSystems` follow,
/// as last seen, and the systems the last call made.
#[derive(Debug, Clone, Default)]
pub(super) struct BodyEval {
    /// The body's damage state.
    pub(super) damage: u8,
    /// `OBJECT_STATUS_AFLAME` (`setAflame`).
    pub(super) aflame: bool,
    /// `OBJECT_STATUS_UNDER_CONSTRUCTION`.
    pub(super) under_construction: bool,
    /// A `StructureCollapseUpdate` or `StructureToppleUpdate` done.
    pub(super) collapsed: bool,
    pub(super) systems: Vec<u32>,
}

/// `GameData`'s `AutoFireParticle*`, `AutoSmokeParticle*` and
/// `AutoAflameParticle*`: a bone prefix, a system and the most systems
/// for each.
#[derive(Debug, Clone, Default)]
pub struct BodyAutoSystems {
    /// Fire small, medium and large, then smoke small, medium and large.
    pub slots: [(Vec<u8>, Vec<u8>, i32); 6],
    pub aflame: (Vec<u8>, Vec<u8>, i32),
}

impl BodyAutoSystems {
    pub fn of(g: &oxide_hour_data::global_data::GlobalData) -> Self {
        let slot = |p: &Vec<u8>, s: &Vec<u8>, m: i32| (p.clone(), s.clone(), m);
        Self {
            slots: [
                slot(
                    &g.auto_fire_particle_small_prefix,
                    &g.auto_fire_particle_small_system,
                    g.auto_fire_particle_small_max,
                ),
                slot(
                    &g.auto_fire_particle_medium_prefix,
                    &g.auto_fire_particle_medium_system,
                    g.auto_fire_particle_medium_max,
                ),
                slot(
                    &g.auto_fire_particle_large_prefix,
                    &g.auto_fire_particle_large_system,
                    g.auto_fire_particle_large_max,
                ),
                slot(
                    &g.auto_smoke_particle_small_prefix,
                    &g.auto_smoke_particle_small_system,
                    g.auto_smoke_particle_small_max,
                ),
                slot(
                    &g.auto_smoke_particle_medium_prefix,
                    &g.auto_smoke_particle_medium_system,
                    g.auto_smoke_particle_medium_max,
                ),
                slot(
                    &g.auto_smoke_particle_large_prefix,
                    &g.auto_smoke_particle_large_system,
                    g.auto_smoke_particle_large_max,
                ),
            ],
            aflame: slot(
                &g.auto_aflame_particle_prefix,
                &g.auto_aflame_particle_system,
                g.auto_aflame_particle_max,
            ),
        }
    }
}

/// `TheDamageFXStore` from `Data\INI\DamageFX.ini`, keyed as the
/// logic's data: the names through a copy of its name keys, the lists
/// through its FX lists.
pub(crate) fn load_damage_fxs(
    fs: &mut FileSystem,
    ctx: &NewObjectContext<'_>,
) -> oxide_hour_data::damage_fx::DamageFxStore {
    use oxide_hour_formats::ini::{Ini, LoadType};
    let mut store = oxide_hour_data::damage_fx::DamageFxStore::default();
    let mut name_keys = ctx.name_keys.clone();
    for name in [
        &b"Data\\INI\\Default\\DamageFX.ini"[..],
        b"Data\\INI\\DamageFX.ini",
    ] {
        let mut bytes = Vec::new();
        if !matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            continue;
        }
        let mut ini = Ini::new(&bytes, LoadType::Overwrite, None);
        let _ = ini.parse_blocks(|block, ini| match block {
            b"DamageFX" => oxide_hour_data::damage_fx::parse_definition(
                ini,
                &mut store,
                ctx.fx_lists,
                &mut name_keys,
            ),
            _ => Ok(()),
        });
    }
    store
}

/// `ActiveBody::doDamageFX` on the client: the same type again within its
/// throttle time plays nothing; else the throttle (`m_lastDamageFXDone`,
/// `m_nextDamageFXTime`) restarts and `DamageFX::doDamageFX` names the
/// major or minor list (none for no damage) to play on the victim.
/// `None` for an event other than [`FxEvent::DamageFx`].
pub(crate) fn damage_fx_list(
    store: &oxide_hour_data::damage_fx::DamageFxStore,
    throttle: &mut HashMap<ObjectId, (usize, u32)>,
    event: &FxEvent,
    now: u32,
) -> Option<oxide_hour_core::name_key::NameKey> {
    let FxEvent::DamageFx {
        object,
        damage_fx,
        damage_type,
        amount,
        source_veterancy,
        ..
    } = *event
    else {
        return None;
    };
    let d = store.damage_fxs.get(&damage_fx)?;
    let throttle = throttle.entry(object).or_insert((usize::MAX, 0));
    if throttle.0 == damage_type && throttle.1 > now {
        return None;
    }
    let dfx = d
        .dfx
        .get(damage_type)
        .and_then(|levels| levels.get(source_veterancy.unwrap_or(0)))?;
    *throttle = (damage_type, now + dfx.throttle_time);
    if amount == 0.0 {
        return None;
    }
    if amount >= dfx.amount_for_major_fx {
        dfx.major_fx
    } else {
        dfx.minor_fx
    }
}

/// `ActiveBody::createParticleSystems`' `MAX_BONES`.
pub(super) const BODY_MAX_BONES: usize = 16;

/// `OBJECT_STATUS_AFLAME`.
pub(super) fn aflame_bit() -> u128 {
    oxide_hour_logic::death::status_bit("AFLAME")
}

/// A client call [`superweapon_effects`] leaves to [`Effects`] for want of
/// the model: a helicopter's smoke at a pristine bone, its blade FX.
#[derive(Debug, Clone, Copy)]
pub(super) enum BoneCall {
    /// `beginSlowDeath`'s `AttachParticle` system, attached to the
    /// object at `AttachParticleBone` (else `AttachParticleLoc`).
    HelicopterSmoke(usize),
    /// `m_fxBlade` at `BladeBoneName`.
    HelicopterBlade(usize),
}

impl Effects {
    /// `W3DModelDraw`'s state particle systems: one per `ParticleSysBone`,
    /// at the bone in model space and turned as it is about z, following
    /// the object.
    pub(super) fn start_state_systems(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        index: usize,
        module: usize,
    ) {
        let o = &list.objects[index];
        let Some(m) = animator.object(o.id).and_then(|a| a.modules.get(module)) else {
            return;
        };
        let Some(entry) = self.tracked.get_mut(&o.id) else {
            return;
        };
        let (_, old) = std::mem::replace(&mut entry.states[module], (m.state, Vec::new()));
        for s in old {
            self.particles.destroy(s);
        }
        let Some(state) = m.state else { return };
        let Some(info) =
            library.state_info(crate::animate::drawn_template(list, index), module, state)
        else {
            return;
        };
        if info.particle_sys_bones.is_empty() {
            return;
        }
        let s = asset_scale(ctx, o.template);
        let root: Rows = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]];
        let mut bones = std::mem::take(&mut self.bones);
        let model = pose_module(
            list, ctx, library, animator, index, module, &root, &mut bones,
        );
        let mut systems = Vec::new();
        for b in &info.particle_sys_bones {
            let Some(template) = self.particles.find(&b.particle_system) else {
                continue;
            };
            let sys = self.particles.create(template);
            let bone = model.and_then(|model| library.skeleton(model).bone(&b.bone));
            let (pos, rotation) = match bone.filter(|&i| i != 0).and_then(|i| bones.get(i)) {
                Some(m) => ([m[0][3], m[1][3], m[2][3]], m[1][0].atan2(m[0][0])),
                None => ([0.0; 3], 0.0),
            };
            self.particles.set_position(sys, pos);
            self.particles.rotate_local(sys, 2, rotation);
            // `W3DModelDraw` attaches them to its drawable.
            self.particles.attach(sys, Attach::Drawable(o.id));
            systems.push(sys);
        }
        self.bones = bones;
        if let Some(entry) = self.tracked.get_mut(&o.id) {
            entry.states[module].1 = systems;
        }
    }
}

/// The body's damage state and the last damage's type (an active body's
/// `getLastDamageInfo` is never null).
pub(super) fn body_damage(o: &oxide_hour_logic::object::Object) -> (u8, usize) {
    match o.body.map(|m| &o.modules[m].state) {
        Some(ModuleState::ActiveBody(b)) => (b.damage_state, b.last_damage_type),
        _ => (0, 0),
    }
}

/// A `StructureCollapseUpdate`'s state as the client follows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collapse {
    pub module: usize,
    pub behavior: usize,
    pub state: StructureCollapseState,
    pub current_height: f32,
    pub max_shudder: f32,
}

/// Each `StructureCollapseUpdate` module's state.
pub fn collapse_states(
    ctx: &NewObjectContext<'_>,
    o: &oxide_hour_logic::object::Object,
) -> Vec<Collapse> {
    o.modules
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let (ModuleState::StructureCollapse(c), ModuleKind::Behavior(b)) = (&m.state, m.kind)
            else {
                return None;
            };
            let ModuleData::StructureCollapseUpdate(d) = behavior_data(ctx, o.template, b) else {
                return None;
            };
            Some(Collapse {
                module: i,
                behavior: b,
                state: c.state,
                current_height: c.current_height,
                max_shudder: d.max_shudder,
            })
        })
        .collect()
}

impl Effects {
    /// `BoneFXUpdate::update`'s particle system slots, each logic frame:
    /// once the logic's module has made its first update (`initTimes`),
    /// each slot that names a bone starts its timer on the client stream,
    /// and a body damage state change kills the systems and restarts them
    /// (`changeBodyDamageState`). A due slot (`doParticleSystemAtBone`),
    /// if the last damage's type allows, makes its system at the bone of
    /// the pristine model (the object's origin when the model lacks it, as
    /// retail's position stays zero), attached to the object and stopped
    /// while the drawable is hidden; it plays again after its delay unless
    /// it plays only once.
    pub(super) fn bone_fx_particles(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
    ) {
        use oxide_hour_data::module::BONE_FX_MAX_BONES;
        let now = ctx.frame as i32;
        let mut slots = std::mem::take(&mut self.bone_fx);
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            let Some(state) = o.modules.iter().find_map(|m| match &m.state {
                ModuleState::BoneFx(s) => Some(s),
                _ => None,
            }) else {
                continue;
            };
            // `initTimes` runs on the module's first update.
            if !state.active {
                continue;
            }
            let Some(data) = ctx.things.templates[o.template]
                .behavior_modules
                .iter()
                .find_map(|n| match &ctx.things.module_data[n.data].data {
                    ModuleData::BoneFXUpdate(d) => Some(d),
                    _ => None,
                })
            else {
                continue;
            };
            let s = state.body_state;
            let rng = &mut self.particles.rng;
            let init = |rng: &mut crate::particles::Rng| {
                std::array::from_fn(|i| {
                    let info = &data.particle_system[s][i];
                    if info.bone_name.is_empty() {
                        -1
                    } else {
                        now + rng.real(info.delay.low, info.delay.high) as i32
                    }
                })
            };
            let entry = slots.entry(o.id).or_insert_with(|| BoneFxClient {
                body_state: s,
                next: init(rng),
                systems: Vec::new(),
            });
            if entry.body_state != s {
                entry.body_state = s;
                for sys in entry.systems.drain(..) {
                    self.particles.destroy(sys);
                }
                entry.next = init(&mut self.particles.rng);
            }
            let (_, last_damage_type) = body_damage(o);
            let gated =
                o.body.is_some() && data.damage_particle_types & (1u64 << last_damage_type) == 0;
            let hidden = o.contained_by.is_some();
            for i in 0..BONE_FX_MAX_BONES {
                let next = entry.next[i];
                if next == -1 || next > now {
                    continue;
                }
                let info = &data.particle_system[s][i];
                entry.next[i] = if info.only_once {
                    -1
                } else {
                    now + self.particles.rng.real(info.delay.low, info.delay.high) as i32
                };
                if gated {
                    continue;
                }
                let Some(template) = self.particles.find(&info.effect) else {
                    continue;
                };
                let local = self
                    .pristine_bone_local(list, ctx, library, animator, index, &info.bone_name)
                    .unwrap_or([0.0; 3]);
                let sys = self.particles.create(template);
                self.particles.set_position(sys, local);
                self.particles.attach(sys, Attach::Object(o.id));
                if hidden {
                    self.particles.set_stopped(sys, true);
                }
                entry.systems.push(sys);
            }
        }
        self.bone_fx = slots;
    }

    /// `ActiveBody::updateBodyParticleSystems`: the body's automatic
    /// systems go (`deleteAllParticleSystems`) and new ones are made for
    /// the drawable's present state. Aflame, each kind moves up a size
    /// (smoke becomes small fire) and twice as many are made, and the
    /// aflame bones get their systems too.
    pub(super) fn update_body_particle_systems(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        index: usize,
    ) {
        let Some(auto) = self.body_auto.take() else {
            return;
        };
        let o = &list.objects[index];
        let id = o.id;
        let aflame = o.status & aflame_bit() != 0;
        let find = |p: &ParticleSystems, name: &[u8]| p.find(name);
        let t = auto
            .slots
            .each_ref()
            .map(|(_, s, _)| find(&self.particles, s));
        let (systems, modifier) = if aflame {
            ([t[1], t[2], t[2], t[0], t[0], t[0]], 2)
        } else {
            (t, 1)
        };
        let old = self
            .tracked
            .get_mut(&id)
            .map(|e| std::mem::take(&mut e.body.systems))
            .unwrap_or_default();
        for s in old {
            self.particles.destroy(s);
        }
        let mut made = Vec::new();
        for (k, system) in systems.into_iter().enumerate() {
            let (prefix, _, max) = &auto.slots[k];
            self.create_body_systems(list, ctx, index, prefix, system, max * modifier, &mut made);
        }
        if aflame {
            let (prefix, name, max) = &auto.aflame;
            let system = find(&self.particles, name);
            self.create_body_systems(list, ctx, index, prefix, system, max * modifier, &mut made);
        }
        if let Some(e) = self.tracked.get_mut(&id) {
            e.body.systems = made;
        }
        self.body_auto = Some(auto);
    }

    /// `ActiveBody::createParticleSystems`: up to `max` systems of
    /// `system`, at bones `<prefix>01` onward in the object's space,
    /// attached to it; with more bones than systems, each takes a bone
    /// not yet used, picked on the client stream.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn create_body_systems(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        index: usize,
        prefix: &[u8],
        system: Option<usize>,
        max: i32,
        made: &mut Vec<u32>,
    ) {
        let Some(system) = system else {
            return;
        };
        let bones = oxide_hour_logic::art::multi_logical_bone_positions(
            list,
            ctx,
            index,
            prefix,
            BODY_MAX_BONES,
        )
        .unwrap_or_default();
        let num_bones = bones.len() as i32;
        if num_bones == 0 {
            return;
        }
        let max = max.min(num_bones);
        let mut used = [false; BODY_MAX_BONES];
        let id = list.objects[index].id;
        for i in 0..max {
            let pick = self.particles.rng.int(0, max - i - 1);
            let Some(j) = (0..bones.len()).filter(|&j| !used[j]).nth(pick as usize) else {
                continue;
            };
            used[j] = true;
            let sys = self.particles.create(system);
            self.particles.set_position(sys, bones[j]);
            self.particles.attach(sys, Attach::Object(id));
            made.push(sys);
        }
    }

    /// The frame's recorded `TransitionDamageFX` slots: a list at its
    /// place on the object (`convertBonePosToWorldPos`, `doFXPos`), or a
    /// particle system there attached to it until the state changes. The
    /// place is the logic's (a random bone's pick, a fixed place), else
    /// the named bone on the pristine model.
    pub(super) fn recorded_transitions(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
    ) {
        for event in list.fx_events.iter() {
            match event {
                FxEvent::TransitionFx {
                    object,
                    fx,
                    state,
                    slot,
                    local,
                    ..
                } => {
                    let Some(index) = list.find(*object) else {
                        continue;
                    };
                    let local = match local {
                        Some(l) => *l,
                        None => {
                            let template = list.objects[index].template;
                            let Some(loc) = transition_slot(ctx, template, |d| {
                                let f = d.fx_list.get(*state)?.get(*slot)?;
                                (f.effect == Some(*fx)).then_some(&f.loc_info)
                            }) else {
                                continue;
                            };
                            self.local_effect_pos(list, ctx, library, animator, index, loc)
                        }
                    };
                    let rows = object_rows(list, index);
                    let world = [0, 1, 2].map(|r| {
                        rows[r][0] * local[0]
                            + rows[r][1] * local[1]
                            + rows[r][2] * local[2]
                            + rows[r][3]
                    });
                    self.do_fx(
                        list,
                        ctx,
                        library,
                        animator,
                        Some(*fx),
                        (world, None),
                        None,
                        0,
                    );
                }
                FxEvent::TransitionParticles {
                    object,
                    state,
                    slot,
                    local,
                } => {
                    let Some(index) = list.find(*object) else {
                        continue;
                    };
                    let template = list.objects[index].template;
                    let Some((name, loc)) = transition_slot(ctx, template, |d| {
                        let p = d.particle_system.get(*state)?.get(*slot)?;
                        (!p.effect.is_empty()).then_some((&p.effect, &p.loc_info))
                    }) else {
                        continue;
                    };
                    let local = match local {
                        Some(l) => *l,
                        None => self.local_effect_pos(list, ctx, library, animator, index, loc),
                    };
                    let Some(system) = self.particles.find(name) else {
                        continue;
                    };
                    let state = (*state).min(3);
                    // The state left (in a frame of several changes, every
                    // other) loses its systems.
                    let mut old = Vec::new();
                    if let Some(entry) = self.tracked.get_mut(object) {
                        for (k, systems) in entry.damage_systems.iter_mut().enumerate() {
                            if k != state {
                                old.append(systems);
                            }
                        }
                    }
                    for s in old {
                        self.particles.destroy(s);
                    }
                    let sys = self.particles.create(system);
                    self.particles.set_position(sys, local);
                    self.particles.attach(sys, Attach::Object(*object));
                    if let Some(entry) = self.tracked.get_mut(object) {
                        entry.damage_systems[state].push(sys);
                    }
                }
                FxEvent::DetectorPing {
                    object,
                    stealthed_owner,
                    systems,
                    bone,
                    ..
                } => {
                    // `StealthDetectorUpdate::update`: the IR ping's systems
                    // only while the detector is not fogged for the local
                    // player, and while it is stealthed only for its owner;
                    // made at its pristine bone, attached to it.
                    // Without a local player (a replay's observer) nothing
                    // is fogged and no stealthed detector is its own.
                    let Some(index) = list.find(*object) else {
                        continue;
                    };
                    let player = self.local_player;
                    if player.is_some_and(|p| fogged_for(list, ctx, index, p))
                        || stealthed_owner.is_some_and(|owner| Some(owner) != player)
                    {
                        continue;
                    }
                    let loc = oxide_hour_data::module::FxLocInfo {
                        is_bone: true,
                        bone_name: bone.clone(),
                        random_bone: false,
                        loc: [-1.66, 5.5, 15.0],
                    };
                    let local = self.local_effect_pos(list, ctx, library, animator, index, &loc);
                    for name in systems {
                        let Some(system) = self.particles.find(name) else {
                            continue;
                        };
                        let sys = self.particles.create(system);
                        self.particles.set_position(sys, local);
                        self.particles.attach(sys, Attach::Object(*object));
                    }
                }
                FxEvent::OclParticles { object, system } => {
                    // `doStuffToObj`: made at once, attached to the
                    // created object, whether or not it is in view.
                    if list.find(*object).is_none() {
                        continue;
                    }
                    let Some(system) = self.particles.find(system) else {
                        continue;
                    };
                    let sys = self.particles.create(system);
                    self.particles.attach(sys, Attach::Object(*object));
                }
                _ => {}
            }
        }
    }

    /// A helicopter crash's client calls at its model's pristine bones
    /// (`getPristineBonePositions` from index 0: the bone itself; a
    /// missing bone leaves the position given unchanged).
    pub(super) fn bone_call(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        call: BoneCall,
        queued: &mut Vec<Queued>,
    ) {
        let (BoneCall::HelicopterSmoke(index) | BoneCall::HelicopterBlade(index)) = call;
        let o = &list.objects[index];
        let Some(d) = o.modules.iter().find_map(|m| match m.kind {
            ModuleKind::Behavior(b) => match behavior_data(ctx, o.template, b) {
                ModuleData::HelicopterSlowDeath(d) => Some(d),
                _ => None,
            },
            ModuleKind::Helper(_) => None,
        }) else {
            return;
        };
        let rows = object_rows(list, index);
        match call {
            BoneCall::HelicopterSmoke(_) => {
                let Some(template) = self.particles.find(&d.attach_particle_system) else {
                    return;
                };
                let local = if d.attach_particle_bone.is_empty() {
                    let l = d.attach_particle_loc;
                    [l.x, l.y, l.z]
                } else {
                    // Unchanged (the origin) when the bone is missing.
                    let bone = &d.attach_particle_bone;
                    self.pristine_bone_local(list, ctx, library, animator, index, bone)
                        .unwrap_or([0.0; 3])
                };
                let sys = self.particles.create(template);
                self.particles.set_position(sys, local);
                self.particles.attach(sys, Attach::Object(o.id));
            }
            BoneCall::HelicopterBlade(_) => {
                // A missing bone leaves the copter's world position, which
                // is then converted as if local.
                let p = self
                    .pristine_bone_local(list, ctx, library, animator, index, &d.blade_bone)
                    .unwrap_or(o.position);
                let world = [0, 1, 2].map(|r| {
                    rows[r][0] * p[0] + rows[r][1] * p[1] + rows[r][2] * p[2] + rows[r][3]
                });
                if d.fx_blade.is_some() {
                    queued.push((d.fx_blade, world, None, None, None));
                }
            }
        }
    }
}

/// The template's first `TransitionDamageFX` slot `pick` finds.
pub(super) fn transition_slot<'a, T>(
    ctx: &NewObjectContext<'a>,
    template: usize,
    pick: impl Fn(&'a TransitionDamageFxModuleData) -> Option<T>,
) -> Option<T> {
    ctx.things.templates[template]
        .behavior_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::TransitionDamageFx(d) => pick(d),
            _ => None,
        })
}
