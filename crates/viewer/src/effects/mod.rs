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
    LaserUpdateModuleData, ModelConditionInfo, ModuleData, ParticleUplinkCannonUpdateModuleData,
    TransitionDamageFxModuleData, TreadData, W3DLaserDrawModuleData,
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
use iron_dunes_logic::special_power::{DoorState, UplinkStatus};
use iron_dunes_viewer::MAP_XY_FACTOR;
use std::collections::HashMap;

/// `IRON_DUNES_FX_TRACE=1`: each FX list the client plays, on stderr, for
/// checking a scripted run's effects against the data.
fn fx_trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("IRON_DUNES_FX_TRACE").is_some_and(|v| v != "0"))
}

/// `IRON_DUNES_PARTICLE_COUNTS=1`: every hundredth frame, the particle
/// count, its cap and the minimum priority, on stderr, in the format of
/// `tools/retail_screenshots.sh`'s `PARTICLES=1` log of retail's.
fn particle_counts() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("IRON_DUNES_PARTICLE_COUNTS").is_some_and(|v| v != "0"))
}

/// `IRON_DUNES_PARTICLE_COUNTS=2`: instead, on every frame, each priority
/// list's length ("Prio F: c1 .. c13"), and on each frame listed in
/// `IRON_DUNES_PARTICLE_DUMP` (space-separated) every run of one system's
/// particles along each list ("Run F: P template N"), in the format of
/// `tools/retail_screenshots.sh`'s `PARTICLES=2` log of retail's.
fn particle_counts_level() -> u32 {
    static ON: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("IRON_DUNES_PARTICLE_COUNTS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    })
}

fn particle_dump_frames() -> &'static [u32] {
    static ON: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    ON.get_or_init(|| {
        std::env::var("IRON_DUNES_PARTICLE_DUMP")
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|f| f.parse().ok())
            .collect()
    })
}

/// `ADJUST_HEIGHT_BY_CONSTRUCTION_PERCENT`.
const CONSTRUCTION_HEIGHT: u32 = 1 << 3;
/// At most this many uplink scorch marks or ground hits play in one
/// draw, should the viewer have skipped logic frames.
const MAX_PULSES_A_DRAW: u32 = 4;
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
fn pose_module(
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
fn pose_with_turrets(
    skeleton: &crate::models::Skeleton,
    info: Option<&ModelConditionInfo>,
    name_keys: &iron_dunes_core::name_key::NameKeyGenerator,
    angles: [(f32, f32); 2],
    root: &Rows,
    played: Option<(&iron_dunes_formats::w3d_anim::Animation, f32)>,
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

/// `W3DTruckDraw`'s `m_powerslideSound`: started as a drawn truck starts
/// to powerslide, removed as it stops; or its `m_landingSound`, played
/// once as it lands.
#[derive(Debug, Clone, PartialEq)]
pub struct TruckSound {
    /// `m_landingSound` (played, not kept) rather than the powerslide.
    pub landing: bool,
    pub owner: ObjectId,
    /// The draw module.
    pub module: usize,
    /// The template's `TruckPowerslideSound`, when it has one.
    pub event: Option<Vec<u8>>,
    pub at: [f32; 3],
    pub start: bool,
}

/// A tank draw's tread offsets: `customUVOffset.X` of its left, right and
/// middle `TREADS` sub-objects (all three start at 0 on each new render
/// object, `updateTreadObjects`), and the direction it faced when last
/// drawn turning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreadUv {
    /// The render object the offsets belong to.
    pub model: u32,
    /// Left, right, middle.
    pub offsets: [f32; 3],
    pub last_direction: [f32; 2],
}

/// The physics a tank draw's tread scrolling reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreadMotion {
    /// `getTurning`: 0, or -1 turning right, 1 left.
    pub turning: i8,
    /// `getVelocityMagnitude`.
    pub speed: f32,
    /// `getCurLocomotorSpeed`.
    pub max_speed: f32,
    /// `isMotive`.
    pub motive: bool,
    /// `getUnitDirectionVector2D`.
    pub direction: [f32; 2],
}

impl TreadUv {
    pub fn new(model: u32) -> Self {
        Self {
            model,
            offsets: [0.0; 3],
            // The constructor's `m_lastDirection` (1, 0, 0), kept across
            // render objects.
            last_direction: [1.0, 0.0],
        }
    }

