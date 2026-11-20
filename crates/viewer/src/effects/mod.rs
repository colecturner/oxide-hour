//! The client's effects as the logic calls for them. The logic's record
//! of the frame ([`oxide_hour_logic::fx_events`]) gives the `FXList`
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
//!
//! # How the pieces fit
//!
//! [`Effects`] holds the client's side of every object it follows
//! ([`Tracked`]) and the particle systems, tracers and lasers alive. Once
//! a logic frame, [`Effects::update`] walks the objects and the frame's
//! [`FxEvent`]s and hands each to the piece that plays it:
//!
//! - [`fx`]: `FXList`s and their particle systems, weapon fire FX and
//!   tracers;
//! - [`body`]: draw-state bone systems, damage-state transitions, burning
//!   and structure collapse;
//! - [`treads`]: tread scrolling, truck sounds and track marks;
//! - [`lasers`] and [`superweapons`]: laser objects, superweapon and
//!   crash effects, and the particle uplink cannon;
//! - [`pose`]: where on the model an effect attaches.

use crate::animate::Animator;
use crate::decals::{Scorches, Track};
use crate::models::{ModelLibrary, Rows, Shown, StateRef};
use crate::particles::{parse_templates, Attach, ParticleSystems};
use oxide_hour_data::fields::RandomVariable;
use oxide_hour_data::fx_list::{FxNugget, ParticleSystemFx};
use oxide_hour_data::module::{
    LaserUpdateModuleData, ModelConditionInfo, ModuleData, ParticleUplinkCannonUpdateModuleData,
    TransitionDamageFxModuleData, TreadData, W3DLaserDrawModuleData,
};
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::art::orientation_rotation;
use oxide_hour_logic::collide::max_height_above_position;
use oxide_hour_logic::death::StructureCollapseState;
use oxide_hour_logic::fx_events::FxEvent;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use oxide_hour_logic::partition::CellShroudStatus;
use oxide_hour_logic::special_power::{DoorState, UplinkStatus};
use oxide_hour_viewer::MAP_XY_FACTOR;
use std::collections::HashMap;

mod body;
mod fx;
mod lasers;
mod pose;
mod superweapons;
mod treads;

use body::*;
use fx::*;
use pose::*;
use superweapons::*;
use treads::*;

pub use body::{collapse_states, BodyAutoSystems};
pub(crate) use body::{damage_fx_list, load_damage_fxs};
pub use fx::Tracer;
pub(crate) use lasers::UplinkBeams;
pub use lasers::{laser_data, Laser};
pub use pose::{asset_scale, model_root, object_rows};
pub use treads::TruckSound;

/// `OXIDE_HOUR_FX_TRACE=1`: each FX list the client plays, on stderr, for
/// checking a scripted run's effects against the data.
fn fx_trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        oxide_hour_core::env::var_os("OXIDE_HOUR_FX_TRACE").is_some_and(|v| v != "0")
    })
}

/// `OXIDE_HOUR_PARTICLE_COUNTS=1`: every hundredth frame, the particle
/// count, its cap and the minimum priority, on stderr, in the format of
/// `tools/retail_screenshots.sh`'s `PARTICLES=1` log of retail's.
fn particle_counts() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        oxide_hour_core::env::var_os("OXIDE_HOUR_PARTICLE_COUNTS").is_some_and(|v| v != "0")
    })
}

/// `OXIDE_HOUR_PARTICLE_COUNTS=2`: instead, on every frame, each priority
/// list's length ("Prio F: c1 .. c13"), and on each frame listed in
/// `OXIDE_HOUR_PARTICLE_DUMP` (space-separated) every run of one system's
/// particles along each list ("Run F: P template N"), in the format of
/// `tools/retail_screenshots.sh`'s `PARTICLES=2` log of retail's.
fn particle_counts_level() -> u32 {
    static ON: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        oxide_hour_core::env::var("OXIDE_HOUR_PARTICLE_COUNTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    })
}

fn particle_dump_frames() -> &'static [u32] {
    static ON: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    ON.get_or_init(|| {
        oxide_hour_core::env::var("OXIDE_HOUR_PARTICLE_DUMP")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|f| f.parse().ok())
            .collect()
    })
}

