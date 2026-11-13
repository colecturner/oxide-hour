//! The client's effects as the logic's state changes call for them: the
//! logic keeps no queue of `FXList` calls, so each frame the viewer looks
//! for what would have made one and plays the list's particle systems as
//! `ParticleSystemFXNugget::reallyDoFX` does:
//!
//! - a weapon whose last fire frame moved plays its `FireFX` (by the
//!   shooter's veterancy) at its barrel's `WeaponFireFXBone`, else at the
//!   object (`handleWeaponFireFX`);
//! - a projectile that has gone plays its weapon's `ProjectileDetonationFX`
//!   where it was;
//! - an object that becomes effectively dead plays its `FXListDie` lists
//!   (taken as a `NORMAL` death, as the death type is not kept), and its
//!   slow death's `FX` lists at the initial, midpoint and final phases;
//! - each draw state's `ParticleSysBone`s run while the state shows
//!   (`W3DModelDraw`), stopped while the object is contained.
//!
//! A list's tracers (`TracerFXNugget`) fly from the fire point towards the
//! victim as `W3DTracerDraw` moves them. Sounds, light pulses, scorch
//! marks and view shakes are not drawn.

use crate::animate::Animator;
use crate::models::{ModelLibrary, Rows, Shown, StateRef};
use crate::particles::{parse_templates, Attach, ParticleSystems};
use iron_dunes_data::fields::RandomVariable;
use iron_dunes_data::fx_list::{FxNugget, ParticleSystemFx};
use iron_dunes_data::module::ModuleData;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::art::orientation_rotation;
use iron_dunes_logic::collide::max_height_above_position;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use std::collections::HashMap;

/// `SLOW_DEATH_ACTIVATED` and `MIDPOINT_EXECUTED`.
const SLOW_DEATH_ACTIVATED: u32 = 1 << 0;
const MIDPOINT_EXECUTED: u32 = 1 << 1;
/// `ADJUST_HEIGHT_BY_CONSTRUCTION_PERCENT`.
const CONSTRUCTION_HEIGHT: u32 = 1 << 3;
/// Nested `FXListAtBonePos` lists stop here.
const MAX_FX_DEPTH: u32 = 4;

/// `NameKey`.
type NameKey = u32;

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
    let info = library.state_info(o.template, module, state);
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
/// drawn now, under `root`.
fn pose_module(
    library: &ModelLibrary,
    animator: &Animator,
    id: ObjectId,
    module: usize,
    root: &Rows,
    out: &mut Vec<Rows>,
) -> Option<u32> {
    let m = animator.object(id)?.modules.get(module)?;
    let Shown::Model(model) = m.shown else {
        return None;
    };
    out.clear();
    let played = m.play.map(|play| (library.anim(play.anim), play.frame));
    library.skeleton(model).pose(root, played, &[], out);
    Some(model)
}

/// A bone `name` with barrel number `barrel` (from 1), else the plain name,
/// as `validateWeaponBarrelInfo` finds them.
fn barrel_bone(skeleton: &crate::models::Skeleton, name: &[u8], barrel: usize) -> Option<usize> {
    let mut numbered = name.to_vec();
    numbered.extend_from_slice(format!("{barrel:02}").as_bytes());
    skeleton.bone(&numbered).or_else(|| skeleton.bone(name))
}

/// Divides a transform's rotation by `scale`.
fn unscaled(mut rows: Rows, scale: f32) -> Rows {
    for row in &mut rows {
        for c in &mut row[..3] {
            *c /= scale;
        }
    }
    rows
}

#[derive(Debug, Clone)]
struct Tracked {
    template: usize,
    rows: Rows,
    veterancy: usize,
    dead: bool,
    fired: [u32; 3],
    /// Each slow death module's index, behavior index and flags.
    slow: Vec<(usize, usize, u32)>,
    /// Each draw module's state and the particle systems it runs.
    states: Vec<(Option<StateRef>, Vec<u32>)>,
    hidden: bool,
    seen: u32,
}