    /// `W3DTankDraw::doDrawModule`'s tread scrolling; `W3DTankTruckDraw`'s
    /// has its drive branch alone (`pivot` false).
    pub fn draw(&mut self, tread: &TreadData, pivot: bool, m: TreadMotion) {
        let rate = tread.animation_rate;
        let wrap = |o: f32| o - o.floor();
        if pivot && m.turning != 0 && m.speed / m.max_speed < tread.pivot_speed_fraction {
            let d = m.direction;
            let angle = d[0] * self.last_direction[0] + d[1] * self.last_direction[1];
            if (1.0 - angle).abs() > 0.00001 {
                // `updateTreadPositions`: the left tread forwards and the
                // right backwards by the delta (negative turning right).
                // A middle tread takes the uninitialised `offset_u` there;
                // it is left as it was.
                let delta = if m.turning < 0 { -rate } else { rate };
                self.offsets[0] = wrap(self.offsets[0] + delta);
                self.offsets[1] = wrap(self.offsets[1] - delta);
            }
            self.last_direction = d;
        } else if m.motive && m.speed / m.max_speed >= tread.drive_speed_fraction {
            for o in &mut self.offsets {
                *o = wrap(*o - rate);
            }
        }
    }
}

/// `BoneFXUpdate`'s particle system slots, the client's half of the
/// module: the logic keeps the FX list and OCL timers, while these
/// (`m_nextParticleSystemFrame`) draw their delays from the client stream
/// (`gameClientDelay`). They start with the module's first update and
/// restart with each body damage state, which also kills the systems made
/// (`killRunningParticleSystems`, `m_particleSystemIDs`).
#[derive(Debug, Clone)]
struct BoneFxClient {
    body_state: usize,
    next: [i32; iron_dunes_data::module::BONE_FX_MAX_BONES],
    systems: Vec<u32>,
}