/// `ADJUST_HEIGHT_BY_CONSTRUCTION_PERCENT`.
const CONSTRUCTION_HEIGHT: u32 = 1 << 3;
/// `NameKey`.
type NameKey = u32;

#[derive(Debug, Clone)]
struct Tracked {
    template: usize,
    rows: Rows,
    /// Each draw module's state and the particle systems it runs.
    states: Vec<(Option<StateRef>, Vec<u32>)>,
    /// Each draw module's `m_needRecalcBoneParticleSystems`: its state's
    /// particle systems are made the next time the drawable is drawn.
    pending: Vec<bool>,
    hidden: bool,
    seen: u32,
    /// The body's damage state, and the particle systems each state's
    /// `TransitionDamageFX` started.
    damage: u8,
    damage_systems: [Vec<u32>; 4],
    /// What `ActiveBody::updateBodyParticleSystems` last saw, and the
    /// systems it made (`m_particleSystems`).
    body: BodyEval,
    /// The weapon set and the frame its weapons were made.
    weapon_set: (Option<usize>, u32),
    /// Each tank draw's left and right tread debris systems, made with
    /// the drawable (`W3DTankDraw::createEmitters`); `None` until then.
    treads: Option<Vec<[Option<u32>; 2]>>,
    /// Each tank draw's tread scrolling (`W3DTankDraw::m_treads`,
    /// `m_lastDirection`), by module.
    tread_uv: Vec<(usize, TreadUv)>,
    /// Each truck draw's module and its dust, dirt spray and powerslide
    /// spray systems (`W3DTruckDraw::createEmitters`), made on demand and
    /// tossed while the drawable is fully shrouded.
    tires: Vec<(usize, [Option<u32>; 3])>,
    /// Whether the drawable was fully obscured by the shroud last frame
    /// (`setFullyObscuredByShroud`'s comparison).
    tires_obscured: bool,
    /// The truck draw modules powersliding when last drawn
    /// (`W3DTruckDraw::m_isPowersliding`).
    powersliding: Vec<usize>,
    /// `DrawableLocoInfo::m_wheelInfo`'s `m_framesAirborneCounter` and
    /// `m_framesAirborne`, kept by `calcPhysicsXformWheels` (and the
    /// motorcycle's) at each draw of a drawable on a suspended wheel
    /// locomotor: the airborne draws so far, and on the draw that lands,
    /// how many there were.
    airborne: (u32, u32),
    /// A missile's exhaust (`MissileAIUpdate::m_exhaustID`), and whether
    /// it was made, since it is made once at ignition.
    exhaust: (Option<u32>, bool),
    /// The superweapons' own client calls already made for this object.
    superweapon: SuperweaponSeen,
}