/// Plays the effects of what the logic did.
pub struct Effects {
    pub particles: ParticleSystems,
    tracked: HashMap<ObjectId, Tracked>,
    /// Each projectile template's weapon (the first that fires it).
    projectile_weapons: Option<HashMap<Vec<u8>, NameKey>>,
    tick: u32,
    bones: Vec<Rows>,
    /// Effects played, for the closing line.
    pub played: usize,
    /// The tracers in flight.
    pub tracers: Vec<Tracer>,
    /// The victim's position and the weapon's speed for the list being
    /// played, for its tracers.
    secondary: Option<([f32; 3], f32)>,
}

impl Effects {
    /// `Data\INI\ParticleSystem.ini`'s templates.
    pub fn new(fs: &mut FileSystem) -> Self {
        let mut templates = Vec::new();
        for name in [
            &b"Data\\INI\\Default\\ParticleSystem.ini"[..],
            b"Data\\INI\\ParticleSystem.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                parse_templates(&bytes, &mut templates);
            }
        }
        Self {
            particles: ParticleSystems::new(templates),
            tracked: HashMap::new(),
            projectile_weapons: None,
            tick: 0,
            bones: Vec::new(),
            played: 0,
            tracers: Vec::new(),
            secondary: None,
        }
    }

    /// Whether the object's draw states run particle systems.
    pub fn has_state_systems(&self, id: ObjectId) -> bool {
        self.tracked
            .get(&id)
            .is_some_and(|t| t.states.iter().any(|(_, s)| !s.is_empty()))
    }

    fn value(&mut self, v: &RandomVariable) -> f32 {
        self.particles.rng.real(v.low, v.high)
    }

    /// `ParticleSystemFXNugget::reallyDoFX`.
    fn particle_fx(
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
    fn do_fx(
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
        let (pos, mtx) = at;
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

    fn projectile_weapon(
        &mut self,
        ctx: &NewObjectContext<'_>,
        template: usize,
    ) -> Option<NameKey> {
        let map = self.projectile_weapons.get_or_insert_with(|| {
            let mut map = HashMap::new();
            for w in &ctx.weapons.templates {
                if !w.projectile_name.is_empty() {
                    map.entry(w.projectile_name.to_ascii_uppercase())
                        .or_insert(w.name_key);
                }
            }
            map
        });
        map.get(&ctx.things.templates[template].name.to_ascii_uppercase())
            .copied()
    }

    /// One logic frame: plays what it calls for, then steps the particles.
    pub fn update(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        animator: &Animator,
    ) {
        let tick = self.tick;
        self.tick = self.tick.wrapping_add(1);
        // A tracer drawn on its expiration frame is gone.
        self.tracers.retain(|t| t.left > 0);
        for t in &mut self.tracers {
            t.step();
            t.left -= 1;
        }
        // Lists to play: the list, where, and the object for `doFXObj`.
        let mut queued: Vec<Queued> = Vec::new();
        let mut new_states: Vec<(usize, usize)> = Vec::new();
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            let rows = object_rows(list, index);
            let fired = [0, 1, 2].map(|s| {
                o.weapon_set.weapons[s]
                    .as_ref()
                    .map_or(0, |w| w.last_fire_frame)
            });
            let slow: Vec<(usize, usize, u32)> = o
                .modules
                .iter()
                .enumerate()
                .filter_map(|(i, m)| match (&m.state, m.kind) {
                    (ModuleState::SlowDeath(s), ModuleKind::Behavior(b)) => Some((i, b, s.flags)),
                    _ => None,
                })
                .collect();
            let template = o.template;
            let entry = self.tracked.entry(o.id).or_insert_with(|| Tracked {
                template,
                rows,
                veterancy: o.veterancy_level,
                dead: o.effectively_dead,
                fired,
                slow: slow.clone(),
                states: Vec::new(),
                hidden: false,
                seen: tick,
            });
            entry.seen = tick;
            entry.rows = rows;
            entry.template = template;
            entry.veterancy = o.veterancy_level;
            let hidden = o.contained_by.is_some();
            // Weapons fired since the last frame.
            for (slot, &frame) in fired.iter().enumerate() {
                if frame == entry.fired[slot] {
                    continue;
                }
                entry.fired[slot] = frame;
                let Some(w) = o.weapon_set.weapons[slot].as_ref() else {
                    continue;
                };
                let Some(weapon) = ctx.weapons.get(w.template) else {
                    continue;
                };
                let fx = weapon.fire_fxs[o.veterancy_level.min(weapon.fire_fxs.len() - 1)];
                if fx.is_none() {
                    continue;
                }
                let mut at = (o.position, Some(rows));
                if let (false, Some(anim)) = (hidden, animator.object(o.id)) {
                    for (module, m) in anim.modules.iter().enumerate() {
                        let (Shown::Model(model), Some(state)) = (m.shown, m.state) else {
                            continue;
                        };
                        let Some(info) = library.state_info(template, module, state) else {
                            continue;
                        };
                        let name = &info.weapon_fire_fx_bone[slot];
                        if name.is_empty() {
                            continue;
                        }
                        let Some(bone) = barrel_bone(
                            library.skeleton(model),
                            name,
                            crate::visuals::fired_barrel(w, ctx) + 1,
                        ) else {
                            continue;
                        };
                        let root = model_root(list, ctx, library, index, module, state);
                        let mut bones = std::mem::take(&mut self.bones);
                        pose_module(library, animator, o.id, module, &root, &mut bones);
                        if let Some(m) = bones.get(bone) {
                            let m = unscaled(*m, asset_scale(ctx, template));
                            at = ([m[0][3], m[1][3], m[2][3]], Some(m));
                        }
                        self.bones = bones;
                        break;
                    }
                }
                // `getCurrentVictimPos`: the victim object, else the
                // machine's goal position while attacking a place.
                let victim = iron_dunes_logic::pathfind::ai_module(list, index).and_then(|m| {
                    match &o.modules[m].state {
                        ModuleState::Ai(ai) => list
                            .find(ai.current_victim)
                            .map(|v| list.objects[v].position)
                            .or_else(|| ai.machine.as_ref().map(|m| m.goal_position)),
                        _ => None,
                    }
                });
                let secondary = victim.map(|v| (v, weapon.weapon_speed));
                queued.push((fx, at.0, at.1, None, secondary));
            }
            // A death: `FXListDie::onDie`.
            if o.effectively_dead && !entry.dead {
                for m in &o.modules {
                    let ModuleKind::Behavior(b) = m.kind else {
                        continue;
                    };
                    let ModuleData::FxListDie(d) = behavior_data(ctx, template, b) else {
                        continue;
                    };
                    if m.upgrade.as_ref().is_some_and(|u| !u.executed) {
                        continue;
                    }
                    let mux = &d.die.die_mux;
                    let applies = mux.death_types & (1 << DEATH_NORMAL) != 0
                        && mux.veterancy_levels & (1 << o.veterancy_level) != 0
                        && (mux.exempt_status == 0 || o.status & mux.exempt_status == 0)
                        && (mux.required_status == 0
                            || o.status & mux.required_status == mux.required_status);
                    if !applies || d.default_death_fx.is_none() {
                        continue;
                    }
                    if d.orient_to_object {
                        queued.push((
                            d.default_death_fx,
                            o.position,
                            Some(rows),
                            Some(index),
                            None,
                        ));
                    } else {
                        queued.push((d.default_death_fx, o.position, None, None, None));
                    }
                }
            }
            entry.dead = o.effectively_dead;
            // The slow death's initial and midpoint phases.
            for &(module, behavior, flags) in &slow {
                let old = entry
                    .slow
                    .iter()
                    .find(|(m, _, _)| *m == module)
                    .map_or(0, |(_, _, f)| *f);
                for (bit, phase) in [(SLOW_DEATH_ACTIVATED, 0), (MIDPOINT_EXECUTED, 1)] {
                    if flags & bit != 0 && old & bit == 0 {
                        let fx =
                            slow_death_fx(ctx, template, behavior, phase, &mut self.particles.rng);
                        queued.push((fx, o.position, Some(rows), Some(index), None));
                    }
                }
            }
            entry.slow = slow;
            // Draw states whose particle systems change.
            if let Some(anim) = animator.object(o.id) {
                if entry.states.len() != anim.modules.len() {
                    for (_, systems) in entry.states.drain(..) {
                        for s in systems {
                            self.particles.destroy(s);
                        }
                    }
                    entry.states = vec![(None, Vec::new()); anim.modules.len()];
                }
                for (module, m) in anim.modules.iter().enumerate() {
                    if entry.states[module].0 != m.state {
                        new_states.push((index, module));
                    }
                }
            }
            if hidden != entry.hidden {
                entry.hidden = hidden;
                for (_, systems) in &entry.states {
                    for &s in systems {
                        self.particles.set_stopped(s, hidden);
                    }
                }
            }
        }
        // Objects gone since the last frame: a projectile detonates, a
        // slow death reaches its final phase.
        let gone: Vec<ObjectId> = self
            .tracked
            .iter()
            .filter(|(_, t)| t.seen != tick)
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            let t = self.tracked.remove(&id).expect("tracked");
            for (_, systems) in &t.states {
                for &s in systems {
                    self.particles.destroy(s);
                }
            }
            let pos = [t.rows[0][3], t.rows[1][3], t.rows[2][3]];
            if let Some(weapon) = self
                .projectile_weapon(ctx, t.template)
                .and_then(|key| ctx.weapons.get(key))
            {
                let fxs = &weapon.projectile_detonate_fxs;
                queued.push((
                    fxs[t.veterancy.min(fxs.len() - 1)],
                    pos,
                    Some(t.rows),
                    None,
                    None,
                ));
            }
            for &(_, behavior, flags) in &t.slow {
                if flags & SLOW_DEATH_ACTIVATED != 0 {
                    let fx = slow_death_fx(ctx, t.template, behavior, 2, &mut self.particles.rng);
                    queued.push((fx, pos, Some(t.rows), None, None));
                }
            }
        }
        for (fx, pos, mtx, object, secondary) in queued {
            self.secondary = secondary;
            self.do_fx(list, ctx, library, animator, fx, (pos, mtx), object, 0);
        }
        self.secondary = None;
        for (index, module) in new_states {
            self.start_state_systems(list, ctx, library, animator, index, module);
        }
        self.particles
            .resolve_textures(&mut |name| library.texture(fs, name));
        self.particles.update(
            &|id| {
                list.find(id)
                    .filter(|&i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0)
                    .map(|i| object_rows(list, i))
            },
            &|x, y| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y)),
        );
    }

    /// `W3DModelDraw`'s state particle systems: one per `ParticleSysBone`,
    /// at the bone in model space and turned as it is about z, following
    /// the object.
    fn start_state_systems(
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
        let hidden = entry.hidden;
        for s in old {
            self.particles.destroy(s);
        }
        let Some(state) = m.state else { return };
        let Some(info) = library.state_info(o.template, module, state) else {
            return;
        };
        if info.particle_sys_bones.is_empty() {
            return;
        }
        let s = asset_scale(ctx, o.template);
        let root: Rows = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]];
        let mut bones = std::mem::take(&mut self.bones);
        let model = pose_module(library, animator, o.id, module, &root, &mut bones);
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
            self.particles.attach(sys, Attach::Object(o.id));
            if hidden {
                self.particles.set_stopped(sys, true);
            }
            systems.push(sys);
        }
        self.bones = bones;
        if let Some(entry) = self.tracked.get_mut(&o.id) {
            entry.states[module].1 = systems;
        }
    }
}