/// The state `ActiveBody`'s calls to `updateBodyParticleSystems` follow,
/// as last seen, and the systems the last call made.
#[derive(Debug, Clone, Default)]
struct BodyEval {
    /// The body's damage state.
    damage: u8,
    /// `OBJECT_STATUS_AFLAME` (`setAflame`).
    aflame: bool,
    /// `OBJECT_STATUS_UNDER_CONSTRUCTION`.
    under_construction: bool,
    /// A `StructureCollapseUpdate` or `StructureToppleUpdate` done.
    collapsed: bool,
    systems: Vec<u32>,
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
    pub fn of(g: &iron_dunes_data::global_data::GlobalData) -> Self {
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
) -> iron_dunes_data::damage_fx::DamageFxStore {
    use iron_dunes_formats::ini::{Ini, LoadType};
    let mut store = iron_dunes_data::damage_fx::DamageFxStore::default();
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
            b"DamageFX" => iron_dunes_data::damage_fx::parse_definition(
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
    store: &iron_dunes_data::damage_fx::DamageFxStore,
    throttle: &mut HashMap<ObjectId, (usize, u32)>,
    event: &FxEvent,
    now: u32,
) -> Option<iron_dunes_core::name_key::NameKey> {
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
const BODY_MAX_BONES: usize = 16;

/// `OBJECT_STATUS_AFLAME`.
fn aflame_bit() -> u128 {
    iron_dunes_logic::death::status_bit("AFLAME")
}

/// What [`superweapon_effects`] has played for an object.
#[derive(Debug, Clone, Default)]
struct SuperweaponSeen {
    /// `NeutronMissileUpdate::doLaunch`'s first pass (`m_isLaunched`).
    launched: bool,
    /// Its ignition (`m_isArmed`).
    armed: bool,
    /// `NeutronMissileSlowDeathBehavior`'s scorch.
    blast_scorch: bool,
    /// `MissileLauncherBuildingUpdate`'s door state when last seen.
    door: Option<DoorState>,
    /// A jet's or helicopter's slow death begun (its initial FX, or the
    /// helicopter's smoke).
    crash_begun: bool,
    /// `JetSlowDeathBehavior::m_timerDeathFrame` seen set, so its clearing
    /// is the secondary FX: the frame it falls due and the FX.
    jet_secondary_due: Option<(u32, Option<NameKey>)>,
    /// The helicopter's blade countdown seen running.
    blade_due: bool,
    /// On the ground (`m_timerOnGroundFrame`, `m_hitGroundFrame`): the
    /// hit-ground FX played, and the final blow-up FX due when the slow
    /// death destroys the object.
    final_fx: Option<Option<NameKey>>,
    /// `FirestormDynamicGeometryInfoUpdate`'s `m_effectsFired`, its
    /// `m_myParticleSystemID`s still found, and `m_scorchPlaced`.
    firestorm_fired: bool,
    firestorm_systems: Vec<u32>,
    firestorm_scorch: bool,
}

/// `SlowDeathBehavior`'s `SLOW_DEATH_ACTIVATED` flag (slow_death.rs).
const SLOW_DEATH_ACTIVATED: u32 = 1 << 0;

/// A client call [`superweapon_effects`] leaves to [`Effects`] for want of
/// the model: a helicopter's smoke at a pristine bone, its blade FX.
#[derive(Debug, Clone, Copy)]
enum BoneCall {
    /// `beginSlowDeath`'s `AttachParticle` system, attached to the
    /// object at `AttachParticleBone` (else `AttachParticleLoc`).
    HelicopterSmoke(usize),
    /// `m_fxBlade` at `BladeBoneName`.
    HelicopterBlade(usize),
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
    damage_fxs: Option<iron_dunes_data::damage_fx::DamageFxStore>,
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
                        iron_dunes_logic::fx_events::FxCause::JetSlowDeath
                        | iron_dunes_logic::fx_events::FxCause::HelicopterSlowDeath,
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
                    if *cause == iron_dunes_logic::fx_events::FxCause::PropagandaPulse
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
    fn propaganda_pulse_hidden(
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
                        & iron_dunes_logic::object::OBJECT_STATUS_UNDER_CONSTRUCTION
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
                o.status & iron_dunes_logic::object::OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
            let collapsed = collapse_states(ctx, o)
                .iter()
                .any(|c| c.state == StructureCollapseState::Done)
                || o.modules.iter().any(|m| {
                    matches!(&m.state, ModuleState::StructureTopple(t)
                        if t.state == iron_dunes_logic::structure_topple::StructureToppleState::Done)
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
                || iron_dunes_logic::script_engine::time_frozen_by_view(list);
            if let Some(anim) = animator.object(o.id).filter(|_| in_view && !frozen) {
                let physics = o.modules.iter().find_map(|m| match &m.state {
                    ModuleState::Physics(p) => Some(p),
                    _ => None,
                });
                let max_speed =
                    iron_dunes_logic::ai::locomotion::current_locomotor_speed_of(list, ctx, index);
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
                            direction: iron_dunes_logic::physics::unit_direction_2d(o),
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
                // `Drawable::draw`'s `applyPhysicsXform` before the draw
                // modules: `calcPhysicsXformWheels` (or the motorcycle's)
                // counts the airborne draws of a drawable whose current
                // locomotor has a suspension, and on the draw that lands
                // holds the count for that one draw.
                if in_view && !hidden && suspended_wheels(o, ctx) {
                    let airborne = iron_dunes_logic::ai::chase::is_significantly_above_terrain(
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
                if let Some(pr) = std::env::var("IRON_DUNES_PARTICLE_POS")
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
                    if std::env::var_os("IRON_DUNES_PARTICLE_STATE").is_some() {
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
            pose_module(
                list, ctx, library, animator, index, module, &root, &mut bones,
            );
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
/// `OBJECT_STATUS_DETECTED`.
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;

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
fn superweapon_effects(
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
fn neutron_exhaust<'a>(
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

/// A particle uplink cannon's client beams, as start and end points.
pub(crate) type UplinkBeams = (ObjectId, Vec<([f32; 3], [f32; 3])>);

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
    /// A drawable's draw module's tread offsets (left, right, middle), when
    /// it scrolls its treads (`W3DTankDraw`'s material override) and they
    /// belong to `model`, its render object now.
    pub fn tread_offsets(&self, id: ObjectId, module: usize, model: u32) -> Option<[f32; 3]> {
        let t = self.tracked.get(&id)?;
        t.tread_uv
            .iter()
            .find(|(m, u)| *m == module && u.model == model)
            .map(|(_, u)| u.offsets)
    }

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
    fn bone_fx_particles(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
    ) {
        use iron_dunes_data::module::BONE_FX_MAX_BONES;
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
    fn update_body_particle_systems(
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
    fn create_body_systems(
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
        let bones = iron_dunes_logic::art::multi_logical_bone_positions(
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
                    let loc = iron_dunes_data::module::FxLocInfo {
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
    fn uplink_pulse_fx(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        (index, d): (usize, &ParticleUplinkCannonUpdateModuleData),
        u: &iron_dunes_logic::particle_uplink::Uplink,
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

    /// A helicopter crash's client calls at its model's pristine bones
    /// (`getPristineBonePositions` from index 0: the bone itself; a
    /// missing bone leaves the position given unchanged).
    fn bone_call(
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

    /// The object's shown model's pristine (unanimated) bone `name`, in
    /// the object's space.
    fn pristine_bone_local(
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
    fn connector_flare(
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
    fn base_flare(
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

    fn flare(&mut self, c: &mut UplinkClient, name: &[u8], at: [f32; 3]) {
        if let Some(template) = self.particles.find(name) {
            let sys = self.particles.create(template);
            self.particles.set_position(sys, at);
            c.systems.push(sys);
        }
    }

    /// `createGroundToOrbitLaser`: the beam from the fire bone 500 up,
    /// widening over `frames`.
    #[allow(clippy::too_many_arguments)]
    fn ground_to_orbit(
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
    /// The logic's `m_scorchMarksMade` when last seen.
    scorch_marks_made: Option<u32>,
    /// The logic's `m_nextLaunchFXFrame` when last seen.
    launch_fx_frame: Option<u32>,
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

#[cfg(test)]
mod tread_tests {
    use super::*;

    fn tank(rate: f32) -> TreadData {
        TreadData {
            animation_rate: rate,
            ..TreadData::default()
        }
    }

    fn motion(turning: i8, speed: f32, motive: bool, direction: [f32; 2]) -> TreadMotion {
        TreadMotion {
            turning,
            speed,
            max_speed: 10.0,
            motive,
            direction,
        }
    }

    #[test]
    fn treads_scroll_back_while_driving_fast_enough() {
        let t = tank(0.25);
        let mut u = TreadUv::new(7);
        // Below the drive fraction (0.3 of the locomotor's speed): still.
        u.draw(&t, true, motion(0, 2.9, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.0; 3]);
        // Not motive: still.
        u.draw(&t, true, motion(0, 9.0, false, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.0; 3]);
        // Every tread back by the rate, wrapped into [0, 1).
        u.draw(&t, true, motion(0, 3.0, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.75; 3]);
        u.draw(&t, false, motion(1, 9.0, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.5; 3]);
    }

    #[test]
    fn a_tank_pivoting_slowly_runs_its_treads_against_each_other() {
        let t = tank(0.25);
        let mut u = TreadUv::new(7);
        let turned = [0.0, 1.0];
        // Turning left (positive): the left tread forwards, the right
        // back; the middle keeps its offset.
        u.draw(&t, true, motion(1, 1.0, true, turned));
        assert_eq!(u.offsets, [0.25, 0.75, 0.0]);
        assert_eq!(u.last_direction, turned);
        // No change of direction since the last draw: still.
        u.draw(&t, true, motion(1, 1.0, true, turned));
        assert_eq!(u.offsets, [0.25, 0.75, 0.0]);
        // Turning right.
        u.draw(&t, true, motion(-1, 1.0, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.0, 0.0, 0.0]);
        // At the pivot fraction (0.6) it drives instead.
        u.draw(&t, true, motion(1, 6.0, true, turned));
        assert_eq!(u.offsets, [0.75; 3]);
        // A tank truck draw has no pivot branch: turning slowly it drives
        // when fast enough.
        let mut v = TreadUv::new(7);
        v.draw(&t, false, motion(1, 4.0, true, turned));
        assert_eq!(v.offsets, [0.75; 3]);
        assert_eq!(v.last_direction, [1.0, 0.0]);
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
        let mut name_keys = iron_dunes_core::name_key::NameKeyGenerator::default();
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
fn wheels_airborne_draw(state: &mut (u32, u32), airborne: bool) {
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
fn suspended_wheels(o: &iron_dunes_logic::object::Object, ctx: &NewObjectContext<'_>) -> bool {
    use iron_dunes_data::locomotor::APPEARANCE_NAMES;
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