/// Plays the effects of what the logic did.
pub struct Effects {
    pub particles: ParticleSystems,
    /// The W3D particle emitters drawables show.
    pub w3d: crate::w3d_particles::W3dEmitters,
    tracked: HashMap<ObjectId, Tracked>,
    /// Each `BoneFXUpdate`'s particle system slots, by object.
    bone_fx: HashMap<ObjectId, BoneFxClient>,
    tick: u32,
    bones: Vec<Rows>,
    /// Effects played, for the closing line.
    pub played: usize,
    /// Every list `do_fx` played, for the tests.
    #[cfg(test)]
    pub fx_log: Vec<NameKey>,
    /// The tracers in flight.
    pub tracers: Vec<Tracer>,
    /// The victim's position and the weapon's speed for the list being
    /// played, for its tracers.
    secondary: Option<([f32; 3], f32)>,
    /// The terrain's scorch marks and their texture.
    pub scorches: Scorches,
    pub scorch_texture: Option<Option<u32>>,
    /// Whether the map's scorch objects have been laid.
    map_scorches_laid: bool,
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
    /// `W3DView::getAxisAlignedViewRegion` (low x, low y, high x, high y):
    /// the drawables drawn this frame are the ones whose position is in
    /// it, and only a drawn drawable makes its draw states' particle
    /// systems. `None` draws every drawable.
    pub view_region: Option<[f32; 4]>,
    /// The objects with a draw state whose particle systems wait for the
    /// drawable to be drawn.
    pending_states: std::collections::BTreeSet<ObjectId>,
    /// Each particle uplink cannon's client effects.
    uplinks: HashMap<ObjectId, UplinkClient>,
    /// The `ViewShake`s played (where and their `CameraShakeType`), when
    /// a view takes them.
    pub shakes: Option<Vec<([f32; 3], usize)>>,
    /// `GameData`'s automatic body fire and smoke, once a caller hands
    /// them over (none: no automatic body systems).
    pub body_auto: Option<BodyAutoSystems>,
    /// `TheDamageFXStore`, read once the logic's name keys are at hand.
    damage_fxs: Option<oxide_hour_data::damage_fx::DamageFxStore>,
    /// Each body's damage FX throttle: `m_lastDamageFXDone` and
    /// `m_nextDamageFXTime`.
    damage_fx_throttle: HashMap<ObjectId, (usize, u32)>,
    /// Lists the client plays itself at a place (`FXList::doFXPos`), such
    /// as a toppling tree's: played with the next update's.
    pub client_fx: Vec<(NameKey, [f32; 3])>,
    /// The truck draws' powerslide sounds started and stopped this
    /// frame, for the audio engine.
    pub truck_sounds: Vec<TruckSound>,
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
            bone_fx: HashMap::new(),
            tick: 0,
            bones: Vec::new(),
            played: 0,
            #[cfg(test)]
            fx_log: Vec::new(),
            tracers: Vec::new(),
            secondary: None,
            scorches: Scorches::default(),
            scorch_texture: None,
            map_scorches_laid: false,
            tracks: HashMap::new(),
            fading_tracks: Vec::new(),
            collapse_offsets: HashMap::new(),
            lasers: Vec::new(),
            uplink_beams: HashMap::new(),
            local_player: None,
            view_region: None,
            pending_states: std::collections::BTreeSet::new(),
            uplinks: HashMap::new(),
            shakes: None,
            body_auto: None,
            damage_fxs: None,
            damage_fx_throttle: HashMap::new(),
            client_fx: Vec::new(),
            truck_sounds: Vec::new(),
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
        if self.damage_fxs.is_none() {
            self.damage_fxs = Some(load_damage_fxs(fs, ctx));
        }
        // `W3DTerrainVisual::load`: the map's scorch objects, before any
        // the game makes.
        if !self.map_scorches_laid {
            if let Some(art) = ctx.art {
                self.map_scorches_laid = true;
                for &(at, radius, kind) in &art.borrow().map_scorches {
                    self.scorches.add(at, radius, kind);
                }
            }
        }
        self.recorded(list, ctx, library, animator, &mut queued);
        for (fx, at) in self.client_fx.drain(..) {
            queued.push((Some(fx), at, None, None, None));
        }
        let mut bone_calls: Vec<BoneCall> = Vec::new();
        // The objects whose body remakes its automatic systems.
        let mut body_calls: Vec<usize> = Vec::new();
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
            let template = crate::animate::drawn_template(list, index);
            let entry = self.tracked.entry(o.id).or_insert_with(|| Tracked {
                template,
                rows,
                states: Vec::new(),
                pending: Vec::new(),
                hidden: false,
                seen: tick,
                damage: body_damage(o).0,
                damage_systems: Default::default(),
                body: BodyEval {
                    under_construction: o.status
                        & oxide_hour_logic::object::OBJECT_STATUS_UNDER_CONSTRUCTION
                        != 0,
                    ..BodyEval::default()
                },
                weapon_set: (o.weapon_set.set, ctx.frame),
                treads: None,
                tread_uv: Vec::new(),
                tires: Vec::new(),
                tires_obscured: false,
                powersliding: Vec::new(),
                airborne: (0, 0),
                exhaust: (None, false),
                superweapon: SuperweaponSeen::default(),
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
            superweapon_effects(
                list,
                ctx,
                (index, rows),
                &mut entry.superweapon,
                &mut self.particles,
                &mut self.scorches,
                (&mut queued, &mut bone_calls),
            );
            // Draw states whose particle systems change:
            // `W3DModelDraw::setModelState` stops the old state's systems
            // at once and marks the new state's to be made when the
            // drawable is next drawn.
            if let Some(anim) = animator.object(o.id) {
                if entry.states.len() != anim.modules.len() {
                    for (_, systems) in entry.states.drain(..) {
                        for s in systems {
                            self.particles.destroy(s);
                        }
                    }
                    entry.states = vec![(None, Vec::new()); anim.modules.len()];
                    entry.pending = vec![false; anim.modules.len()];
                }
                for (module, m) in anim.modules.iter().enumerate() {
                    if entry.states[module].0 != m.state {
                        for s in std::mem::take(&mut entry.states[module].1) {
                            self.particles.destroy(s);
                        }
                        entry.states[module].0 = m.state;
                        entry.pending[module] = true;
                        self.pending_states.insert(o.id);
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
            // `ActiveBody::updateBodyParticleSystems`' calls: a change of
            // the damage state (`evaluateVisualCondition`, skipped while
            // under construction), of `AFLAME` (`setAflame`), the end of
            // construction (`DozerAIUpdate` evaluates the state again) and
            // the end of a structure's collapse or topple.
            let aflame = o.status & aflame_bit() != 0;
            let building =
                o.status & oxide_hour_logic::object::OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
            let collapsed = collapse_states(ctx, o)
                .iter()
                .any(|c| c.state == StructureCollapseState::Done)
                || o.modules.iter().any(|m| {
                    matches!(&m.state, ModuleState::StructureTopple(t)
                        if t.state == oxide_hour_logic::structure_topple::StructureToppleState::Done)
                });
            let b = &mut entry.body;
            let mut call = false;
            if damage != b.damage {
                b.damage = damage;
                call |= !building;
            }
            if aflame != b.aflame {
                b.aflame = aflame;
                call = true;
            }
            call |= b.under_construction && !building;
            b.under_construction = building;
            call |= collapsed && !b.collapsed;
            b.collapsed = collapsed;
            if call {
                body_calls.push(index);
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
                            self.particles.attach(sys, Attach::Drawable(o.id));
                            self.particles.set_stopped(sys, true);
                            Some(sys)
                        });
                        treads.push(pair);
                    }
                    entry.treads = Some(treads);
                }
            }
            // Only a drawable in the view's region is drawn, so only its
            // draw modules' `doDrawModule` runs.
            let in_view = self.view_region.is_none_or(|r| {
                (r[0]..=r[2]).contains(&o.position[0]) && (r[1]..=r[3]).contains(&o.position[1])
            });
            // `W3DTankDraw::doDrawModule`: a tank moving on the ground
            // kicks up its treads' debris, higher and more of it the
            // faster it goes. Out of the view it is not drawn, and its
            // debris carries on as last set; hiding it or shrouding it
            // fully stops it (`setHidden`, `setFullyObscuredByShroud`).
            if let Some(treads) = entry.treads.as_ref().filter(|t| !t.is_empty()) {
                const DEBRIS_THRESHOLD: f32 = 0.00001;
                let vel = o.modules.iter().find_map(|m| match &m.state {
                    ModuleState::Physics(p) => Some(p.vel),
                    _ => None,
                });
                let obscured = self.particles.obscured.contains(&o.id);
                if hidden || obscured {
                    for &sys in treads.iter().flatten().flatten() {
                        self.particles.set_stopped(sys, true);
                    }
                }
                if let Some(vel) = vel.filter(|_| in_view && !hidden && !obscured) {
                    let mag2 = vel[0] * vel[0] + vel[1] * vel[1];
                    let moving = mag2 > DEBRIS_THRESHOLD;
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
            // `W3DTankDraw::doDrawModule` (and `W3DTankTruckDraw`'s): the
            // treads scroll, only when drawn and not frozen in time, for a
            // draw module with a `TreadAnimationRate` (`updateTreadObjects`).
            let frozen = list.scripts.as_ref().is_some_and(|e| e.freeze_by_script)
                || oxide_hour_logic::script_engine::time_frozen_by_view(list);
            if let Some(anim) = animator.object(o.id).filter(|_| in_view && !frozen) {
                let physics = o.modules.iter().find_map(|m| match &m.state {
                    ModuleState::Physics(p) => Some(p),
                    _ => None,
                });
                let max_speed =
                    oxide_hour_logic::ai::locomotion::current_locomotor_speed_of(list, ctx, index);
                for (module, m) in anim.modules.iter().enumerate() {
                    let Some((t, pivot)) = library
                        .tread_draw(template, module)
                        .filter(|(t, _)| t.animation_rate != 0.0)
                    else {
                        continue;
                    };
                    let (Shown::Model(model), Some(p), Some(max_speed)) =
                        (m.shown, physics, max_speed)
                    else {
                        continue;
                    };
                    let slot = match entry.tread_uv.iter().position(|(m, _)| *m == module) {
                        Some(i) => i,
                        None => {
                            entry.tread_uv.push((module, TreadUv::new(model)));
                            entry.tread_uv.len() - 1
                        }
                    };
                    let tread = &mut entry.tread_uv[slot].1;
                    if tread.model != model {
                        *tread = TreadUv {
                            last_direction: tread.last_direction,
                            ..TreadUv::new(model)
                        };
                    }
                    let [x, y, z] = p.vel;
                    tread.draw(
                        t,
                        pivot,
                        TreadMotion {
                            turning: p.turning,
                            speed: (z * z + y * y + x * x).sqrt(),
                            max_speed,
                            motive: p.motive_force_expires > ctx.frame,
                            direction: oxide_hour_logic::physics::unit_direction_2d(o),
                        },
                    );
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
                // drawable is fully shrouded (`tossEmitters`), and come
                // back as it leaves the shroud (`createEmitters`), drawn or
                // not. A new system runs, so all three emit until a draw
                // in the view sets them (`enableEmitters`).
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
                    } else if !hidden {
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
                            let names = [
                                &t.dust_effect_name,
                                &t.dirt_effect_name,
                                &t.powerslide_effect_name,
                            ];
                            for (s, name) in entry.tires[slot].1.iter_mut().zip(names) {
                                if s.is_none() {
                                    if let Some(template) = self.particles.find(name) {
                                        let id = self.particles.create(template);
                                        self.particles.attach(id, Attach::Object(o.id));
                                        *s = Some(id);
                                    }
                                }
                            }
                        }
                    }
                }
                let motive = p.motive_force_expires > ctx.frame
                    && !oxide_hour_logic::ai::chase::is_significantly_above_terrain(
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
                // `Drawable::draw`'s `applyPhysicsXform` before the draw
                // modules: `calcPhysicsXformWheels` (or the motorcycle's)
                // counts the airborne draws of a drawable whose current
                // locomotor has a suspension, and on the draw that lands
                // holds the count for that one draw.
                if in_view && !hidden && suspended_wheels(o, ctx) {
                    let airborne = oxide_hour_logic::ai::chase::is_significantly_above_terrain(
                        list, ctx, index,
                    );
                    wheels_airborne_draw(&mut entry.airborne, airborne);
                }
                let frames_airborne = entry.airborne.1;
                // `doDrawModule` again: not run out of the view.
                for module in (0..anim.modules.len()).filter(|_| in_view) {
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
                    let mut powersliding = false;
                    if motive && !hidden {
                        for id in [dust, dirt].into_iter().flatten() {
                            self.particles.set_stopped(id, false);
                        }
                        if let Some(id) = dust {
                            // More dust the faster it goes.
                            speed = speed.min(SIZE_CAP);
                            self.particles.set_size_multiplier(id, speed);
                        }
                        if let Some(id) = dirt {
                            if frames_airborne > 3 {
                                // A landing: a burst of dust (`1 +
                                // m_framesAirborne/16`, integer division,
                                // capped at 2) and `m_landingSound`.
                                let factor = (1 + frames_airborne / 16) as f32;
                                let factor = factor.min(2.0);
                                if let Some(dust) = dust {
                                    self.particles.set_size_multiplier(dust, factor * SIZE_CAP);
                                    self.particles.trigger(dust);
                                }
                                let event = ctx.things.templates[o.template]
                                    .per_unit_sounds
                                    .get(&b"TruckLandingSound"[..])
                                    .filter(|e| !e.is_empty())
                                    .cloned();
                                self.truck_sounds.push(TruckSound {
                                    landing: true,
                                    owner: o.id,
                                    module,
                                    event,
                                    at: o.position,
                                    start: true,
                                });
                            }
                            // The landing's branch skips this stop, but
                            // `doDrawModule` makes the same test again
                            // just after.
                            if !accelerating || speed > 2.0 {
                                self.particles.set_stopped(id, true);
                            }
                        }
                        if let Some(id) = slide {
                            self.particles.set_stopped(id, p.turning == 0);
                        }
                        powersliding = slide.is_some() && p.turning != 0;
                    } else {
                        // `enableEmitters(false)`, as `setHidden(true)`
                        // also calls.
                        for id in [dust, dirt, slide].into_iter().flatten() {
                            self.particles.set_stopped(id, true);
                        }
                    }
                    // The powerslide sound starts as the slide starts and
                    // is removed as it ends. A hidden drawable is not
                    // drawn, so it keeps its state.
                    let was = entry.powersliding.contains(&module);
                    if !hidden && was != powersliding {
                        if powersliding {
                            entry.powersliding.push(module);
                        } else {
                            entry.powersliding.retain(|&m| m != module);
                        }
                        let event = ctx.things.templates[o.template]
                            .per_unit_sounds
                            .get(&b"TruckPowerslideSound"[..])
                            .filter(|e| !e.is_empty())
                            .cloned();
                        self.truck_sounds.push(TruckSound {
                            landing: false,
                            owner: o.id,
                            module,
                            event,
                            at: o.position,
                            start: powersliding,
                        });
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
        for index in body_calls {
            self.update_body_particle_systems(list, ctx, index);
        }
        self.bone_fx_particles(list, ctx, library, animator);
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
            self.damage_fx_throttle.remove(&id);
            // `~BoneFXUpdate`'s `killRunningParticleSystems`.
            for s in self
                .bone_fx
                .remove(&id)
                .map(|b| b.systems)
                .unwrap_or_default()
            {
                self.particles.destroy(s);
            }
            // `ActiveBody::onDelete`'s `deleteAllParticleSystems`.
            for &s in &t.body.systems {
                self.particles.destroy(s);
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
            // A jet whose `DestructionDelay` ends in the air, on or before
            // its secondary timer: `JetSlowDeathBehavior::update` runs the
            // base's `destroyObject` first, then still plays the secondary
            // FX the same frame, so the object is gone before the viewer
            // sees the timer cleared (the SW B-52's `FX_BigPlaneDeath`).
            if let Some((due, fx @ Some(_))) = t.superweapon.jet_secondary_due {
                if ctx.frame >= due {
                    let p = [t.rows[0][3], t.rows[1][3], t.rows[2][3]];
                    queued.push((fx, p, Some(t.rows), None, None));
                }
            }
            // A crashed jet or helicopter goes with its final blow-up
            // (`doFXObj` just before `destroyObject`).
            if let Some(fx @ Some(_)) = t.superweapon.final_fx {
                let p = [t.rows[0][3], t.rows[1][3], t.rows[2][3]];
                queued.push((fx, p, Some(t.rows), None, None));
            }
        }
        for call in bone_calls {
            self.bone_call(list, ctx, library, animator, call, &mut queued);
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
        // `W3DView::draw` draws the drawables in its region, and each
        // drawn `W3DModelDraw::doDrawModule` makes its pending state's
        // systems (`recalcBonesForClientParticleSystems`); a hidden or
        // fully shrouded drawable is not drawn (`Drawable::draw`).
        let waiting: Vec<ObjectId> = self.pending_states.iter().copied().collect();
        for id in waiting {
            let Some(index) = list
                .find(id)
                .filter(|&i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0)
            else {
                self.pending_states.remove(&id);
                continue;
            };
            let o = &list.objects[index];
            let in_view = self.view_region.is_none_or(|r| {
                (r[0]..=r[2]).contains(&o.position[0]) && (r[1]..=r[3]).contains(&o.position[1])
            });
            let Some(entry) = self.tracked.get(&id) else {
                self.pending_states.remove(&id);
                continue;
            };
            if !in_view || entry.hidden || self.particles.obscured.contains(&id) {
                continue;
            }
            let modules: Vec<usize> = (0..entry.pending.len())
                .filter(|&m| entry.pending[m])
                .collect();
            for module in modules {
                self.start_state_systems(list, ctx, library, animator, index, module);
                if let Some(entry) = self.tracked.get_mut(&id) {
                    entry.pending[module] = false;
                }
            }
            self.pending_states.remove(&id);
        }
        self.particles
            .resolve_textures(&mut |name| library.texture(fs, name));
        let player = self.local_player;
        self.particles.update(
            &|id| {
                list.find(id)
                    .filter(|&i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0)
                    .map(|i| {
                        let shrouded = crate::fog::fogged_or_worse(list, ctx, i, player);
                        (object_rows(list, i), shrouded)
                    })
            },
            &|x, y| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y)),
        );
        if particle_counts_level() == 2 {
            let c = self.particles.priority_counts();
            let mut line = format!("Prio {}:", ctx.frame);
            for n in &c[1..] {
                line += &format!(" {n}");
            }
            eprintln!("{line}");
            if particle_dump_frames().contains(&ctx.frame) {
                for (pr, name, n) in self.particles.priority_runs() {
                    eprintln!(
                        "Run {}: {pr} {} {n}",
                        ctx.frame,
                        String::from_utf8_lossy(name)
                    );
                }
                // `tools/retail_screenshots.sh`'s PPOS lines.
                if let Some(pr) = oxide_hour_core::env::var("OXIDE_HOUR_PARTICLE_POS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                {
                    for (name, p, size, v) in self.particles.priority_particles(pr) {
                        eprintln!(
                            "Pos {}: {} {} {} {} {size} {} {} {}",
                            ctx.frame,
                            String::from_utf8_lossy(name),
                            p[0],
                            p[1],
                            p[2],
                            v[0],
                            v[1],
                            v[2]
                        );
                    }
                    if oxide_hour_core::env::var_os("OXIDE_HOUR_PARTICLE_STATE").is_some() {
                        for line in self.particles.priority_particle_states(pr) {
                            eprintln!("State {}: {line}", ctx.frame);
                        }
                    }
                    // `tools/retail_screenshots.sh`'s SCORCHES lines.
                    for s in &self.scorches.marks {
                        eprintln!(
                            "Scorch {}: {} {} {} {}",
                            ctx.frame, s.location[0], s.location[1], s.radius, s.kind
                        );
                    }
                }
            }
        } else if particle_counts() && ctx.frame.is_multiple_of(100) {
            eprintln!(
                "Particles {}: {} of {}, min priority {}",
                ctx.frame,
                self.particles.particle_count(),
                self.particles.max_particles,
                self.particles.min_priority
            );
        }
        // `WW3D::Sync` a logic frame's whole milliseconds on.
        let ms = |t: u32| (u64::from(t) * 1000 / 30) as u32;
        let frame_ms = ms(tick.wrapping_add(1)).wrapping_sub(ms(tick));
        let obscured = &self.particles.obscured;
        self.w3d
            .update(list, ctx, fs, library, animator, obscured, frame_ms);
    }
}

/// `OBJECT_STATUS_STEALTHED`.
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
/// `OBJECT_STATUS_DETECTED`.
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;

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
fn owner(ctx: &NewObjectContext<'_>, o: &oxide_hour_logic::object::Object) -> usize {
    let team = &ctx.teams.teams[o.team];
    ctx.teams.prototypes[team.prototype].owner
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