/// A list to play, where, with what transform, for which object.
type Queued = (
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
    fn step(&mut self) {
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

/// `DEATH_NORMAL`'s bit in `DEATH_NAMES`.
const DEATH_NORMAL: u32 = 0;

fn behavior_data<'a>(
    ctx: &NewObjectContext<'a>,
    template: usize,
    behavior: usize,
) -> &'a ModuleData {
    let nugget = &ctx.things.templates[template].behavior_modules[behavior];
    &ctx.things.module_data[nugget.data].data
}

/// `doPhaseStuff`'s list for a phase: a random one of the phase's.
fn slow_death_fx(
    ctx: &NewObjectContext<'_>,
    template: usize,
    behavior: usize,
    phase: usize,
    rng: &mut crate::particles::Rng,
) -> Option<NameKey> {
    let d = match behavior_data(ctx, template, behavior) {
        ModuleData::SlowDeath(d) => d,
        ModuleData::JetSlowDeath(d) => &d.slow_death,
        ModuleData::HelicopterSlowDeath(d) => &d.slow_death,
        ModuleData::BattleBusSlowDeath(d) => &d.slow_death,
        ModuleData::NeutronMissileSlowDeath(d) => &d.slow_death,
        _ => return None,
    };
    let lists = &d.fx[phase];
    if lists.is_empty() {
        return None;
    }
    lists[rng.int(0, lists.len() as i32 - 1) as usize]
}
