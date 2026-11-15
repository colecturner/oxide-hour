//! The client's effects as the logic calls for them. The logic's record
//! of the frame ([`iron_dunes_logic::fx_events`]) gives the `FXList`
//! calls, and the lists' particle systems play as
//! `ParticleSystemFXNugget::reallyDoFX` does:
//!
//! - each weapon shot's `FireFX`, or a projectile's detonation's
//!   `ProjectileDetonationFX` (by veterancy), at the firer's barrel's
//!   `WeaponFireFXBone`, else at the firer or, for a contact weapon, the
//!   target (`handleWeaponFireFX`);
//! - the death (`FXListDie`, `InstantDeathBehavior`), slow death and
//!   structure collapse lists the logic picked, at the object
//!   (`doFXObj`) or the place (`doFXPos`);
//! - each draw state's `ParticleSysBone`s run while the state shows
//!   (`W3DModelDraw`), stopped while the object is contained;
//! - each laser object the logic makes (a laser weapon's shot, an
//!   AssistedTargeting feedback laser) runs as its recorded `initLaser`
//!   says, from its parent's bone to its fixed end, with its muzzle and
//!   target particle systems;
//! - a particle uplink cannon's orbital beam, connector beams, ground beam
//!   and node flares follow its logic status (`setClientStatus`).
//!
//! A list's tracers (`TracerFXNugget`) fly from the fire point towards the
//! victim as `W3DTracerDraw` moves them, and its scorch marks
//! (`TerrainScorchFXNugget`) go to the terrain's. Sounds, light pulses and
//! view shakes are not drawn.
//!
//! The body's damage state and a structure's collapse are followed too:
//!
//! - a body going to a worse damage state plays the `TransitionDamageFX`
//!   lists and particle systems the logic recorded, at the places it
//!   picked (a named bone of the pristine model otherwise), stopping
//!   those of the state it leaves;
//! - a collapsing structure shudders and sinks (`StructureCollapseUpdate`'s
//!   instance matrix, [`Effects::collapse_offsets`]) on the client's
//!   stream, as retail's shudder is `GameClientRandomValue`;
//! - a model draw with `TrackMarks` lays a track (`TerrainTracksRenderObj`)
//!   as its object moves, capped while stealthed or contained.

use crate::animate::Animator;
use crate::decals::{Scorches, Track};
use crate::models::{ModelLibrary, Rows, Shown, StateRef};
use crate::particles::{parse_templates, Attach, ParticleSystems};
use iron_dunes_data::fields::RandomVariable;
use iron_dunes_data::fx_list::{FxNugget, ParticleSystemFx};
use iron_dunes_data::module::{
    LaserUpdateModuleData, ModuleData, ParticleUplinkCannonUpdateModuleData,
    TransitionDamageFxModuleData, W3DLaserDrawModuleData,
};
use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::art::orientation_rotation;
use iron_dunes_logic::collide::max_height_above_position;
use iron_dunes_logic::death::StructureCollapseState;
use iron_dunes_logic::fx_events::FxEvent;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_logic::special_power::UplinkStatus;
use iron_dunes_viewer::MAP_XY_FACTOR;
use std::collections::HashMap;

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
    /// Each draw module's state and the particle systems it runs.
    states: Vec<(Option<StateRef>, Vec<u32>)>,
    hidden: bool,
    seen: u32,
    /// The body's damage state, and the particle systems each state's
    /// `TransitionDamageFX` started.
    damage: u8,
    damage_systems: [Vec<u32>; 4],
    /// The weapon set and the frame its weapons were made.
    weapon_set: (Option<usize>, u32),
    /// Each tank draw's left and right tread debris systems, made with
    /// the drawable (`W3DTankDraw::createEmitters`); `None` until then.
    treads: Option<Vec<[Option<u32>; 2]>>,
    /// Each truck draw's module and its dust, dirt spray and powerslide
    /// spray systems (`W3DTruckDraw::createEmitters`), made on demand and
    /// tossed while the drawable is fully shrouded.
    tires: Vec<(usize, [Option<u32>; 3])>,
    /// Whether the drawable was fully obscured by the shroud last frame
    /// (`setFullyObscuredByShroud`'s comparison).
    tires_obscured: bool,
    /// A missile's exhaust (`MissileAIUpdate::m_exhaustID`), and whether
    /// it was made, since it is made once at ignition.
    exhaust: (Option<u32>, bool),
}

