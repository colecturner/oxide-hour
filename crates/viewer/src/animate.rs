//! The drawables' animation, as `W3DModelDraw` drives its render object:
//! which condition or transition state each draw module is in, which of
//! the state's animations plays from which frame, at what speed, and the
//! turret bones the logic's turret angles turn.
//!
//! - `replaceModelConditionState`: when the object's model condition flags
//!   change, `setModelState(findBestInfo(flags))`. A state already current
//!   (with no next one pending), or already next, is ignored. A state whose
//!   `AllowToFinish` key is the current state's `TransitionKey` waits as
//!   the next state while the current animation is not complete. When
//!   both states have transition keys and the module has a transition
//!   between them, the transition plays first with the new state next.
//! - A new model (a different `Model` name) restarts in the base pose;
//!   `adjustAnimation` then picks the state's animation: its only one, a
//!   random other one when the state is re-entered, else a random one. It
//!   starts on frame 0 (the last for backwards modes), or a random frame
//!   (`RANDOMSTART`), the first or last (`START_FRAME_FIRST/LAST`), or the
//!   previous state's fraction when both share a `MAINTAIN_FRAME_ACROSS_
//!   STATES` flag. Its frame-rate multiplier is random between the state's
//!   `AnimationSpeedFactorRange`.
//! - `doDrawModule` each frame: a complete animation (the last frame of a
//!   `ONCE`, frame 0 of a `ONCE_BACKWARDS`) moves on to the next state;
//!   then an idle animation re-picks, as does `RESTART_ANIM_WHEN_COMPLETE`.
//!   An animation with a distance covered plays at the speed that covers
//!   it at the object's physics speed (`adjustAnimSpeedToMovementSpeed`).
//! - `Animatable3DObjClass::Compute_Current_Frame`: the frame moves by
//!   `FrameRate * multiplier * direction * dt` with dt the 33 ms the sync
//!   time takes a drawn frame (the client draws at the logic's rate at 1x); `ONCE` stops on the last
//!   frame, `LOOP` wraps by `frames - 1`, `PINGPONG` reflects, the backwards
//!   modes mirror them.
//! - `BuildAssistant` selling a structure: `sellObject` sets its scaffold
//!   conditions, then `setAnimationLoopDuration(TOTAL_FRAMES_TO_SELL_OBJECT
//!   / 2)`, and so does the frame the sale sets `SOLD`. Each module's
//!   current animation (a transition's too) then plays at the multiplier
//!   that lasts it that long (`setCurAnimDurationInMsec`), so the scaffold
//!   goes up, and later down, in a second and a half.
//! - `handleClientTurretPositioning`: each turret's angle bone takes a turn
//!   about z by the AI's turret angle plus `TurretArtAngle`, its pitch bone
//!   one about y by minus the pitch plus `TurretArtPitch`, after the
//!   animation (captured bones).
//!
//! The client's random values come from a local generator, not the
//! original's `GameClientRandomValue` sequence.

use crate::models::{ModelLibrary, Rows, Shown, Skeleton, StateRef, SubObjectOverrides};
use oxide_hour_data::module::{ModelConditionInfo, ModuleData, AC_BITS_NAMES};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList};
use std::collections::HashMap;

/// `RenderObjClass::AnimMode`, the index into `ANIM_MODE_NAMES`.
pub const ANIM_MODE_MANUAL: usize = 0;
pub const ANIM_MODE_LOOP: usize = 1;
pub const ANIM_MODE_ONCE: usize = 2;
pub const ANIM_MODE_LOOP_PINGPONG: usize = 3;
pub const ANIM_MODE_LOOP_BACKWARDS: usize = 4;
pub const ANIM_MODE_ONCE_BACKWARDS: usize = 5;

/// `MSEC_PER_LOGICFRAME_REAL`.
const MSEC_PER_LOGIC_FRAME: f32 = 1000.0 / 30.0;

/// `TheW3DFrameLengthInMsec` (`1000/LOGICFRAMES_PER_SECOND`, integer
/// division): `W3DDisplay::draw` adds it to the sync time on each drawn
/// client frame, so `Compute_Current_Frame` steps an animation 33 ms a
/// frame, not a logic frame's 33.3.
const W3D_FRAME_LENGTH_MSEC: f32 = (1000 / 30) as f32;

/// The screenshot oracle's step: a GeneralsGameCode build, whose
/// `W3DDisplay::update` adds `FramePacer::getLogicTimeStepMilliseconds`
/// (`MSEC_PER_LOGICFRAME_REAL`, 33.3 ms) to `WW3D::FractionalSyncMs` and
/// moves the sync time on frames the logic updated (`WW3D::Sync(
/// hasUpdated)`). Its logged sync time is 33.33 ms a frame plus 833
/// (frames 100-3200 of a ShockWave replay), 1 % faster than retail's, so
/// its looping animations (radar dishes) run ahead of retail's and the
/// port's by a growing phase.
const ORACLE_FRAME_LENGTH_MSEC: f32 = MSEC_PER_LOGIC_FRAME;

/// `NAMEKEY_INVALID`.
const NAMEKEY_INVALID: u32 = 0;

/// `BuildAssistant`'s `TOTAL_FRAMES_TO_SELL_OBJECT / 2`, the animation
/// loop duration a sale sets, in logic frames.
const SELL_LOOP_DURATION_FRAMES: u32 = 45;

fn flag(name: &str) -> u32 {
    1 << AC_BITS_NAMES
        .iter()
        .position(|n| *n == name)
        .expect("an animation flag name")
}

/// An animation playing (`Animatable3DObjClass::ModeAnim`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Play {
    pub anim: u32,
    pub frame: f32,
    pub frames: u32,
    pub frame_rate: f32,
    pub mode: usize,
    pub direction: f32,
    pub multiplier: f32,
}

impl Play {
    /// `Is_Animation_Complete`.
    pub(crate) fn complete(&self) -> bool {
        match self.mode {
            ANIM_MODE_ONCE => self.frame == self.frames as f32 - 1.0,
            ANIM_MODE_ONCE_BACKWARDS => self.frame == 0.0,
            _ => false,
        }
    }

    /// `Compute_Current_Frame` after `ms` milliseconds.
    pub fn advance(&mut self, ms: f32) {
        if self.mode == ANIM_MODE_MANUAL {
            return;
        }
        let last = self.frames as f32 - 1.0;
        let mut frame =
            self.frame + self.frame_rate * self.multiplier * self.direction * ms * 0.001;
        match self.mode {
            ANIM_MODE_ONCE => {
                if frame >= last {
                    frame = last;
                }
            }
            ANIM_MODE_LOOP => {
                if frame >= last {
                    frame -= last;
                }
                if frame >= last {
                    frame = 0.0;
                }
            }
            ANIM_MODE_ONCE_BACKWARDS => {
                if frame < 0.0 {
                    frame = 0.0;
                }
            }
            ANIM_MODE_LOOP_BACKWARDS => {
                if frame < 0.0 {
                    frame += last;
                }
                if frame < 0.0 {
                    frame = last;
                }
            }
            ANIM_MODE_LOOP_PINGPONG => {
                if self.direction >= 1.0 {
                    if frame >= last {
                        frame = last * 2.0 - frame;
                        if frame >= last {
                            frame = last;
                        }
                        self.direction = -self.direction;
                    }
                } else if frame < 0.0 {
                    frame = -frame;
                    if frame >= last {
                        frame = 0.0;
                    }
                    self.direction = -self.direction;
                }
            }
            _ => {}
        }
        self.frame = frame;
    }
}

/// One draw module of one drawable.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleAnim {
    pub state: Option<StateRef>,
    /// `m_nextState`: the state after the current one finishes.
    pub next: Option<StateRef>,
    pub shown: Shown,
    /// `m_whichAnimInCurState`.
    which: Option<usize>,
    pub play: Option<Play>,
    /// A `W3DSupplyDraw`'s `m_totalBones` (once counted) and
    /// `m_lastNumberShown`.
    supply: Option<(i32, i32)>,
    /// The sub-objects a `W3DSupplyDraw`'s `doHideShowSubObjs` has hidden
    /// or shown on the current render object, in order; a new render
    /// object starts without them.
    supply_hides: SubObjectOverrides,
}

/// One drawable's draw modules.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectAnim {
    template: usize,
    condition: Option<u128>,
    seen: u32,
    /// The object was on the logic's sell list when last updated.
    selling: bool,
    /// `m_subObjectVec`, as last applied.
    sub_objects: SubObjectOverrides,
    pub modules: Vec<ModuleAnim>,
}

impl ObjectAnim {
    /// The template whose draw modules it runs.
    pub fn template(&self) -> usize {
        self.template
    }

    /// The condition its states were last picked for.
    pub fn condition(&self) -> Option<u128> {
        self.condition
    }
}

/// Every drawable's animation state.
#[derive(Debug, Default)]
pub struct Animator {
    pub objects: HashMap<ObjectId, ObjectAnim>,
    rng: u64,
    tick: u32,
    /// The sync time a logic frame adds: retail's `TheW3DFrameLengthInMsec`
    /// ([`W3D_FRAME_LENGTH_MSEC`]), or the screenshot oracle's
    /// ([`ORACLE_FRAME_LENGTH_MSEC`], [`Animator::oracle_clock`]).
    frame_ms: f32,
}

/// A small generator standing in for `GameClientRandomValue`.
fn next_random(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *state >> 33
}

/// `GameClientRandomValue(lo, hi)`, inclusive.
fn random_int(state: &mut u64, lo: i64, hi: i64) -> i64 {
    if hi <= lo {
        return lo;
    }
    lo + (next_random(state) % (hi - lo + 1) as u64) as i64
}

fn random_real(state: &mut u64, lo: f32, hi: f32) -> f32 {
    if hi <= lo {
        return lo;
    }
    lo + (hi - lo) * (next_random(state) as f32 / (1u64 << 31) as f32)
}

fn maintain_flags() -> u32 {
    flag("MAINTAIN_FRAME_ACROSS_STATES")
        | flag("MAINTAIN_FRAME_ACROSS_STATES2")
        | flag("MAINTAIN_FRAME_ACROSS_STATES3")
        | flag("MAINTAIN_FRAME_ACROSS_STATES4")
}

/// The object's physics speed per frame (`getVelocityMagnitude`).
fn physics_speed(list: &ObjectList, object: usize) -> Option<f32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Physics(p) => {
                let v = p.vel;
                Some((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt())
            }
            _ => None,
        })
}

/// The model conditions of a death that the port's logic leaves to the
/// client: `DYING` while the AI is in `AIDeadState` (`onEnter` sets it,
/// `onExit` clears it; the logic itself clears the firing and moving
/// flags), and a flung slow death's `EXPLODED_FLAILING`, then
/// `EXPLODED_BOUNCING`. The draw module then picks the state's death
/// animation, which runs `ONCE` and holds its last frame while the body
/// sinks and the slow death destroys it.
pub fn death_conditions(list: &ObjectList, object: usize) -> u128 {
    use oxide_hour_logic::art::condition_bit;
    use oxide_hour_logic::module::AiStateId;
    let mut c = 0;
    for m in &list.objects[object].modules {
        match &m.state {
            ModuleState::Ai(ai)
                if ai
                    .machine
                    .as_ref()
                    .is_some_and(|machine| machine.state == AiStateId::Dead) =>
            {
                c |= condition_bit("DYING");
            }
            ModuleState::SlowDeath(s) => {
                if let Some(name) = oxide_hour_logic::slow_death::exploded_condition(s) {
                    c |= condition_bit(name);
                }
            }
            _ => {}
        }
    }
    c
}