/// Plays the effects of what the logic did.
pub struct Effects {
    pub particles: ParticleSystems,
    /// The W3D particle emitters drawables show.
    pub w3d: crate::w3d_particles::W3dEmitters,
    tracked: HashMap<ObjectId, Tracked>,
    tick: u32,
    bones: Vec<Rows>,
    /// Effects played, for the closing line.
    pub played: usize,
    /// The tracers in flight.
    pub tracers: Vec<Tracer>,
    /// The victim's position and the weapon's speed for the list being
    /// played, for its tracers.
    secondary: Option<([f32; 3], f32)>,
    /// The terrain's scorch marks and their texture.
    pub scorches: Scorches,
    pub scorch_texture: Option<Option<u32>>,
    /// Each model draw's track while its object lives, and the tracks
    /// left to fade.
    pub tracks: HashMap<(ObjectId, usize), Track>,
    pub fading_tracks: Vec<Track>,
    /// A collapsing structure's instance offset: its shudder and sinking.
    pub collapse_offsets: HashMap<ObjectId, [f32; 3]>,
    /// The lasers drawn.
    pub lasers: Vec<Laser>,
    /// Each particle uplink cannon's orbital beam.
    pub uplink_beams: HashMap<ObjectId, Laser>,
    /// The viewer's player: the one whose shroud is drawn.
    pub local_player: Option<usize>,
    /// Each particle uplink cannon's client effects.
    uplinks: HashMap<ObjectId, UplinkClient>,
    /// The `ViewShake`s played (where and their `CameraShakeType`), when
    /// a view takes them.
    pub shakes: Option<Vec<([f32; 3], usize)>>,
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
            w3d: crate::w3d_particles::W3dEmitters::new(),
            tracked: HashMap::new(),
            tick: 0,
            bones: Vec::new(),
            played: 0,
            tracers: Vec::new(),
            secondary: None,
            scorches: Scorches::default(),
            scorch_texture: None,
            tracks: HashMap::new(),
            fading_tracks: Vec::new(),
            collapse_offsets: HashMap::new(),
            lasers: Vec::new(),
            uplink_beams: HashMap::new(),
            local_player: None,
            uplinks: HashMap::new(),
            shakes: None,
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
    fn weapon_fx_at(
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
            let Some(info) = library.state_info(o.template, module, state) else {
                continue;
            };
            let name = &info.weapon_fire_fx_bone[slot];
            if name.is_empty() {
                continue;
            }
            let Some(bone) = barrel_bone(library.skeleton(model), name, barrel + 1) else {
                continue;
            };
            let root = model_root(list, ctx, library, index, module, state);
            let mut bones = std::mem::take(&mut self.bones);
            pose_module(library, animator, o.id, module, &root, &mut bones);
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
    fn recorded(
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
                    // a weapon marked `PlayFXWhenStealthed`).
                    if let Some(i) = found {
                        let o = &list.objects[i];
                        let local = self.local_player == Some(owner(ctx, o));
                        let mine = ctx.things.templates[o.template].kind_of & kind_bit("MINE") != 0;
                        if !local
                            && o.status & OBJECT_STATUS_STEALTHED != 0
                            && o.status & (OBJECT_STATUS_DETECTED | OBJECT_STATUS_DISGUISED) == 0
                            && !mine
                            && !template.play_fx_when_stealthed
                        {
                            continue;
                        }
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
                FxEvent::Fx {
                    fx,
                    position,
                    orientation,
                    primary,
                    ..
                } => {
                    let Some(id) = *primary else {
                        queued.push((Some(*fx), *position, None, None, None));
                        continue;
                    };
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
                _ => {}
            }
        }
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
        self.recorded(list, ctx, library, animator, &mut queued);
        let mut new_states: Vec<(usize, usize)> = Vec::new();
        // `WW3D::Get_Sync_Time`: a logic frame's milliseconds a frame.
        let now = tick as f32 * 1000.0 / 30.0;
        if self.scorch_texture.is_none() {
            self.scorch_texture = Some(library.texture(fs, crate::decals::SCORCH_TEXTURE));
        }
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            let rows = object_rows(list, index);
            let template = o.template;
            let entry = self.tracked.entry(o.id).or_insert_with(|| Tracked {
                template,
                rows,
                states: Vec::new(),
                hidden: false,
                seen: tick,
                damage: body_damage(o).0,
                damage_systems: Default::default(),
                weapon_set: (o.weapon_set.set, ctx.frame),
                treads: None,
                tires: Vec::new(),
                tires_obscured: false,
                exhaust: (None, false),
            });
            entry.seen = tick;
            let moved = entry.rows != rows;
            entry.rows = rows;
            entry.template = template;
            if entry.weapon_set.0 != o.weapon_set.set {
                entry.weapon_set = (o.weapon_set.set, ctx.frame);
            }
            let hidden = o.contained_by.is_some();
            // `MissileAIUpdate::doIgnitionState` attaches the firing
            // weapon's `ProjectileExhaust` for the launcher's veterancy
            // as it arms the missile; `doAttackState` tosses it once the
            // fuel runs out.
            if let Some(m) = o.modules.iter().find_map(|m| match &m.state {
                ModuleState::Ai(ai) => ai.missile.as_deref(),
                _ => None,
            }) {
                if m.is_armed && !entry.exhaust.1 {
                    entry.exhaust.1 = true;
                    // `FXList::doFXObj(d->m_ignitionFX, getObject())`,
                    // just before the exhaust is attached.
                    let ignition = ctx.things.templates[template]
                        .behavior_modules
                        .iter()
                        .find_map(|n| match &ctx.things.module_data[n.data].data {
                            ModuleData::MissileAiUpdate(d) => Some(d.ignition_fx),
                            _ => None,
                        })
                        .flatten();
                    if ignition.is_some() {
                        queued.push((ignition, o.position, Some(rows), Some(index), None));
                    }
                    let veterancy = list
                        .find(m.launcher)
                        .map_or(0, |l| list.objects[l].veterancy_level);
                    entry.exhaust.0 = m
                        .detonation_weapon
                        .and_then(|w| ctx.weapons.get(w))
                        .and_then(|w| w.projectile_exhausts.get(veterancy))
                        .filter(|name| !name.is_empty())
                        .and_then(|name| self.particles.find(name))
                        .map(|template| {
                            let sys = self.particles.create(template);
                            self.particles.attach(sys, Attach::Object(o.id));
                            sys
                        });
                }
                if m.is_armed && ctx.frame >= m.fuel_expiration_date {
                    if let Some(sys) = entry.exhaust.0.take() {
                        self.particles.destroy(sys);
                    }
                }
            }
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
            // `TransitionDamageFX::onBodyDamageStateChange` removes the
            // systems of the state left; the record gives the new state's.
            let (damage, _) = body_damage(o);
            if damage != entry.damage {
                let old = usize::from(entry.damage).min(3);
                for s in std::mem::take(&mut entry.damage_systems[old]) {
                    self.particles.destroy(s);
                }
                entry.damage = damage;
            }
            // `StructureCollapseUpdate::update`'s shudder and sinking (on
            // the client's stream, as retail's `GameClientRandomValue`).
            for c in collapse_states(ctx, o) {
                use StructureCollapseState::*;
                if matches!(c.state, WaitingForCollapseStart | Collapsing) {
                    let height = if c.state == Collapsing {
                        c.current_height
                    } else {
                        0.0
                    };
                    let rng = &mut self.particles.rng;
                    let shudder = [
                        rng.real(-c.max_shudder, c.max_shudder),
                        rng.real(-c.max_shudder, c.max_shudder),
                        height,
                    ];
                    self.collapse_offsets.insert(o.id, shudder);
                } else {
                    self.collapse_offsets.remove(&o.id);
                }
            }
            // `W3DModelDraw::reactToTransformChange`'s track: a drawable
            // fully obscured by the shroud, or stealthed, only caps it.
            let obscured = self.particles.obscured.contains(&o.id);
            if let Some(anim) = animator.object(o.id) {
                for (module, m) in anim.modules.iter().enumerate() {
                    let Shown::Model(model) = m.shown else {
                        continue;
                    };
                    let key = (o.id, module);
                    if !self.tracks.contains_key(&key)
                        && self.tracks.len() + self.fading_tracks.len()
                            < crate::decals::MAX_TERRAIN_TRACKS
                    {
                        let Some(track_file) = library
                            .module_data(template, module)
                            .filter(|d| !d.track_file.is_empty())
                            .map(|d| d.track_file.clone())
                        else {
                            continue;
                        };
                        let width = track_width(&mut self.bones, ctx, library, template, model);
                        let texture = library.texture(fs, &track_file);
                        self.tracks
                            .insert(key, Track::new(width, MAP_XY_FACTOR, texture));
                    }
                    let Some(track) = self.tracks.get_mut(&key) else {
                        continue;
                    };
                    let ground = track_ground(list, ctx, index);
                    if hidden && !entry.hidden {
                        track.add_cap_edge(ground, now);
                    } else if moved && !hidden {
                        if obscured || o.status & OBJECT_STATUS_STEALTHED != 0 {
                            track.add_cap_edge(ground, now);
                        } else {
                            if significantly_above_terrain(list, ctx, index) {
                                track.set_airborne();
                            }
                            track.add_edge(ground, now);
                        }
                    }
                }
            }
            // `W3DTankDraw::createEmitters`: each tread's debris, made
            // stopped with the drawable and following it.
            if entry.treads.is_none() {
                if let Some(anim) = animator.object(o.id) {
                    let mut treads = Vec::new();
                    for module in 0..anim.modules.len() {
                        let Some(t) = library.tread_data(template, module) else {
                            continue;
                        };
                        let pair = [&t.debris_name_left, &t.debris_name_right].map(|name| {
                            let template = self.particles.find(name)?;
                            let sys = self.particles.create(template);
                            self.particles.attach(sys, Attach::Object(o.id));
                            self.particles.set_stopped(sys, true);
                            Some(sys)
                        });
                        treads.push(pair);
                    }
                    entry.treads = Some(treads);
                }
            }
            // `W3DTankDraw::doDrawModule`: a tank moving on the ground
            // kicks up its treads' debris, higher and more of it the
            // faster it goes.
            if let Some(treads) = entry.treads.as_ref().filter(|t| !t.is_empty()) {
                const DEBRIS_THRESHOLD: f32 = 0.00001;
                let vel = o.modules.iter().find_map(|m| match &m.state {
                    ModuleState::Physics(p) => Some(p.vel),
                    _ => None,
                });
                if let Some(vel) = vel {
                    let mag2 = vel[0] * vel[0] + vel[1] * vel[1];
                    let obscured = self.particles.obscured.contains(&o.id);
                    let moving = mag2 > DEBRIS_THRESHOLD && !hidden && !obscured;
                    let mag = mag2.sqrt();
                    let xy = (0.5 * mag + 0.1).min(1.0);
                    let z = (mag + 0.1).min(1.0);
                    for &sys in treads.iter().flatten().flatten() {
                        self.particles.set_stopped(sys, !moving);
                        self.particles.set_velocity_multiplier(sys, [xy, xy, z]);
                        self.particles.set_burst_count_multiplier(sys, z);
                    }
                }
            }
            // `W3DTruckDraw` (and `W3DTankTruckDraw`): dust, a dirt spray
            // while it accelerates slowly and a spray while it turns.
            let physics = o.modules.iter().find_map(|m| match &m.state {
                ModuleState::Physics(p) => Some(p),
                _ => None,
            });
            if let (Some(anim), Some(p)) = (animator.object(o.id), physics) {
                const ACCEL_THRESHOLD: f32 = 0.01;
                const SIZE_CAP: f32 = 2.0;
                let obscured = self.particles.obscured.contains(&o.id);
                // `setFullyObscuredByShroud`: the emitters go while the
                // drawable is fully shrouded and come back after.
                if obscured != entry.tires_obscured {
                    entry.tires_obscured = obscured;
                    if obscured {
                        for (_, systems) in &mut entry.tires {
                            for s in systems.iter_mut() {
                                if let Some(id) = s.take() {
                                    self.particles.attach(id, Attach::None);
                                    self.particles.destroy(id);
                                }
                            }
                        }
                    }
                }
                let motive = p.motive_force_expires > ctx.frame
                    && !iron_dunes_logic::ai::chase::is_significantly_above_terrain(
                        list, ctx, index,
                    );
                let vel = p.vel;
                let mut speed = (vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2]).sqrt();
                let accel = [p.prev_accel[0], p.prev_accel[1]];
                let mut accelerating =
                    (accel[0] * accel[0] + accel[1] * accel[1]).sqrt() > ACCEL_THRESHOLD;
                if accelerating && accel[0] * vel[0] + accel[1] * vel[1] < 0.0 {
                    // Decelerating, actually.
                    accelerating = false;
                }
                for module in 0..anim.modules.len() {
                    let Some(t) = library.tire_data(template, module) else {
                        continue;
                    };
                    let slot = match entry.tires.iter().position(|(m, _)| *m == module) {
                        Some(i) => i,
                        None => {
                            entry.tires.push((module, [None; 3]));
                            entry.tires.len() - 1
                        }
                    };
                    let systems = &mut entry.tires[slot].1;
                    // `enableEmitters` makes any missing (`createEmitters`
                    // makes none while the drawable is hidden).
                    if !hidden {
                        let names = [
                            &t.dust_effect_name,
                            &t.dirt_effect_name,
                            &t.powerslide_effect_name,
                        ];
                        for (s, name) in systems.iter_mut().zip(names) {
                            if s.is_none() {
                                if let Some(template) = self.particles.find(name) {
                                    let id = self.particles.create(template);
                                    self.particles.attach(id, Attach::Object(o.id));
                                    *s = Some(id);
                                }
                            }
                        }
                    }
                    let [dust, dirt, slide] = *systems;
                    if motive && !hidden {
                        for id in [dust, dirt].into_iter().flatten() {
                            self.particles.set_stopped(id, false);
                        }
                        if let Some(id) = dust {
                            // More dust the faster it goes.
                            speed = speed.min(SIZE_CAP);
                            self.particles.set_size_multiplier(id, speed);
                        }
                        // (A landing after more than 3 frames airborne,
                        // from the drawable's wheel physics, is not
                        // tracked.)
                        if let Some(id) = dirt {
                            if !accelerating || speed > 2.0 {
                                self.particles.set_stopped(id, true);
                            }
                        }
                        if let Some(id) = slide {
                            self.particles.set_stopped(id, p.turning == 0);
                        }
                    } else {
                        // `enableEmitters(false)`, as `setHidden(true)`
                        // also calls.
                        for id in [dust, dirt, slide].into_iter().flatten() {
                            self.particles.set_stopped(id, true);
                        }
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
        // Objects gone since the last frame.
        let gone: Vec<ObjectId> = self
            .tracked
            .iter()
            .filter(|(_, t)| t.seen != tick)
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            let t = self.tracked.remove(&id).expect("tracked");
            self.collapse_offsets.remove(&id);
            // The exhaust goes with its missile (`~MissileAIUpdate`).
            if let Some(sys) = t.exhaust.0 {
                self.particles.destroy(sys);
            }
            // `tossEmitters`.
            for &s in t.treads.iter().flatten().flatten().flatten() {
                self.particles.destroy(s);
            }
            for &s in t.tires.iter().flat_map(|(_, s)| s).flatten() {
                self.particles.attach(s, Attach::None);
                self.particles.destroy(s);
            }
            for systems in &t.damage_systems {
                for &s in systems {
                    self.particles.destroy(s);
                }
            }
            let keys: Vec<(ObjectId, usize)> =
                self.tracks.keys().filter(|k| k.0 == id).copied().collect();
            for key in keys {
                let mut track = self.tracks.remove(&key).expect("track");
                track.bound = false;
                self.fading_tracks.push(track);
            }
            for (_, systems) in &t.states {
                for &s in systems {
                    self.particles.destroy(s);
                }
            }
        }
        for (fx, pos, mtx, object, secondary) in queued {
            self.secondary = secondary;
            self.do_fx(list, ctx, library, animator, fx, (pos, mtx), object, 0);
        }
        self.secondary = None;
        self.recorded_transitions(list, ctx, library, animator);
        self.update_lasers(list, ctx, fs, library, animator);
        self.update_uplink_clients(list, ctx, fs, library, animator);
        for track in self.tracks.values_mut() {
            track.update(now);
        }
        for track in &mut self.fading_tracks {
            track.update(now);
        }
        self.fading_tracks.retain(|t| !t.is_empty());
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
        // `WW3D::Sync` a logic frame's whole milliseconds on.
        let ms = |t: u32| (u64::from(t) * 1000 / 30) as u32;
        let frame_ms = ms(tick.wrapping_add(1)).wrapping_sub(ms(tick));
        let obscured = &self.particles.obscured;
        self.w3d
            .update(list, ctx, fs, library, animator, obscured, frame_ms);
    }

    /// `LaserUpdate`: each laser object the record notes (`createLaser`,
    /// `makeFeedbackLaser`) runs from its parent's bone (`updateStartPos`)
    /// to its fixed end, with its muzzle and target flares when the parent
    /// is at least partly clear to the viewer (`initLaser`); a laser gone
    /// takes its flares.
    fn update_lasers(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        animator: &Animator,
    ) {
        let alive = |id: ObjectId| {
            list.find(id)
                .filter(|&i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0)
        };
        let mut kept = Vec::with_capacity(self.lasers.len());
        for laser in std::mem::take(&mut self.lasers) {
            if alive(laser.object).is_some() {
                kept.push(laser);
            } else {
                for s in laser.systems {
                    self.particles.destroy(s);
                }
            }
        }
        self.lasers = kept;
        for event in list.fx_events.iter() {
            let FxEvent::Laser {
                laser,
                parent,
                start,
                end,
                bone,
            } = event
            else {
                continue;
            };
            let Some(index) = alive(*laser) else {
                continue;
            };
            let template = list.objects[index].template;
            let Some((update, draw)) = laser_data(ctx, template) else {
                continue;
            };
            let texture = library.texture(fs, &draw.texture_name);
            let aspect = texture
                .and_then(|t| library.texture_aspect(t))
                .unwrap_or(1.0);
            let mut l = Laser {
                object: *laser,
                template,
                parent: Some(*parent),
                bone: bone.clone(),
                start: *start,
                end: *end,
                systems: Vec::new(),
                texture,
                aspect,
                width_scale: 1.0,
                widen: None,
                decay: None,
            };
            self.laser_start(list, ctx, library, animator, &mut l);
            let seen = match (list.find(*parent), self.local_player) {
                (Some(p), Some(player)) => !fogged_for(list, ctx, p, player),
                _ => true,
            };
            if seen {
                l.systems = self.laser_systems(update, l.start, l.end);
            }
            self.lasers.push(l);
        }
        let mut lasers = std::mem::take(&mut self.lasers);
        for laser in &mut lasers {
            self.laser_start(list, ctx, library, animator, laser);
        }
        self.lasers = lasers;
        self.update_uplink_beams(list, ctx, fs, library);
    }

    /// `initLaser`'s muzzle (`MuzzleParticleSystem`) and target
    /// (`TargetParticleSystem`) particle systems at the beam's ends.
    fn laser_systems(
        &mut self,
        update: &LaserUpdateModuleData,
        start: [f32; 3],
        end: [f32; 3],
    ) -> Vec<u32> {
        let mut systems = Vec::new();
        for (name, at) in [
            (&update.particle_system_name, start),
            (&update.target_particle_system_name, end),
        ] {
            if name.is_empty() {
                continue;
            }
            if let Some(template) = self.particles.find(name) {
                let sys = self.particles.create(template);
                self.particles.set_position(sys, at);
                systems.push(sys);
            }
        }
        systems
    }

    /// `ParticleUplinkCannonUpdate`'s orbital beam (`ParticleBeamLaser`)
    /// while the logic says it exists: from 500 above the current target
    /// down to it (`initLaser` with no parent, each frame), as wide as the
    /// logic's copy of `LaserUpdate`'s widening or decaying scalar. With
    /// no parent its flares always start, and they follow both ends.
    fn update_uplink_beams(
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

    /// `LaserUpdate::updateStartPos`: the firer's bone in the world, else
    /// its position; kept while the firer is gone.
    fn laser_start(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        laser: &mut Laser,
    ) {
        let Some(index) = laser.parent.and_then(|p| list.find(p)) else {
            return;
        };
        let o = &list.objects[index];
        laser.start = o.position;
        if laser.bone.is_empty() {
            return;
        }
        let Some(anim) = animator.object(o.id) else {
            return;
        };
        for (module, m) in anim.modules.iter().enumerate() {
            let (Shown::Model(model), Some(state)) = (m.shown, m.state) else {
                continue;
            };
            let Some(bone) = library.skeleton(model).bone(&laser.bone) else {
                continue;
            };
            let root = model_root(list, ctx, library, index, module, state);
            let mut bones = std::mem::take(&mut self.bones);
            pose_module(library, animator, o.id, module, &root, &mut bones);
            if let Some(m) = bones.get(bone) {
                laser.start = [m[0][3], m[1][3], m[2][3]];
            }
            self.bones = bones;
            return;
        }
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

impl Effects {
    /// `getLocalEffectPos`: a bone of the pristine model (one of the
    /// numbered set, picked on the client's stream, for a random bone,
    /// which the record otherwise gives) in the object's space,
    /// else the given place.
    fn local_effect_pos(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        index: usize,
        loc: &iron_dunes_data::module::FxLocInfo,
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

/// `computeTrackSpacing` on the pristine model.
fn track_width(
    bones: &mut Vec<Rows>,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    template: usize,
    model: u32,
) -> f32 {
    let s = asset_scale(ctx, template);
    let root: Rows = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]];
    let skeleton = library.skeleton(model);
    bones.clear();
    skeleton.pose(&root, None, &[], bones);
    let at = |name: &[u8]| {
        skeleton
            .bone(name)
            .filter(|&i| i != 0)
            .and_then(|i| bones.get(i))
            .map(|m| [m[0][3], m[1][3], m[2][3]])
    };
    crate::decals::track_spacing(at(b"TREADFX01"), at(b"TREADFX02"))
}

/// `OBJECT_STATUS_STEALTHED`.
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
/// `OBJECT_STATUS_DETECTED` and `OBJECT_STATUS_DISGUISED`.
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
const OBJECT_STATUS_DISGUISED: u128 = 1 << 43;

/// The body's damage state and the last damage's type (an active body's
/// `getLastDamageInfo` is never null).
fn body_damage(o: &iron_dunes_logic::object::Object) -> (u8, usize) {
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
    o: &iron_dunes_logic::object::Object,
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

/// Where a track meets the ground under the object: on a bridge, the
/// layer's height raised by `BRIDGE_OFFSET_FACTOR`; else the ground and its
/// normal.
fn track_ground(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
) -> crate::decals::Ground {
    let o = &list.objects[index];
    let [x, y, z] = o.position;
    if o.layer != 0 {
        return (
            [x, y, z + crate::decals::BRIDGE_OFFSET_FACTOR],
            [0.0, 0.0, 1.0],
        );
    }
    let h = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    let e = MAP_XY_FACTOR / 2.0;
    let n = [
        h(x - e, y) - h(x + e, y),
        h(x, y - e) - h(x, y + e),
        2.0 * e,
    ];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    ([x, y, h(x, y)], n.map(|c| c / l))
}

/// `Thing::isSignificantlyAboveTerrain` on the ground layer.
fn significantly_above_terrain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
) -> bool {
    let o = &list.objects[index];
    if o.layer != 0 {
        return false;
    }
    let [x, y, z] = o.position;
    let ground = ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    z - ground > -(3.0 * 3.0) * ctx.minefield.gravity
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

fn behavior_data<'a>(
    ctx: &NewObjectContext<'a>,
    template: usize,
    behavior: usize,
) -> &'a ModuleData {
    let nugget = &ctx.things.templates[template].behavior_modules[behavior];
    &ctx.things.module_data[nugget.data].data
}

/// A laser (`LaserUpdate` and `W3DLaserDraw`) as the client follows it.
#[derive(Debug, Clone)]
pub struct Laser {
    pub object: ObjectId,
    pub template: usize,
    /// The firer whose bone the start follows, if any.
    parent: Option<ObjectId>,
    bone: Vec<u8>,
    pub start: [f32; 3],
    pub end: [f32; 3],
    /// The muzzle and target particle systems.
    systems: Vec<u32>,
    pub texture: Option<u32>,
    /// The texture's width over its height.
    pub aspect: f32,
    /// `LaserUpdate::getWidthScale`.
    pub width_scale: f32,
    /// A client laser's widening and decaying: start and finish frames.
    widen: Option<(u32, u32)>,
    decay: Option<(u32, u32)>,
}

impl Laser {
    /// `LaserUpdate::clientUpdate`'s width: decaying from one to nothing,
    /// else widening from nothing to one.
    fn client_update(&mut self, now: u32) {
        let ratio = |(start, finish): (u32, u32)| {
            now.saturating_sub(start) as f32 / finish.saturating_sub(start).max(1) as f32
        };
        if let Some(decay) = self.decay {
            self.width_scale = (1.0 - ratio(decay)).max(0.0);
        } else if let Some(widen) = self.widen {
            self.width_scale = ratio(widen);
            if self.width_scale >= 1.0 {
                self.width_scale = 1.0;
                self.widen = None;
            }
        }
    }
}

/// A client-only laser's object id (it has no logic object).
const INVALID_OBJECT_ID: ObjectId = 0;

/// A laser template's `LaserUpdate` and `W3DLaserDraw` data.
pub fn laser_data<'a>(
    ctx: &NewObjectContext<'a>,
    template: usize,
) -> Option<(&'a LaserUpdateModuleData, &'a W3DLaserDrawModuleData)> {
    let t = &ctx.things.templates[template];
    let update = t.client_update_modules.iter().find_map(|n| {
        match &ctx.things.module_data[n.data].data {
            ModuleData::LaserUpdate(d) => Some(d),
            _ => None,
        }
    })?;
    let draw = t
        .draw_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::W3DLaserDraw(d) => Some(d),
            _ => None,
        })?;
    Some((update, draw))
}

/// `Object::getShroudedStatus(player) > OBJECTSHROUD_PARTIAL_CLEAR`: on
/// the map (once the partition has been updated), not `ALWAYS_VISIBLE`,
/// and no cell the object is on is clear.
fn fogged_for(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, player: usize) -> bool {
    let o = &list.objects[object];
    if ctx.things.templates[o.template].kind_of & kind_bit("ALWAYS_VISIBLE") != 0 {
        return false;
    }
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return false;
    };
    if !pm.updated_since_last_reset {
        return false;
    }
    !data.cells.iter().any(|&c| {
        let cell = &pm.cells[c];
        player >= cell.shroud.len() || cell.shroud_status(player) == CellShroudStatus::Clear
    })
}

/// A `KindOf` name's bit.
fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|k| *k == name)
        .expect("a KindOf name")
}

/// The object's owner: its team's prototype's.
fn owner(ctx: &NewObjectContext<'_>, o: &iron_dunes_logic::object::Object) -> usize {
    let team = &ctx.teams.teams[o.team];
    ctx.teams.prototypes[team.prototype].owner
}

/// `WeaponTemplate::isContactWeapon` (`RATIONALIZE_ATTACK_RANGE`): its
/// range, less a quarter cell, is under a cell.
fn is_contact_weapon(attack_range: f32) -> bool {
    const PATHFIND_CELL_SIZE_F: f32 = 10.0;
    attack_range - PATHFIND_CELL_SIZE_F * 0.25 < PATHFIND_CELL_SIZE_F
}

impl Effects {
    /// The frame's recorded `TransitionDamageFX` slots: a list at its
    /// place on the object (`convertBonePosToWorldPos`, `doFXPos`), or a
    /// particle system there attached to it until the state changes. The
    /// place is the logic's (a random bone's pick, a fixed place), else
    /// the named bone on the pristine model.
    fn recorded_transitions(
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
                _ => {}
            }
        }
    }

    /// Every laser drawn: the weapons' and feedback lasers, the uplink
    /// cannons' orbital beams, and their connector and ground beams.
    pub fn all_lasers(&self) -> impl Iterator<Item = &Laser> {
        self.lasers
            .iter()
            .chain(self.uplink_beams.values())
            .chain(self.uplinks.values().flat_map(|u| u.lasers.iter()))
    }

    /// `ParticleUplinkCannonUpdate`'s client effects: a change of the
    /// logic's status remakes them (`setClientStatus`); they go while the
    /// cannon is not clear to the viewer and come back when it is again
    /// (`revealThisFrame`); a gone cannon takes them.
    fn update_uplink_clients(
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

    /// `removeAllEffects`: the node, connector and base flares and the
    /// connector and ground-to-orbit beams (not the orbital beam).
    fn remove_uplink_effects(&mut self, c: &mut UplinkClient) {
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
    fn set_client_status(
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
        use Intensity::*;
        use UplinkStatus::*;
        let grow = d.width_grow_frames;
        match status {
            Charging => self.outer_flares(c, d, Light),
            Preparing => self.outer_flares(c, d, Medium),
            AlmostReady | ReadyToFire => {
                self.outer_flares(c, d, Medium);
                self.connector_lasers(list, ctx, fs, library, animator, index, d, c, Medium);
                self.connector_flare(c, d, Medium);
                if status == ReadyToFire {
                    self.base_flare(c, d, Light);
                }
            }
            Firing => {
                let frames = if reveal { 0 } else { grow };
                self.ground_to_orbit(ctx, fs, library, d, c, frames);
                self.outer_flares(c, d, Intense);
                self.connector_lasers(list, ctx, fs, library, animator, index, d, c, Intense);
                self.connector_flare(c, d, Intense);
                self.base_flare(c, d, Intense);
            }
            Postfire => {
                self.outer_flares(c, d, Medium);
                self.connector_lasers(list, ctx, fs, library, animator, index, d, c, Medium);
                self.connector_flare(c, d, Medium);
                self.base_flare(c, d, Medium);
                self.ground_to_orbit(ctx, fs, library, d, c, 0);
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
    fn uplink_nodes(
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
        let Some((module, model, Some(state))) =
            anim.modules
                .iter()
                .enumerate()
                .find_map(|(i, m)| match m.shown {
                    Shown::Model(model) => Some((i, model, m.state)),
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

    /// `createOuterNodeParticleSystems`: a flare at each outer node, turned
    /// as it is.
    fn outer_flares(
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
    fn connector_lasers(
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
            let mut up = ([0.0; 3], [0.0; 3]);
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
    fn connector_flare(
        &mut self,
        c: &mut UplinkClient,
        d: &ParticleUplinkCannonUpdateModuleData,
        intensity: Intensity,
    ) {
        let name = match intensity {
            Intensity::Light => return,
            Intensity::Medium => &d.connector_medium_flare_particle_system_name,
            Intensity::Intense => &d.connector_intense_flare_particle_system_name,
        };
        let at = c.up.map_or([0.0; 3], |u| u.0);
        self.flare(c, name, at);
    }

    /// `createLaserBaseFlare`: at the fire bone.
    fn base_flare(
        &mut self,
        c: &mut UplinkClient,
        d: &ParticleUplinkCannonUpdateModuleData,
        intensity: Intensity,
    ) {
        let name = match intensity {
            Intensity::Light => &d.laser_base_light_flare_particle_system_name,
            Intensity::Medium => &d.laser_base_medium_flare_particle_system_name,
            Intensity::Intense => &d.laser_base_intense_flare_particle_system_name,
        };
        let at = c.up.map_or([0.0; 3], |u| u.1);
        self.flare(c, name, at);
    }

    fn flare(&mut self, c: &mut UplinkClient, name: &[u8], at: [f32; 3]) {
        if let Some(template) = self.particles.find(name) {
            let sys = self.particles.create(template);
            self.particles.set_position(sys, at);
            c.systems.push(sys);
        }
    }

    /// `createGroundToOrbitLaser`: the beam from the fire bone 500 up,
    /// widening over `frames`.
    fn ground_to_orbit(
        &mut self,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        d: &ParticleUplinkCannonUpdateModuleData,
        c: &mut UplinkClient,
        frames: u32,
    ) {
        let origin = c.up.map_or([0.0; 3], |u| u.1);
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

    /// A client laser drawable of the named template with no parent
    /// (`initLaser(NULL, NULL, start, end)`): its flares always start.
    fn free_laser(
        &mut self,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        name: &[u8],
        start: [f32; 3],
        end: [f32; 3],
    ) -> Option<Laser> {
        let template = ctx.things.find_index(name)?;
        let (update, draw) = laser_data(ctx, template)?;
        let texture = library.texture(fs, &draw.texture_name);
        let aspect = texture
            .and_then(|t| library.texture_aspect(t))
            .unwrap_or(1.0);
        let systems = self.laser_systems(update, start, end);
        Some(Laser {
            object: INVALID_OBJECT_ID,
            template,
            parent: None,
            bone: Vec::new(),
            start,
            end,
            systems,
            texture,
            aspect,
            width_scale: 1.0,
            widen: None,
            decay: None,
        })
    }

    /// A bone of the object's drawn model as it is now posed, in the
    /// world (`getCurrentClientBonePositions`, `convertBonePosToWorldPos`).
    fn posed_bone(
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
        for (module, m) in anim.modules.iter().enumerate() {
            let (Shown::Model(model), Some(state)) = (m.shown, m.state) else {
                continue;
            };
            let bone = library.skeleton(model).bone(name)?;
            let root = model_root(list, ctx, library, index, module, state);
            let mut bones = std::mem::take(&mut self.bones);
            pose_module(library, animator, o.id, module, &root, &mut bones);
            let at = bones.get(bone).map(|m| [m[0][3], m[1][3], m[2][3]]);
            self.bones = bones;
            return at;
        }
        None
    }
}

/// `IntensityTypes` (`IT_FINISH` makes nothing).
#[derive(Debug, Clone, Copy)]
enum Intensity {
    Light,
    Medium,
    Intense,
}

/// A particle uplink cannon's client side.
#[derive(Debug, Default)]
struct UplinkClient {
    status: UplinkStatus,
    /// `m_clientShroudedLastFrame`.
    shrouded: bool,
    /// `m_invalidSettings` from too few outer nodes.
    invalid: bool,
    /// The outer nodes' transforms, cached once.
    nodes: Option<Vec<Rows>>,
    /// The connector's and the fire bone's places, cached once.
    up: Option<([f32; 3], [f32; 3])>,
    /// The flares.
    systems: Vec<u32>,
    /// The connector beams and the ground-to-orbit beam.
    lasers: Vec<Laser>,
}

/// The template's first `TransitionDamageFX` slot `pick` finds.
fn transition_slot<'a, T>(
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

/// `Object::getShroudedStatus(player) == OBJECTSHROUD_CLEAR`, as the
/// logic's `is_clear_for` answers it (without noting what was seen).
fn clear_for(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, player: usize) -> bool {
    let o = &list.objects[object];
    if ctx.things.templates[o.template].kind_of & kind_bit("ALWAYS_VISIBLE") != 0 {
        return true;
    }
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return true;
    };
    if !pm.updated_since_last_reset || data.cells.is_empty() {
        return false;
    }
    data.cells.iter().all(|&c| {
        let cell = &pm.cells[c];
        player >= cell.shroud.len() || cell.shroud_status(player) == CellShroudStatus::Clear
    })
}