/// The drawable conditions `PowerPlantUpdate` sets, which the logic does
/// not keep: `extendRods(true)` sets `POWER_PLANT_UPGRADING` and wakes the
/// update after `RodsExtendTime`, whose `update` then swaps it for
/// `POWER_PLANT_UPGRADED` and sleeps forever; `extendRods(false)` clears
/// both. So an extended module still waiting to wake is upgrading, and one
/// asleep for good is upgraded (the state with the reactor's sparks).
pub fn power_plant_conditions(list: &ObjectList, object: usize) -> u128 {
    use oxide_hour_logic::art::condition_bit;
    use oxide_hour_logic::update::UPDATE_SLEEP_FOREVER;
    let mut c = 0;
    for m in &list.objects[object].modules {
        if !matches!(m.state, ModuleState::PowerPlant { extended: true }) {
            continue;
        }
        let waiting = m
            .update
            .as_ref()
            .is_some_and(|u| u.next_call_frame() < UPDATE_SLEEP_FOREVER);
        c |= condition_bit(if waiting {
            "POWER_PLANT_UPGRADING"
        } else {
            "POWER_PLANT_UPGRADED"
        });
    }
    c
}

/// The drawable conditions `RadarUpdate` sets, which the port's logic
/// leaves to the client: `extendRadar` (from a radar upgrade) sets
/// `RADAR_EXTENDING` as it marks the radar active, and `update`, once the
/// extension is complete, clears it and sets `RADAR_UPGRADED`
/// (RadarUpdate.cpp:74-117). A command center's radar dish draws from
/// them.
pub fn radar_conditions(list: &ObjectList, object: usize) -> u128 {
    let mut c = 0;
    for m in &list.objects[object].modules {
        if let ModuleState::Radar {
            radar_active,
            extend_done_frame,
            extend_complete,
        } = m.state
        {
            c |= radar_state_conditions(radar_active, extend_done_frame, extend_complete);
        }
    }
    c
}

/// One `RadarUpdate`'s conditions: extending from `extendRadar` until the
/// extension completes, then upgraded. `update` zeroes the done frame as
/// it completes and returns early ever after, so an `extendRadar` after
/// that (a done frame again, the extension still complete) sets
/// `RADAR_EXTENDING` beside `RADAR_UPGRADED`, and nothing clears it.
fn radar_state_conditions(
    radar_active: bool,
    extend_done_frame: u32,
    extend_complete: bool,
) -> u128 {
    use oxide_hour_logic::art::condition_bit;
    if extend_complete {
        let again = if extend_done_frame != 0 {
            condition_bit("RADAR_EXTENDING")
        } else {
            0
        };
        condition_bit("RADAR_UPGRADED") | again
    } else if radar_active {
        condition_bit("RADAR_EXTENDING")
    } else {
        0
    }
}

/// The drawable conditions `JetAIUpdate` sets, which the port's logic
/// leaves to the client (they change no logic state):
/// - `JETEXHAUST` while the jet moves with its air locomotor allowed
///   (`JetAIUpdate::update`, JetAIUpdate.cpp:1969: a velocity magnitude
///   over 0 and `ALLOW_AIR_LOCO`), the state whose `ParticleSysBone`s
///   trail the wingtip contrails;
/// - `JETAFTERBURNER` from the pause before takeoff, once its countdown is
///   running (`JetPauseBeforeTakeoffState::update` enables them as it
///   resets its timer, :1378-1381), through the takeoff run, until
///   `JetTakeoffOrLandingState::onExit` turns them off (:902).
pub fn jet_conditions(list: &ObjectList, object: usize) -> u128 {
    use oxide_hour_logic::art::condition_bit;
    use oxide_hour_logic::module::AiStateId;
    let mut c = 0;
    for m in &list.objects[object].modules {
        let ModuleState::Ai(ai) = &m.state else {
            continue;
        };
        let Some(jet) = ai.jet.as_ref() else {
            continue;
        };
        if jet.allow_air_loco && physics_speed(list, object).is_some_and(|v| v > 0.0) {
            c |= condition_bit("JETEXHAUST");
        }
        let afterburners = ai
            .machine
            .as_ref()
            .is_some_and(|machine| match &machine.state {
                AiStateId::PauseBeforeTakeoff(p) => p.reset_timer,
                AiStateId::JetFlight(f) => !f.landing && jet.takeoff_in_progress,
                _ => false,
            });
        if afterburners {
            c |= condition_bit("JETAFTERBURNER");
        }
    }
    c
}

/// `MAX_BONE_GET`: `getPristineBonePositionsForConditionState` returns at
/// most this many bones.
const MAX_BONE_GET: i32 = 64;

/// `getPristineBonePositions(prefix, 1, ...)` on a model whose state makes
/// `prefix` public (`ExtraPublicBone`): its bones `<prefix>01`,
/// `<prefix>02`, ... while they last (`Get_Bone_Index`, the root not
/// counting), at most [`MAX_BONE_GET`].
fn supply_bone_count(skeleton: &Skeleton, prefix: &[u8]) -> i32 {
    // `addPublicBone` ignores an empty name: no pristine bones.
    if prefix.is_empty() {
        return 0;
    }
    let mut count = 0;
    while count < MAX_BONE_GET {
        let mut name = prefix.to_vec();
        name.extend_from_slice(format!("{:02}", count + 1).as_bytes());
        if !skeleton.bone(&name).is_some_and(|bone| bone != 0) {
            break;
        }
        count += 1;
    }
    count
}

/// `W3DSupplyDraw`'s `bonesToShow`: `ceil(m_totalBones * (currentSupply /
/// (float)maxSupply))`, at most `m_totalBones`.
fn supply_bones_to_show(total: i32, max: i32, current: i32) -> i32 {
    let shown = (total as f32 * (current as f32 / max as f32)).ceil();
    // A float past `Int`'s range (no boxes to start with) converts to
    // `INT_MIN` on x86, which `min` keeps.
    let shown = if shown.is_finite() && shown.abs() < 2_147_483_648.0 {
        shown as i32
    } else {
        i32::MIN
    };
    shown.min(total)
}

/// The supply a `SupplyWarehouseDockUpdate` reports to its drawable
/// (`updateDrawableSupplyStatus`): its `StartingBoxes` and the boxes it
/// holds.
pub fn warehouse_supply(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<(i32, i32)> {
    let o = &list.objects[object];
    o.modules.iter().find_map(|m| {
        let ModuleState::Dock(dock) = &m.state else {
            return None;
        };
        if !dock.is_warehouse {
            return None;
        }
        let ModuleKind::Behavior(i) = m.kind else {
            return None;
        };
        let nugget = &ctx.things.templates[o.template].behavior_modules[i];
        match &ctx.things.module_data[nugget.data].data {
            ModuleData::SupplyWarehouseDockUpdate(d) => Some((d.starting_boxes, dock.boxes_stored)),
            _ => None,
        }
    })
}

/// `W3DModelDraw::updateDrawModuleSupplyStatus`'s `CARRYING`, which the
/// port's logic leaves to the client: set while the supply a warehouse,
/// supply truck, Chinook or worker last reported is above 0
/// (`SupplyWarehouseDockUpdate`, `SupplyTruckAIUpdate` and
/// `WorkerAIUpdate` report each change of their boxes).
pub fn supply_conditions(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> u128 {
    use oxide_hour_logic::art::condition_bit;
    let carrying = warehouse_supply(list, ctx, object).is_some_and(|(_, boxes)| boxes > 0)
        || list.objects[object]
            .modules
            .iter()
            .any(|m| matches!(&m.state, ModuleState::Ai(ai) if ai.number_boxes > 0));
    if carrying {
        condition_bit("CARRYING")
    } else {
        0
    }
}

/// The conditions `AIDeadState::onEnter` clears as it sets `DYING`
/// ("dying objects are NEVER firing, surrendered, etc"): the weapon
/// slots' using, firing, between-shots, reloading and pre-attack states
/// and `MOVING`. Nothing sets them again on a dead object, so a drawable
/// whose object is in the dead state keeps none of them.
pub fn dead_cleared_conditions(list: &ObjectList, object: usize) -> u128 {
    use oxide_hour_logic::art::condition_bit;
    if death_conditions(list, object) & condition_bit("DYING") == 0 {
        return 0;
    }
    let mut c = condition_bit("MOVING");
    for slot in ["A", "B", "C"] {
        for state in [
            "USING_WEAPON_",
            "FIRING_",
            "BETWEEN_FIRING_SHOTS_",
            "RELOADING_",
            "PREATTACK_",
        ] {
            c |= condition_bit(&format!("{state}{slot}"));
        }
    }
    c
}

/// `getTurretRotAndPitch` for each turret, 0 without one.
/// The drawable's `m_subObjectVec` as its object's `SubObjectsUpgrade`
/// modules leave it: each executed one, in module order, runs
/// `showSubObject(name, true)` for its `ShowSubObjects` and then
/// `showSubObject(name, false)` for its `HideSubObjects`. A name already
/// listed (`stricmp`) changes in place; a new one is appended.
/// Upgrades that execute on different frames apply in that order in
/// retail, and module order is taken here; the conflicting-upgrade check
/// at execution is not repeated.
pub fn upgrade_sub_objects(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> SubObjectOverrides {
    let o = &list.objects[object];
    let things = ctx.things;
    let mut vec: SubObjectOverrides = Vec::new();
    for m in &o.modules {
        if !m.upgrade.as_ref().is_some_and(|u| u.executed) {
            continue;
        }
        let ModuleKind::Behavior(i) = m.kind else {
            continue;
        };
        let nugget = &things.templates[o.template].behavior_modules[i];
        let ModuleData::SubObjectsUpgrade(d) = &things.module_data[nugget.data].data else {
            continue;
        };
        for name in &d.show_sub_object_names {
            show_sub_object(&mut vec, name, true);
        }
        for name in &d.hide_sub_object_names {
            show_sub_object(&mut vec, name, false);
        }
    }
    vec
}

/// `W3DModelDraw::showSubObject`: an empty name does nothing; a listed one
/// (compared without case) changes in place, otherwise it is appended.
fn show_sub_object(vec: &mut SubObjectOverrides, name: &[u8], show: bool) {
    if name.is_empty() {
        return;
    }
    let name = name.to_ascii_lowercase();
    match vec.iter_mut().find(|(n, _)| *n == name) {
        Some(entry) => entry.1 = !show,
        None => vec.push((name, !show)),
    }
}

pub fn turret_angles(list: &ObjectList, object: usize) -> [(f32, f32); 2] {
    let mut out = [(0.0, 0.0); 2];
    if let Some(m) = oxide_hour_logic::pathfind::ai_module(list, object) {
        if let ModuleState::Ai(ai) = &list.objects[object].modules[m].state {
            for (i, t) in ai.turrets.iter().enumerate() {
                if let Some(t) = t {
                    out[i] = (t.angle, t.pitch);
                }
            }
        }
    }
    out
}

/// A rotation about z by `a` radians (`Matrix3D::Rotate_Z` of the identity).
pub fn rotate_z(a: f32) -> Rows {
    let (s, c) = a.sin_cos();
    [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
}

/// A rotation about y by `a` radians (`Matrix3D::Rotate_Y`).
pub fn rotate_y(a: f32) -> Rows {
    let (s, c) = a.sin_cos();
    [[c, 0.0, s, 0.0], [0.0, 1.0, 0.0, 0.0], [-s, 0.0, c, 0.0]]
}

struct Env<'a, 'b> {
    fs: &'a mut FileSystem,
    lib: &'a mut ModelLibrary,
    ctx: &'a NewObjectContext<'b>,
    template: usize,
    module: usize,
    rng: &'a mut u64,
    /// The drawable's `m_subObjectVec` ([`upgrade_sub_objects`]).
    sub_objects: &'a [(Vec<u8>, bool)],
    /// Its condition has `NIGHT`: its headlights show
    /// (`replaceModelConditionState`'s `m_hideHeadlights`).
    night: bool,
}

impl Env<'_, '_> {
    fn info(&self, s: StateRef) -> Option<&ModelConditionInfo> {
        self.lib.state_info(self.template, self.module, s)
    }

    fn model_name(&self, s: StateRef) -> Option<Vec<u8>> {
        self.info(s).map(|i| i.model_name.clone())
    }
}

impl ModuleAnim {
    fn new() -> Self {
        Self {
            state: None,
            next: None,
            shown: Shown::Nothing,
            which: None,
            play: None,
            supply: None,
            supply_hides: Vec::new(),
        }
    }

    /// The overrides the current render object shows with: a supply
    /// draw's own hides, then the drawable's `m_subObjectVec`, which
    /// `doHideShowSubObjs` applies again after them (`updateSubObjects`).
    fn overrides(&self, env: &Env<'_, '_>) -> SubObjectOverrides {
        self.supply_hides
            .iter()
            .chain(env.sub_objects)
            .cloned()
            .collect()
    }

    /// `W3DSupplyDraw::updateDrawModuleSupplyStatus`: the first call counts
    /// the pristine bones `<prefix>01`, `<prefix>02`, ... and takes them
    /// all as shown; each call shows `ceil(total * current / max)` of them
    /// (at most all), hiding or showing the sub-objects of the same names
    /// between the last count and the new one on the current render
    /// object. `SupplyWarehouseDockUpdate` calls it as the object is made
    /// and whenever its boxes change; a call with an unchanged count does
    /// nothing, so calling it every frame is the same.
    fn update_supply(&mut self, env: &mut Env<'_, '_>, prefix: &[u8], max: i32, current: i32) {
        let Shown::Model(model) = self.shown else {
            return;
        };
        let (total, last) = *self.supply.get_or_insert_with(|| {
            let total = supply_bone_count(env.lib.skeleton(model), prefix);
            (total, total)
        });
        let shown = supply_bones_to_show(total, max, current);
        if shown == last {
            return;
        }
        let (low, high) = (last.min(shown), last.max(shown));
        let hide = shown < last;
        for index in low + 1..=high {
            let mut name = prefix.to_ascii_lowercase();
            name.extend_from_slice(format!("{index:02}").as_bytes());
            show_sub_object(&mut self.supply_hides, &name, !hide);
        }
        self.supply = Some((total, shown));
        let Some(state) = self.state else {
            return;
        };
        let overrides = self.overrides(env);
        self.shown = env.lib.state_model_with(
            env.fs,
            env.ctx.things,
            env.template,
            env.module,
            state,
            &overrides,
            env.night,
        );
    }

    /// `isAnimationComplete`: true without a model; an HLod without an
    /// animation (the base pose) is not complete.
    fn complete(&self) -> bool {
        match self.shown {
            Shown::Model(_) => self.play.is_some_and(|p| p.complete()),
            _ => true,
        }
    }

    /// `getCurrentAnimFraction`.
    fn anim_fraction(&self, env: &Env<'_, '_>) -> f32 {
        let Some(cur) = self.state.and_then(|s| env.info(s)) else {
            return -1.0;
        };
        if cur.flags & maintain_flags() == 0 {
            return -1.0;
        }
        match (self.shown, self.play) {
            (Shown::Model(_), Some(p)) => {
                if p.frame < 0.0 {
                    0.0
                } else if p.frame >= p.frames as f32 {
                    1.0
                } else {
                    p.frame / (p.frames as f32 - 1.0)
                }
            }
            (Shown::Model(_), None) => 0.0,
            _ => -1.0,
        }
    }

    /// `W3DModelDraw::updateSubObjects`: the current state's render
    /// object (its animation playing on) with the drawable's overrides
    /// applied anew.
    fn update_sub_objects(&mut self, env: &mut Env<'_, '_>) {
        let Some(state) = self.state else {
            return;
        };
        if let Shown::Model(_) = self.shown {
            let overrides = self.overrides(env);
            self.shown = env.lib.state_model_with(
                env.fs,
                env.ctx.things,
                env.template,
                env.module,
                state,
                &overrides,
                env.night,
            );
        }
    }

    /// `W3DModelDraw::setModelState`.
    fn set_model_state(&mut self, env: &mut Env<'_, '_>, new: StateRef) {
        let mut new = new;
        let mut next = None;
        if let Some(cur) = self.state {
            if (cur == new && self.next.is_none()) || self.next == Some(new) {
                return;
            }
            if let (Some(c), Some(n)) = (env.info(cur), env.info(new)) {
                let (c_key, n_key) = (c.transition_key, n.transition_key);
                let invalid = NAMEKEY_INVALID;
                if new != cur
                    && n.allow_to_finish_key != invalid
                    && n.allow_to_finish_key == c_key
                    && matches!(self.shown, Shown::Model(_))
                    && !self.complete()
                {
                    self.next = Some(new);
                    return;
                }
                if new != cur && c_key != invalid && n_key != invalid {
                    let sig = (u64::from(c_key) << 32) | u64::from(n_key);
                    if env
                        .lib
                        .module_data(env.template, env.module)
                        .is_some_and(|d| d.transition_map.contains_key(&sig))
                    {
                        next = Some(new);
                        new = StateRef::Transition(sig);
                    }
                }
            }
        }
        let prev_fraction = self.anim_fraction(env);
        let model_changed = match self.state {
            None => true,
            Some(cur) => env.model_name(cur) != env.model_name(new) || cur == StateRef::Fixed,
        };
        // A new render object has none of the supply draw's hides.
        if model_changed {
            self.supply_hides.clear();
        }
        let overrides = self.overrides(env);
        let shown = env.lib.state_model_with(
            env.fs,
            env.ctx.things,
            env.template,
            env.module,
            new,
            &overrides,
            env.night,
        );
        if model_changed || shown != self.shown {
            // A new render object, in its base pose.
            if model_changed {
                self.play = None;
            }
            self.shown = shown;
        }
        let prev = self.state;
        self.state = Some(new);
        self.next = next;
        self.adjust_animation(env, prev, prev_fraction);
    }

    /// `W3DModelDraw::adjustAnimation`.
    fn adjust_animation(
        &mut self,
        env: &mut Env<'_, '_>,
        prev: Option<StateRef>,
        prev_fraction: f32,
    ) {
        let Some(cur_ref) = self.state else { return };
        let Some(cur) = env.info(cur_ref).cloned() else {
            return;
        };
        let count = cur.animations.len();
        if count == 0 {
            return;
        }
        let which = if count == 1 {
            0
        } else if prev == Some(cur_ref) {
            let avoid = self.which;
            let mut w = self.which.unwrap_or(0);
            while Some(w) == avoid {
                w = random_int(env.rng, 0, count as i64 - 1) as usize;
            }
            w
        } else {
            random_int(env.rng, 0, count as i64 - 1) as usize
        };
        self.which = Some(which);
        if !matches!(self.shown, Shown::Model(_)) {
            return;
        }
        let Some(anim_id) = env.lib.animation(env.fs, &cur.animations[which].name) else {
            return;
        };
        let anim = env.lib.anim(anim_id);
        let frames = anim.num_frames.max(1);
        let frame_rate = anim.frame_rate;
        let mut start = 0i64;
        if cur.mode == ANIM_MODE_ONCE_BACKWARDS || cur.mode == ANIM_MODE_LOOP_BACKWARDS {
            start = i64::from(frames) - 1;
        }
        let prev_flags = prev.and_then(|p| env.info(p)).map(|p| p.flags);
        let maintain = maintain_flags();
        if cur.flags & flag("RANDOMSTART") != 0 {
            start = random_int(env.rng, 0, i64::from(frames) - 1);
        } else if cur.flags & flag("START_FRAME_FIRST") != 0 {
            start = 0;
        } else if cur.flags & flag("START_FRAME_LAST") != 0 {
            start = i64::from(frames) - 1;
        } else if let Some(pf) = prev_flags.filter(|_| prev != Some(cur_ref)) {
            if cur.flags & maintain != 0
                && pf & maintain != 0
                && cur.flags & pf & maintain != 0
                && prev_fraction >= 0.0
            {
                // REAL_TO_INT(fraction * frames - 1).
                start = (prev_fraction * frames as f32 - 1.0).round() as i64;
            }
        }
        let mode = cur.mode;
        let mut play = Play {
            anim: anim_id,
            frame: start as f32,
            frames,
            frame_rate,
            mode,
            direction: if mode < ANIM_MODE_LOOP_BACKWARDS {
                1.0
            } else {
                -1.0
            },
            multiplier: 1.0,
        };
        play.multiplier = random_real(
            env.rng,
            cur.anim_min_speed_factor,
            cur.anim_max_speed_factor,
        );
        self.play = Some(play);
    }

    /// `W3DModelDraw::setAnimationLoopDuration` (`NO_DURATIONS_ON_
    /// TRANSITIONS` is never defined): `setCurAnimDurationInMsec` of
    /// `ceilf(frames * MSEC_PER_LOGICFRAME_REAL)`, which retimes the
    /// animation the render object plays, if any.
    fn set_animation_loop_duration(&mut self, frames: u32) {
        let desired = (frames as f32 * MSEC_PER_LOGIC_FRAME).ceil();
        if let (Shown::Model(_), Some(play)) = (self.shown, self.play.as_mut()) {
            let natural = play.frames as f32 * 1000.0 / play.frame_rate;
            if natural > 0.0 && desired > 0.0 {
                play.multiplier = natural / desired;
            }
        }
    }

    /// `doDrawModule`'s animation part, then a logic frame of playback.
    fn draw_frame(&mut self, env: &mut Env<'_, '_>, speed: Option<f32>, frame_ms: f32) {
        if self.complete() {
            if self.state.is_some() {
                if let Some(next) = self.next.take() {
                    self.set_model_state(env, next);
                }
            }
            if matches!(self.shown, Shown::Model(_)) {
                if let (Some(s), Some(which)) = (self.state, self.which) {
                    if let Some(info) = env.info(s) {
                        let idle = info.animations.get(which).is_some_and(|a| a.is_idle);
                        let restart = info.flags & flag("RESTART_ANIM_WHEN_COMPLETE") != 0;
                        if idle || restart {
                            self.adjust_animation(env, Some(s), -1.0);
                        }
                    }
                }
            }
        }
        // adjustAnimSpeedToMovementSpeed.
        if let (Some(s), Some(which), Some(play)) = (self.state, self.which, self.play.as_mut()) {
            let dist = env
                .info(s)
                .and_then(|i| i.animations.get(which))
                .map_or(0.0, |a| a.distance_covered);
            if dist > 0.0 {
                if let Some(v) = speed.filter(|&v| v > 0.0) {
                    let desired = dist / v * MSEC_PER_LOGIC_FRAME;
                    let natural = play.frames as f32 * 1000.0 / play.frame_rate;
                    if natural > 0.0 && desired > 0.0 {
                        play.multiplier = natural / desired;
                    }
                }
            }
        }
        if let Some(play) = self.play.as_mut() {
            play.advance(frame_ms);
        }
    }
}

impl Animator {
    pub fn new() -> Self {
        Self {
            objects: HashMap::new(),
            rng: 0x2545_f491_4f6c_dd1d,
            tick: 0,
            frame_ms: W3D_FRAME_LENGTH_MSEC,
        }
    }

    /// Steps the animations by the screenshot oracle's clock instead of
    /// retail's, for comparisons with its shots (`watch3d --oracle-clock`).
    pub fn oracle_clock(mut self) -> Self {
        self.frame_ms = ORACLE_FRAME_LENGTH_MSEC;
        self
    }

    /// One logic frame for the drawable of `object` under `condition`.
    pub fn update_object(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        lib: &mut ModelLibrary,
        object: usize,
        condition: u128,
    ) {
        let o = &list.objects[object];
        // A disguised object's drawable is its disguise's
        // (`StealthUpdate::changeVisualDisguise` makes a new one).
        let template = drawn_template(list, object);
        let (tick, frame_ms) = (self.tick, self.frame_ms);
        let count = lib.module_count(ctx.things, template);
        let entry = self.objects.entry(o.id).or_insert_with(|| ObjectAnim {
            template,
            condition: None,
            seen: tick,
            selling: false,
            sub_objects: Vec::new(),
            modules: Vec::new(),
        });
        if entry.template != template || entry.modules.len() != count {
            *entry = ObjectAnim {
                template,
                condition: None,
                seen: tick,
                selling: false,
                sub_objects: Vec::new(),
                modules: (0..count).map(|_| ModuleAnim::new()).collect(),
            };
        }
        entry.seen = tick;
        let changed = entry.condition != Some(condition);
        // The sale's two setAnimationLoopDuration calls follow its
        // condition changes: when it starts, and when it sets SOLD.
        let selling = list.sell_list.iter().any(|s| s.id == o.id);
        let sold = oxide_hour_logic::art::condition_bit("SOLD");
        let loop_duration = selling
            && (!entry.selling
                || (condition & sold != 0 && entry.condition.is_some_and(|c| c & sold == 0)));
        entry.selling = selling;
        entry.condition = Some(condition);
        let speed = physics_speed(list, object);
        let debris = o.debris.as_ref().map(|d| lib.debris_state(&d.model));
        // An upgrade's `showSubObject`s take effect at once
        // (`updateSubObjects`), on the render object each module shows.
        let sub_objects = upgrade_sub_objects(list, ctx, object);
        let supply = warehouse_supply(list, ctx, object);
        let subs_changed = sub_objects != entry.sub_objects;
        if subs_changed {
            entry.sub_objects = sub_objects;
        }
        let night = condition & oxide_hour_logic::art::condition_bit("NIGHT") != 0;
        for (module, m) in entry.modules.iter_mut().enumerate() {
            let mut env = Env {
                fs,
                lib,
                ctx,
                template,
                module,
                rng: &mut self.rng,
                sub_objects: &entry.sub_objects,
                night,
            };
            if subs_changed && !changed {
                m.update_sub_objects(&mut env);
            }
            // `W3DModelDraw`'s constructor starts in the state for no
            // condition at all, so that a new drawable's first condition
            // plays its transition from there (a war factory's scaffold
            // rising out of the ground).
            if m.state.is_none() && debris.is_none() {
                if let Some(empty) = env.lib.best_state(template, module, 0) {
                    m.set_model_state(&mut env, empty);
                }
            }
            if changed {
                let best = match env.lib.best_state(template, module, condition) {
                    Some(StateRef::Fixed) if debris.is_some() => debris,
                    best => best,
                };
                if let Some(best) = best {
                    m.set_model_state(&mut env, best);
                }
            }
            if loop_duration {
                m.set_animation_loop_duration(SELL_LOOP_DURATION_FRAMES);
            }
            if let (Some((max, current)), Some(prefix)) =
                (supply, env.lib.supply_bone_prefix(template, module))
            {
                let public = env.lib.module_data(template, module).is_some_and(|d| {
                    d.extra_public_bones
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(prefix))
                });
                // Bones are pristine only when the module makes them public.
                let prefix = if public { prefix.to_vec() } else { Vec::new() };
                m.update_supply(&mut env, &prefix, max, current);
            }
            m.draw_frame(&mut env, speed, frame_ms);
        }
    }

    /// Ends a logic frame: drawables not seen in it are gone.
    /// Keeps a contained object's draw modules as they are this frame:
    /// its drawable lives on while it is hidden inside its container.
    pub fn keep(&mut self, id: ObjectId) {
        if let Some(o) = self.objects.get_mut(&id) {
            o.seen = self.tick;
        }
    }

    pub fn end_frame(&mut self) {
        let tick = self.tick;
        self.objects.retain(|_, o| o.seen == tick);
        self.tick = self.tick.wrapping_add(1);
    }

    /// The object's draw modules, if it has been updated.
    pub fn object(&self, id: ObjectId) -> Option<&ObjectAnim> {
        self.objects.get(&id)
    }
}

/// The captured turret bones of a state (`info`) on its model's
/// `skeleton`: each bone with its control transform.
pub fn turret_captures(
    info: &ModelConditionInfo,
    skeleton: &Skeleton,
    name_keys: &oxide_hour_core::name_key::NameKeyGenerator,
    angles: [(f32, f32); 2],
    out: &mut Vec<(usize, Rows)>,
) {
    let invalid = NAMEKEY_INVALID;
    for (t, &(angle, pitch)) in info.turrets.iter().zip(angles.iter()) {
        let bone = |key| {
            if key == invalid {
                return None;
            }
            let name = name_keys.key_to_name(key)?;
            skeleton.bone(name).filter(|&b| b > 0)
        };
        if let Some(b) = bone(t.angle_key) {
            out.push((b, rotate_z(angle + t.art_angle)));
        }
        if let Some(b) = bone(t.pitch_key) {
            out.push((b, rotate_y(-(pitch + t.art_pitch))));
        }
    }
}

/// The template of the object's drawable, whose draw modules the client
/// runs: its own, or while it is disguised its disguise's
/// ([`oxide_hour_logic::art::drawable_template`]).
pub fn drawn_template(list: &ObjectList, object: usize) -> usize {
    oxide_hour_logic::art::drawable_template(list, object)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A supply dock's skeleton: the root, a pad bone, then `SUP01` to
    /// `SUP64` as ZBSupplyDK_B has them (named in any case), and a gap
    /// after them that ends the count.
    fn supply_skeleton(boxes: usize) -> Skeleton {
        let mut s = Skeleton::single();
        let mut names = vec![b"pad".to_vec()];
        names.extend((1..=boxes).map(|i| format!("Sup{i:02}").into_bytes()));
        names.push(b"sup99".to_vec());
        for name in names {
            s.parents.push(Some(0));
            s.base.push(s.base[0]);
            s.names.push(name.to_ascii_lowercase());
        }
        s
    }

    #[test]
    fn a_radar_extends_after_its_upgrade_then_shows_upgraded() {
        use oxide_hour_logic::art::condition_bit;
        // No upgrade: the command center's radar dish module draws nothing.
        assert_eq!(radar_state_conditions(false, 0, false), 0);
        // extendRadar: active, extending until its done frame passes.
        assert_eq!(
            radar_state_conditions(true, 400, false),
            condition_bit("RADAR_EXTENDING")
        );
        // update: extending cleared, upgraded set, the done frame zeroed.
        assert_eq!(
            radar_state_conditions(true, 0, true),
            condition_bit("RADAR_UPGRADED")
        );
        assert_ne!(condition_bit("RADAR_UPGRADED"), 0);
    }

    #[test]
    fn a_radar_extended_again_after_completing_keeps_both_conditions() {
        use oxide_hour_logic::art::condition_bit;
        // A second extendRadar sets RADAR_EXTENDING and a done frame;
        // update, the extension already complete, never clears it.
        assert_eq!(
            radar_state_conditions(true, 900, true),
            condition_bit("RADAR_UPGRADED") | condition_bit("RADAR_EXTENDING")
        );
    }

    #[test]
    fn a_supply_draw_counts_its_numbered_public_bones() {
        assert_eq!(supply_bone_count(&supply_skeleton(64), b"SUP"), 64);
        assert_eq!(supply_bone_count(&supply_skeleton(10), b"sup"), 10);
        // `MAX_BONE_GET` caps the count.
        assert_eq!(supply_bone_count(&supply_skeleton(80), b"SUP"), 64);
        // No prefix (a supply pile's commented-out one): nothing public.
        assert_eq!(supply_bone_count(&supply_skeleton(64), b""), 0);
    }

    #[test]
    fn a_supply_draw_shows_its_share_of_the_boxes_rounded_up() {
        // A full dock shows every box; an empty one none.
        assert_eq!(supply_bones_to_show(64, 400, 400), 64);
        assert_eq!(supply_bones_to_show(64, 400, 0), 0);
        // ceil(64 * 0.5) and ceil(64 * 1/3 = 21.33).
        assert_eq!(supply_bones_to_show(64, 400, 200), 32);
        assert_eq!(supply_bones_to_show(64, 300, 100), 22);
        // One box left still shows one.
        assert_eq!(supply_bones_to_show(64, 400, 1), 1);
        // More than it started with (a refilled dock) shows them all.
        assert_eq!(supply_bones_to_show(64, 400, 800), 64);
        // No bones: nothing to show or hide.
        assert_eq!(supply_bones_to_show(0, 400, 200), 0);
    }

    #[test]
    fn show_sub_object_changes_a_listed_name_in_place() {
        // A Helix's addon upgrades, one after another: each shows its own
        // sub-objects and hides the others' (case aside, one entry each).
        let mut vec = Vec::new();
        show_sub_object(&mut vec, b"Gattling", true);
        show_sub_object(&mut vec, b"Bunker", false);
        show_sub_object(&mut vec, b"", true);
        assert_eq!(
            vec,
            [(b"gattling".to_vec(), false), (b"bunker".to_vec(), true)]
        );
        show_sub_object(&mut vec, b"GATTLING", false);
        show_sub_object(&mut vec, b"bunker", true);
        assert_eq!(
            vec,
            [(b"gattling".to_vec(), true), (b"bunker".to_vec(), false)]
        );
    }

    fn play(mode: usize, frame: f32) -> Play {
        Play {
            anim: 0,
            frame,
            frames: 11,
            frame_rate: 30.0,
            mode,
            direction: if mode < ANIM_MODE_LOOP_BACKWARDS {
                1.0
            } else {
                -1.0
            },
            multiplier: 1.0,
        }
    }

    /// Retail steps 33 ms a frame; the screenshot oracle's 33.3 runs a
    /// second ahead every 3000 frames (its logged sync time: 100 833 ms at
    /// frame 3000, 833 of them before the first frame).
    #[test]
    fn the_oracle_clock_runs_one_percent_ahead_of_retails() {
        let (retail, oracle) = (Animator::new(), Animator::new().oracle_clock());
        assert_eq!(retail.frame_ms, 33.0);
        let ahead = (oracle.frame_ms - retail.frame_ms) * 3000.0;
        assert!((ahead - 1000.0).abs() < 0.1, "{ahead}");
    }

    #[test]
    fn frames_advance_and_wrap_by_mode() {
        // 30 fps for 100 ms is 3 frames.
        let mut p = play(ANIM_MODE_LOOP, 8.0);
        p.advance(100.0);
        assert!((p.frame - 1.0).abs() < 1e-4, "{}", p.frame);
        let mut p = play(ANIM_MODE_ONCE, 8.0);
        p.advance(100.0);
        assert_eq!(p.frame, 10.0);
        assert!(p.complete());
        let mut p = play(ANIM_MODE_ONCE_BACKWARDS, 2.0);
        p.advance(100.0);
        assert_eq!(p.frame, 0.0);
        assert!(p.complete());
        let mut p = play(ANIM_MODE_LOOP_PINGPONG, 9.0);
        p.advance(100.0);
        assert!((p.frame - 8.0).abs() < 1e-4);
        assert_eq!(p.direction, -1.0);
        let mut p = play(ANIM_MODE_LOOP_BACKWARDS, 1.0);
        p.advance(100.0);
        assert!((p.frame - 8.0).abs() < 1e-4);
        let mut p = play(ANIM_MODE_MANUAL, 4.0);
        p.advance(100.0);
        assert_eq!(p.frame, 4.0);
    }

    #[test]
    fn a_sale_retimes_the_playing_animation() {
        // 11 frames at 30 fps last 366.67 ms naturally; a sale's 45
        // frames are ceilf(45 * 33.333) = 1500 ms.
        let mut m = ModuleAnim::new();
        m.shown = Shown::Model(0);
        m.play = Some(play(ANIM_MODE_ONCE, 0.0));
        m.set_animation_loop_duration(SELL_LOOP_DURATION_FRAMES);
        let multiplier = m.play.unwrap().multiplier;
        assert!((multiplier - 11.0 * 1000.0 / 30.0 / 1500.0).abs() < 1e-6);
        // Without a model nothing plays to retime.
        let mut m = ModuleAnim::new();
        m.play = Some(play(ANIM_MODE_ONCE, 0.0));
        m.set_animation_loop_duration(SELL_LOOP_DURATION_FRAMES);
        assert_eq!(m.play.unwrap().multiplier, 1.0);
    }

    #[test]
    fn turret_rotations_turn_the_right_way() {
        let z = rotate_z(std::f32::consts::FRAC_PI_2);
        // +x turns to +y.
        assert!((z[1][0] - 1.0).abs() < 1e-6);
        let y = rotate_y(std::f32::consts::FRAC_PI_2);
        // +x turns to -z.
        assert!((y[2][0] + 1.0).abs() < 1e-6);
    }
}
