// Based on EA's SpecialAbilityUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpecialAbilityUpdate`: what a unit does for a special power it must walk
//! up to and work at: approach, unpack, prepare, trigger, pack, finish. Of the
//! powers, a bomb truck's disguise, Black Lotus's cash theft, capture of a
//! building and vehicle disable, the infantry's capture of a building, the
//! mine-clearing charges (TNT, timed, booby trap and remote), the Helix's
//! napalm bomb and the Missile Defender's laser-guided missiles are ported.
//! Those are every power type the original's switches name; a power type they
//! do not name still stops by name when ordered. Persistent preparation
//! repeats its trigger, holding the countdown until the power recharges when
//! the data asks it to. A targetless remote trigger blows the charges already
//! placed without revealing a saboteur that loses stealth on triggering.
//! The laser drawables, the capture's flashing and the disable particle
//! systems themselves are the client's, and its sounds client-only events;
//! the particles' offset still draws from the logic stream.

use crate::art::condition_bit;
use crate::module::{CommandSource, ModuleState};
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use crate::pathfind::{ai_module, PATHFIND_CELL_SIZE_F};
use crate::player::Relationship;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::{ModuleData, SpecialAbilityUpdateModuleData};
use oxide_hour_data::special_power::SPECIAL_POWER_NAMES;
use oxide_hour_data::thing::{GeometryInfo, GEOMETRY_BOX};
use std::io;

/// `SPECIAL_ABILITY_HUGE_DISTANCE`.
const HUGE_DISTANCE: f32 = 10_000_000.0;

/// `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING`.
const BLACKLOTUS_CAPTURE: &str = "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING";

/// `SPECIAL_BLACKLOTUS_STEAL_CASH_HACK`.
const BLACKLOTUS_STEAL_CASH: &str = "SPECIAL_BLACKLOTUS_STEAL_CASH_HACK";

/// `SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK`.
const BLACKLOTUS_DISABLE_VEHICLE: &str = "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK";

/// `SPECIAL_HACKER_DISABLE_BUILDING`.
const HACKER_DISABLE: &str = "SPECIAL_HACKER_DISABLE_BUILDING";

/// `DISABLED_HACKED`, the second entry of `DISABLED_NAMES`.
const DISABLED_HACKED: usize = 1;

/// `SPECIAL_INFANTRY_CAPTURE_BUILDING`.
const INFANTRY_CAPTURE: &str = "SPECIAL_INFANTRY_CAPTURE_BUILDING";

/// `SPECIAL_HELIX_NAPALM_BOMB`.
const HELIX_NAPALM_BOMB: &str = "SPECIAL_HELIX_NAPALM_BOMB";

/// `SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES`.
const MISSILE_DEFENDER: &str = "SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES";

/// `SPECIAL_DISGUISE_AS_VEHICLE`.
const DISGUISE_AS_VEHICLE: &str = "SPECIAL_DISGUISE_AS_VEHICLE";

/// `SPECIAL_TANKHUNTER_TNT_ATTACK`.
const TANKHUNTER_TNT: &str = "SPECIAL_TANKHUNTER_TNT_ATTACK";

/// `SPECIAL_TIMED_CHARGES`.
const TIMED_CHARGES: &str = "SPECIAL_TIMED_CHARGES";

/// `SPECIAL_BOOBY_TRAP`.
const BOOBY_TRAP: &str = "SPECIAL_BOOBY_TRAP";

/// `SPECIAL_REMOTE_CHARGES`.
const REMOTE_CHARGES: &str = "SPECIAL_REMOTE_CHARGES";

/// Every `SpecialPowerType` the original's `SpecialAbilityUpdate` switches
/// name, and therefore every kind this module admits. A power type outside
/// this list is not a stock ability of this module and still stops by name.
const PORTED_ABILITIES: [&str; 12] = [
    DISGUISE_AS_VEHICLE,
    BLACKLOTUS_CAPTURE,
    BLACKLOTUS_STEAL_CASH,
    BLACKLOTUS_DISABLE_VEHICLE,
    HACKER_DISABLE,
    INFANTRY_CAPTURE,
    HELIX_NAPALM_BOMB,
    MISSILE_DEFENDER,
    TANKHUNTER_TNT,
    TIMED_CHARGES,
    BOOBY_TRAP,
    REMOTE_CHARGES,
];

/// The powers `initiateIntentToDoSpecialPower` turns off on another module.
const EXCLUSIVE_ABILITIES: [&str; 7] = [
    BLACKLOTUS_DISABLE_VEHICLE,
    BLACKLOTUS_STEAL_CASH,
    BLACKLOTUS_CAPTURE,
    REMOTE_CHARGES,
    TIMED_CHARGES,
    INFANTRY_CAPTURE,
    BOOBY_TRAP,
];

fn unsupported(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, what)
}

/// `PackingState`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PackingState {
    #[default]
    None,
    Packing,
    Unpacking,
    Packed,
    Unpacked,
}

/// `SpecialAbilityUpdate`'s state.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialAbility {
    pub active: bool,
    pub prep_frames: u32,
    pub anim_frames: u32,
    pub target: ObjectId,
    pub target_pos: [f32; 3],
    pub no_target_command: bool,
    pub packing: PackingState,
    pub facing_initiated: bool,
    pub facing_complete: bool,
    pub within_start_ability_range: bool,
    /// `m_doDisableFXParticles`: starts true, as the original's constructor
    /// does; a small structure toggles it on each disable trigger.
    pub do_disable_fx_particles: bool,
    /// `m_specialObjectIDList`: the objects this ability made, in order.
    pub special_object_ids: Vec<ObjectId>,
    /// `m_captureFlashPhase`: a building capture's flash counter. Saved, but
    /// only its wraps reach anyone: each plays the defector tick.
    pub capture_flash_phase: f32,
}

impl Default for SpecialAbility {
    fn default() -> Self {
        Self {
            active: false,
            prep_frames: 0,
            anim_frames: 0,
            target: INVALID_ID,
            target_pos: [0.0; 3],
            no_target_command: false,
            packing: PackingState::None,
            facing_initiated: false,
            facing_complete: false,
            within_start_ability_range: false,
            do_disable_fx_particles: true,
            special_object_ids: Vec::new(),
            capture_flash_phase: 0.0,
        }
    }
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut SpecialAbility {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SpecialAbility(state) => state,
        _ => unreachable!("a special ability"),
    }
}

/// `SpecialAbilityUpdate::validateSpecialObjects`: forget the ids of
/// special objects that have left the object list.
fn validate_special_objects(list: &mut ObjectList, object: usize, module: usize) {
    let ids = state(list, object, module).special_object_ids.clone();
    let live: Vec<ObjectId> = ids
        .into_iter()
        .filter(|&id| list.find(id).is_some())
        .collect();
    state(list, object, module).special_object_ids = live;
}

/// `SpecialAbilityUpdate::killSpecialObjects`: destroy every object this
/// ability made and clear the list. Removing the Missile Defender's laser
/// locks its primary weapon temporarily, wherever the laser is removed from:
/// `endPreparation`, `onExit`, or `createSpecialObject` making room for a
/// new laser as the next preparation starts (`ea-SpecialAbilityUpdate.cpp:
/// 1685-1720`). The original does so even though the primary was not the
/// locked one.
fn kill_special_objects(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    let ids = std::mem::take(&mut state(list, object, module).special_object_ids);
    for id in ids {
        if let Some(made) = list.find(id) {
            crate::destroy::destroy_object(list, ctx, made)?;
        }
    }
    if power_type(ctx, data) == Some(MISSILE_DEFENDER) {
        crate::ai::attack::update_weapon_set(list, ctx, object);
        if list.objects[object].weapon_set.weapons[0].is_some() {
            crate::weapon::set_weapon_lock(
                &mut list.objects[object].weapon_set,
                0,
                crate::weapon::WeaponLock::Temporarily,
            );
        }
    }
    Ok(())
}

/// `SpecialAbilityUpdate::endPreparation`: the powers whose special object is
/// a laser or data stream do not keep it past the preparation; placed charges
/// do.
fn end_preparation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    // `removeAudioEvent` of the preparation's loop.
    let holder = list.objects[object].id;
    list.fx_events
        .push(crate::fx_events::FxEvent::HeldSoundStop {
            holder,
            slot: crate::fx_events::HeldSound::SpecialAbilityPrep,
        });
    match power_type(ctx, data) {
        Some(
            MISSILE_DEFENDER
            | HACKER_DISABLE
            | BLACKLOTUS_DISABLE_VEHICLE
            | BLACKLOTUS_CAPTURE
            | BLACKLOTUS_STEAL_CASH
            | INFANTRY_CAPTURE,
        ) => kill_special_objects(list, ctx, object, module, data),
        _ => Ok(()),
    }
}

/// `SpecialAbilityUpdate::createSpecialObject`: at the ability owner's
/// position and orientation, on its team, its experience going to the
/// ability's owner, with the physics tweaks that let a charge settle;
/// tracked with the others. At the persistent limit it makes nothing; at
/// the non-persistent limit the old ones are destroyed first.
fn create_special_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<Option<usize>> {
    if data.special_object_name.is_empty() {
        return Ok(None);
    }
    validate_special_objects(list, object, module);
    if state(list, object, module).special_object_ids.len() >= data.max_special_objects as usize {
        if data.special_objects_persistent {
            return Ok(None);
        }
        kill_special_objects(list, ctx, object, module, data)?;
    }
    let Some(template) = ctx.things.find_index(&data.special_object_name) else {
        return Ok(None);
    };
    let team = list.objects[object].team;
    let made = new_object(list, ctx, template, Some(team), 0)?;
    let (position, orientation) = {
        let owner = &list.objects[object];
        (owner.position, owner.orientation)
    };
    set_position(list, ctx, made, position)?;
    set_orientation(list, ctx, made, orientation)?;
    // So a charge's kill gives its experience to the ability's owner.
    list.objects[made].experience_sink = list.objects[object].id;
    crate::physics::prepare_special_object(list, ctx, made);
    let id = list.objects[made].id;
    state(list, object, module).special_object_ids.push(id);
    Ok(Some(made))
}

/// `GeometryInfo::getFootprintArea`: a box's four quadrants, otherwise the
/// circle of its bounding radius.
fn footprint_area(geometry: &GeometryInfo) -> f32 {
    if geometry.geometry_type == GEOMETRY_BOX {
        4.0 * geometry.major_radius * geometry.minor_radius
    } else {
        std::f32::consts::PI * geometry.major_radius * geometry.major_radius
    }
}

/// `GeometryInfo::makeRandomOffsetWithinFootprint`, from the logic stream:
/// a box draws each axis once; a circle rejection-samples the square until
/// inside its radius. The particle system itself is the client's, but retail
/// consumes these draws before creating it.
fn draw_random_offset_within_footprint(geometry: &GeometryInfo, random: &mut Random) {
    if geometry.geometry_type == GEOMETRY_BOX {
        random.real_f32(-geometry.major_radius, geometry.major_radius);
        random.real_f32(-geometry.minor_radius, geometry.minor_radius);
    } else {
        let max_dist_sqr = geometry.major_radius * geometry.major_radius;
        loop {
            let x = random.real_f32(-geometry.major_radius, geometry.major_radius);
            let y = random.real_f32(-geometry.major_radius, geometry.major_radius);
            if x * x + y * y <= max_dist_sqr {
                break;
            }
        }
    }
}

fn calc_sleep_time(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> u32 {
    let s = state(list, object, module);
    if s.active || data.always_validate_special_objects {
        UPDATE_SLEEP_NONE
    } else {
        UPDATE_SLEEP_FOREVER
    }
}

fn clear_conditions(list: &mut ObjectList, object: usize, names: &[&str]) {
    for name in names {
        list.objects[object].module_conditions &= !condition_bit(name);
    }
}

fn power_type(
    ctx: &NewObjectContext<'_>,
    data: &SpecialAbilityUpdateModuleData,
) -> Option<&'static str> {
    let name = data.special_power.as_deref()?;
    let power = ctx.special_powers.find(name)?;
    Some(SPECIAL_POWER_NAMES[power.power_type])
}

/// `SpecialAbilityUpdate::initiateIntentToDoSpecialPower`, if the module is
/// for the power: the target is taken, and the unit goes idle, packed unless
/// it has no unpacking to do, and wakes. The original's other mutually
/// exclusive abilities on the object are told to stop; its list leaves
/// disguise alone. Disguise, Black Lotus's cash theft, building capture and
/// vehicle disable, the hacker's building disable, the infantry's building
/// capture, the charge abilities, the Helix's napalm bomb and the Missile
/// Defender's laser-guided missiles are the powers this module admits: all
/// twelve, as `PORTED_ABILITIES` records.
pub(crate) fn initiate_intent(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
    target: Option<usize>,
    target_pos: Option<[f32; 3]>,
) -> io::Result<bool> {
    let Some(kind) = power_type(ctx, data) else {
        return Ok(false);
    };
    if !PORTED_ABILITIES.contains(&kind) {
        return Err(unsupported(format!(
            "the special ability {kind} is not ported"
        )));
    }
    let id = target.map_or(INVALID_ID, |t| list.objects[t].id);
    let pos = target.is_none().then_some(target_pos).flatten();
    let s = state(list, object, module);
    // The special objects already made outlive an intent (remote charges
    // are detonated by a later, targetless one). The disable-particle toggle
    // and the capture flash phase are constructor state the original's
    // intent does not reset, so a capturer's next building starts flashing
    // where its last capture left off.
    let special_object_ids = std::mem::take(&mut s.special_object_ids);
    let do_disable_fx_particles = s.do_disable_fx_particles;
    let capture_flash_phase = s.capture_flash_phase;
    *s = SpecialAbility {
        target: id,
        target_pos: pos.unwrap_or([0.0; 3]),
        packing: PackingState::Packed,
        do_disable_fx_particles,
        special_object_ids,
        capture_flash_phase,
        ..SpecialAbility::default()
    };
    clear_conditions(
        list,
        object,
        &["UNPACKING", "PACKING", "FIRING_A", "RAISING_FLAG"],
    );
    if ai_module(list, object).is_none() {
        return Ok(false);
    }
    crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    let no_target = target.is_none() && target_pos.is_none();
    let s = state(list, object, module);
    s.no_target_command = no_target;
    if data.unpack_time == 0 || (no_target && data.skip_packing_with_no_target) {
        s.packing = PackingState::Unpacked;
    }
    s.active = true;
    // The original tells its listed mutually exclusive abilities on this
    // object to exit after starting this one.
    for other in 0..list.objects[object].modules.len() {
        if other == module
            || !matches!(
                list.objects[object].modules[other].state,
                ModuleState::SpecialAbility(_)
            )
        {
            continue;
        }
        let Some(ModuleData::SpecialAbilityUpdate(other_data)) =
            crate::upgrade::module_data(list, ctx, object, other)
        else {
            continue;
        };
        let exclusive = other_data
            .special_power
            .as_deref()
            .and_then(|name| ctx.special_powers.find(name))
            .is_some_and(|power| {
                EXCLUSIVE_ABILITIES.contains(&SPECIAL_POWER_NAMES[power.power_type])
            });
        if exclusive {
            on_exit(list, ctx, object, other, other_data, false)?;
        }
    }
    crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    Ok(true)
}

/// `SpecialAbilityUpdate::onExit`: cleaning up after the owner's death
/// (`cleanup`) destroys the special objects that do not persist when it dies,
/// and a non-persistent special object never outlives the ability.
fn on_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
    cleanup: bool,
) -> io::Result<()> {
    clear_conditions(
        list,
        object,
        &["UNPACKING", "PACKING", "FIRING_A", "RAISING_FLAG"],
    );
    list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
    end_preparation(list, ctx, object, module, data)?;
    if !data.special_objects_persistent
        || (cleanup && !data.special_objects_persist_when_owner_dies)
    {
        kill_special_objects(list, ctx, object, module, data)?;
    }
    let s = state(list, object, module);
    s.active = false;
    s.within_start_ability_range = false;
    s.packing = PackingState::None;
    Ok(())
}

/// `SpecialAbilityUpdate::~SpecialAbilityUpdate`'s `onExit(TRUE)`: the
/// destructor removes the charges that do not persist when their owner dies.
/// The original runs it as the object leaves the world; the update's
/// effectively-dead branch and a destroy hook both call it.
pub fn on_delete_instance(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    on_exit(list, ctx, object, module, data, true)
}

/// `handlePackingProcessing`: true while an animation runs. Unpacked, it may
/// go on; packed, the ability is over. Losing stealth can come before the
/// trigger.
fn handle_packing_processing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<bool> {
    let s = state(list, object, module);
    if s.anim_frames == 0 {
        return Ok(false);
    }
    s.anim_frames -= 1;
    if s.anim_frames == 0 {
        let packing = s.packing;
        clear_conditions(list, object, &["UNPACKING", "PACKING"]);
        let flip = |list: &mut ObjectList, ctx: &NewObjectContext<'_>| {
            let angle = list.objects[object].orientation + std::f32::consts::PI;
            crate::object::set_orientation(list, ctx, object, angle)
        };
        match packing {
            PackingState::Unpacking => {
                if data.flip_object_after_unpacking {
                    flip(list, ctx)?;
                }
                state(list, object, module).packing = PackingState::Unpacked;
            }
            PackingState::Packing => {
                if data.flip_object_after_packing {
                    flip(list, ctx)?;
                }
                state(list, object, module).packing = PackingState::Packed;
                finish_ability(list, ctx, object, module, data)?;
                return Ok(true);
            }
            _ => {}
        }
        return Ok(false);
    }
    if data.lose_stealth_on_trigger && s.anim_frames < data.pre_trigger_unstealth_frames {
        crate::stealth::mark_as_detected_by_ability(list, ctx, object)?;
    }
    Ok(true)
}

fn need_to_pack(s: &SpecialAbility, data: &SpecialAbilityUpdateModuleData) -> bool {
    s.packing == PackingState::Unpacked
        && !(data.skip_packing_with_no_target && s.no_target_command)
        && data.pack_time != 0
}

fn need_to_unpack(s: &SpecialAbility, data: &SpecialAbilityUpdateModuleData) -> bool {
    s.packing == PackingState::Packed
        && !(data.skip_packing_with_no_target && s.no_target_command)
        && data.unpack_time != 0
}

/// `startPacking` and `startUnpacking`: a varied time, the animation's
/// condition and sound, the AI kept busy, and for a successful packing the
/// unit's completion voice.
fn start_pack_animation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
    packing: bool,
    success: bool,
) -> io::Result<()> {
    let factor = data.pack_unpack_variation_factor;
    let variation = ctx.random.real_f32(1.0 - factor, 1.0 + factor);
    let (time, name, clear): (u32, &str, &[&str]) = if packing {
        (data.pack_time, "PACKING", &["UNPACKING", "RAISING_FLAG"])
    } else {
        (data.unpack_time, "UNPACKING", &["PACKING"])
    };
    let s = state(list, object, module);
    s.packing = if packing {
        PackingState::Packing
    } else {
        PackingState::Unpacking
    };
    s.anim_frames = (time as f32 * variation) as u32;
    clear_conditions(list, object, clear);
    list.objects[object].module_conditions |= condition_bit(name);
    let id = list.objects[object].id;
    let sound = if packing {
        &data.pack_sound
    } else {
        &data.unpack_sound
    };
    push_sound(list, sound, id);
    if let Some(ai) = ai_module(list, object) {
        crate::ai::moving::ai_busy(list, ctx, object, ai, CommandSource::Ai)?;
    }
    // `startPacking(TRUE)`: the unit says it is done.
    if packing && success {
        let per_unit: Option<&[u8]> = match power_type(ctx, data) {
            Some(BLACKLOTUS_CAPTURE) => Some(b"VoiceCaptureBuildingComplete"),
            Some(BLACKLOTUS_DISABLE_VEHICLE) => Some(b"VoiceDisableVehicleComplete"),
            Some(BLACKLOTUS_STEAL_CASH) => Some(b"VoiceStealCashComplete"),
            _ => None,
        };
        let thing = &ctx.things.templates[list.objects[object].template];
        match per_unit {
            Some(name) => {
                let event = crate::fx_events::per_unit_sound(thing, name).unwrap_or(&[]);
                let event = event.to_vec();
                push_sound(list, &event, id);
            }
            None => list.fx_events.object_sound(thing, "VoiceTaskComplete", id),
        }
    }
    Ok(())
}

/// `addAudioEvent` of a module's sound following `object`.
fn push_sound(list: &mut ObjectList, sound: &[u8], object: ObjectId) {
    if !sound.is_empty() {
        list.fx_events.push(crate::fx_events::FxEvent::Sound {
            event: sound.to_vec(),
            object: Some(object),
            position: None,
            player: None,
        });
    }
}

/// The distance to the target, if it has one or a position: `None` means no
/// target at all, for which any range is good; a target gone is at no
/// distance.
fn dist_sqr_to_target(list: &mut ObjectList, object: usize, module: usize) -> Option<f32> {
    let s = state(list, object, module).clone();
    if s.target != INVALID_ID {
        return Some(match list.find(s.target) {
            Some(target) => {
                crate::partition::boundary_distance_2d(list, object, target, f32::MAX).1
            }
            None => 0.0,
        });
    }
    if s.target_pos != [0.0; 3] {
        return Some(crate::partition::boundary_distance_2d_to_position(
            list,
            object,
            s.target_pos,
        ));
    }
    None
}

/// `isWithinStartAbilityRange`. Once in range, it stays so. A target gone is
/// at no distance, but neither can be touched nor seen, nor can a position.
fn is_within_start_ability_range(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<bool> {
    if state(list, object, module).within_start_ability_range {
        return Ok(true);
    }
    let Some(dist_sqr) = dist_sqr_to_target(list, object, module) else {
        return Ok(true);
    };
    if dist_sqr > data.start_ability_range * data.start_ability_range {
        return Ok(false);
    }
    let range = (data.start_ability_range - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
    let id = state(list, object, module).target;
    let target = list.find(id);
    if range == 0.0 && id != INVALID_ID {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        let touching =
            crate::ai_player::potential_collisions(list, thing.geometry, o.position, 0.0, false)?;
        return Ok(target.is_some_and(|t| touching.contains(&t)));
    }
    if !data.approach_requires_los {
        return Ok(true);
    }
    let Some(target) = target else {
        return Ok(false);
    };
    // `iterateObjectsInRange(self, range, FROM_BOUNDINGSPHERE_2D)` with a
    // line-of-sight filter: the target must be among the objects the
    // partition search finds, which looks only in the cells within the
    // range's cell distance of the unit's, where the target was last
    // registered (`SpecialAbilityUpdate.cpp:877-890`).
    let found = crate::partition::objects_in_range(
        list,
        object,
        range,
        crate::partition::DistanceCalc::BoundingSphere2d,
        |other| Ok(other == target),
    )?;
    Ok(found.contains(&target) && crate::ai::mood::has_line_of_sight(list, ctx, object, target)?)
}

/// `isFacing`: once begun, it is facing until idle, and then done.
fn is_facing(list: &mut ObjectList, object: usize, module: usize, ai: usize) -> bool {
    let idle = crate::ai::is_idle_now(list, object, ai);
    let s = state(list, object, module);
    if !s.facing_complete && s.facing_initiated {
        if idle {
            s.facing_complete = true;
            return false;
        }
        return true;
    }
    false
}

/// `needToFace`.
fn need_to_face(s: &SpecialAbility, data: &SpecialAbilityUpdateModuleData) -> bool {
    data.need_to_face_target && (!s.facing_initiated || !s.facing_complete)
}

/// `startFacing`: idle and still, then turning to the target or its place.
fn start_facing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    ai: usize,
) -> io::Result<()> {
    crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    crate::physics::reset_dynamic_physics(list, ctx, object)?;
    let s = state(list, object, module);
    s.facing_initiated = true;
    let (id, pos) = (s.target, s.target_pos);
    // `SpecialAbilityUpdate::startFacing` calls `aiFaceObject`/`aiFacePosition`
    // (ea-SpecialAbilityUpdate.cpp:1893-1921), so the order goes through the
    // same gate and jet/Chinook pending handling as any other command.
    let target = list.find(id);
    if target.is_some() || pos != [0.0; 3] {
        crate::ai::face::ai_face_command(list, ctx, object, ai, target, pos, CommandSource::Ai)?;
    }
    Ok(())
}

/// `continuePreparation`: within its abort range, if it has one, and a
/// captured building is still an enemy's to take; a Missile Defender's or
/// Black Lotus vehicle-disable target must still exist and not be an ally, and
/// an infantry capture keeps restarting its power's recharge every preparation
/// frame. The original's switch does nothing else for the other powers.
fn continue_preparation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<bool> {
    if data.ability_abort_range < HUGE_DISTANCE
        && !dist_sqr_to_target(list, object, module)
            .is_none_or(|d| d <= data.ability_abort_range * data.ability_abort_range)
    {
        return Ok(false);
    }
    let kind = power_type(ctx, data);
    if kind == Some(MISSILE_DEFENDER) || kind == Some(BLACKLOTUS_DISABLE_VEHICLE) {
        let target = state(list, object, module).target;
        let Some(target) = list.find(target) else {
            return Ok(false);
        };
        return Ok(crate::contain::relationship(list, ctx, object, target) != Relationship::Allies);
    }
    if kind != Some(BLACKLOTUS_CAPTURE) && kind != Some(INFANTRY_CAPTURE) {
        return Ok(true);
    }
    let target = state(list, object, module).target;
    let Some(target) = list.find(target) else {
        return Ok(false);
    };
    if crate::contain::relationship(list, ctx, object, target) == Relationship::Allies {
        return Ok(false);
    }
    // `m_doCaptureFX`: the target flashes faster as the preparation runs out
    // (`SpecialAbilityUpdate.cpp:1210-1240`); each fall out of a flashy phase
    // flashes it in the capturer's colour, which is the client's, and plays
    // the defector tick on it.
    if data.do_capture_fx {
        let target_id = list.objects[target].id;
        let s = state(list, object, module);
        let last_phase = (s.capture_flash_phase as i32) & 1 != 0;
        let denominator = data.preparation_frames.max(1) as f32;
        let increment = 1.0 - s.prep_frames as f32 / denominator;
        s.capture_flash_phase += increment / 3.0;
        let this_phase = (s.capture_flash_phase as i32) & 1 != 0;
        if last_phase && !this_phase {
            let capturer = list.objects[object].id;
            list.fx_events.push(crate::fx_events::FxEvent::Flash {
                object: target_id,
                colour: crate::fx_events::FlashColour::HouseOf(capturer),
            });
            list.fx_events.push(crate::fx_events::FxEvent::MiscSound {
                field: "DefectorTimerTickSound",
                object: target_id,
                only_for: None,
            });
        }
    }
    // Only infantry capture resets here; Black Lotus resets when its
    // preparation starts and again in `triggerAbilityEffect`.
    if kind == Some(INFANTRY_CAPTURE) {
        start_power_recharge(list, ctx, object, data)?;
    }
    Ok(true)
}

/// `approachTarget`: toward its target, ignoring it as an obstacle, or its
/// position.
fn approach_target(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let s = state(list, object, module).clone();
    let Some(ai) = ai_module(list, object) else {
        return Ok(());
    };
    if s.target != INVALID_ID {
        if let Some(target) = list.find(s.target) {
            crate::ai::ai_mut(list, object, ai).ignore_obstacle = s.target;
            crate::ai::moving::ai_move_to_object(list, ctx, object, ai, target, CommandSource::Ai)?;
        }
    } else if s.target_pos != [0.0; 3] {
        crate::ai::moving::ai_move_to_position(
            list,
            ctx,
            object,
            ai,
            s.target_pos,
            CommandSource::Ai,
        )?;
    }
    Ok(())
}

/// `startPreparation`: the time starts, the power's timer with it, and the
/// unit is idle and using the ability. Both building captures give up on a
/// building already their own. An infantry capture raises its flag; a mined
/// target may go off first, cancelling the capture if it was killed.
fn start_preparation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    state(list, object, module).prep_frames = data.preparation_frames;
    match power_type(ctx, data) {
        Some(INFANTRY_CAPTURE) => {
            let target = state(list, object, module).target;
            if let Some(target) = list.find(target) {
                if list.objects[target].team == list.objects[object].team {
                    return Ok(());
                }
                if crate::sticky_bomb::check_and_detonate(list, ctx, target, Some(object))?
                    && list.objects[target].effectively_dead
                {
                    return Ok(());
                }
            }
            clear_conditions(list, object, &["UNPACKING"]);
            list.objects[object].module_conditions |= condition_bit("RAISING_FLAG");
        }
        Some(
            HACKER_DISABLE
            | BLACKLOTUS_CAPTURE
            | BLACKLOTUS_DISABLE_VEHICLE
            | BLACKLOTUS_STEAL_CASH,
        ) => {
            let target = state(list, object, module).target;
            if let Some(target) = list.find(target) {
                if crate::contain::relationship(list, ctx, object, target) == Relationship::Allies {
                    return Ok(());
                }
                // The original makes the special object and hands it to a
                // client laser; the beam itself is the client's. The
                // `FIRING_A` condition only follows a made object.
                if create_special_object(list, ctx, object, module, data)?.is_some() {
                    clear_conditions(list, object, &["UNPACKING"]);
                    list.objects[object].module_conditions |= condition_bit("FIRING_A");
                }
            }
        }
        Some(MISSILE_DEFENDER) => {
            let target = state(list, object, module).target;
            if list.find(target).is_some() {
                // `createSpecialObject` then `initLaser`; the laser drawable
                // and `initLaser` are the client's.
                create_special_object(list, ctx, object, module, data)?;
            }
        }
        _ => {}
    }
    if let Some(power) = data.special_power.as_deref() {
        crate::special_power::mark_triggered(list, ctx, object, power)?;
    }
    if ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    }
    list.objects[object].status |= status_bit!("USING_ABILITY");
    // The preparation's loop, its handle replacing the last.
    if !data.prep_sound_loop.is_empty() {
        let id = list.objects[object].id;
        list.fx_events
            .push(crate::fx_events::FxEvent::HeldSoundStart {
                holder: id,
                slot: crate::fx_events::HeldSound::SpecialAbilityPrep,
                event: data.prep_sound_loop.clone(),
                object: id,
                unless_playing: false,
            });
    }
    Ok(())
}

/// `SpecialPowerModule::startPowerRecharge`: the timer starts again from
/// this frame, or the player's shared one does. Unlike `mark_triggered` this
/// is not a second triggering, so no scripts hear of it.
fn start_power_recharge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    let Some(power) = data
        .special_power
        .as_deref()
        .and_then(|name| ctx.special_powers.find(name))
    else {
        return Ok(());
    };
    let (name, reload, shared) = (
        power.name.clone(),
        power.reload_time,
        power.shared_synced_timer,
    );
    let now = ctx.frame;
    if shared {
        let player = crate::upgrade::controlling_player(list, ctx, object);
        ctx.players.players[player].reset_or_start_special_power_ready_frame(&name, reload, now);
        return Ok(());
    }
    if let Some(timer) = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::SpecialPower(timer) if timer.power.as_slice() == name.as_slice() => {
                Some(timer)
            }
            _ => None,
        })
    {
        timer.available_on_frame = now.wrapping_add(reload);
    }
    Ok(())
}

/// `SpecialPowerModule::isReady` and `getReadyFrame`: a persistent ability
/// that must recharge freezes its preparation until its power is ready and
/// strictly past its ready frame. The original's strict comparison makes a
/// power ready exactly at its frame wait one more.
fn persistence_recharge_ready(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> bool {
    let Some(name) = data.special_power.as_deref() else {
        return true;
    };
    let Some(shared) = ctx
        .special_powers
        .find(name)
        .map(|power| power.shared_synced_timer)
    else {
        return true;
    };
    let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(&m.state, ModuleState::SpecialPower(timer) if timer.power == name))
    else {
        return true;
    };
    let now = ctx.frame;
    if shared {
        let player = crate::upgrade::controlling_player(list, ctx, object);
        let ready_frame =
            ctx.players.players[player].get_or_start_special_power_ready_frame(name, now);
        return now >= ready_frame && ready_frame < now;
    }
    let ModuleState::SpecialPower(timer) = &list.objects[object].modules[module].state else {
        unreachable!("a special power timer");
    };
    let ready = timer.paused_count == 0 && now >= timer.available_on_frame;
    let ready_frame = if timer.paused_count > 0 || list.objects[object].disabled_mask != 0 {
        let paused = now.wrapping_sub(timer.paused_on_frame);
        timer.available_on_frame.wrapping_add(paused)
    } else {
        timer.available_on_frame
    };
    ready && ready_frame < now
}

/// `SpecialAbilityUpdate::triggerAbilityEffect`: experience and skill points,
/// then the capture or the disguise, and it may lose its stealth for it.
fn trigger_ability_effect(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    if data.award_xp_for_triggering != 0 {
        crate::object::add_experience_points(list, object, data.award_xp_for_triggering, ctx)?;
    }
    if data.skill_points_for_triggering > 0 {
        let player = crate::upgrade::controlling_player(list, ctx, object);
        crate::special_power::add_skill_points(
            list,
            ctx,
            player,
            data.skill_points_for_triggering,
        )?;
    } else if data.skill_points_for_triggering == -1 && data.award_xp_for_triggering > 0 {
        let player = crate::upgrade::controlling_player(list, ctx, object);
        crate::special_power::add_skill_points(list, ctx, player, data.award_xp_for_triggering)?;
    }
    let id = list.objects[object].id;
    push_sound(list, &data.trigger_sound, id);
    let kind = power_type(ctx, data);
    let target = state(list, object, module).target;
    // `okToLoseStealth`: blowing up charges already placed is not a trigger
    // that reveals the user, unlike placing one.
    let mut ok_to_lose_stealth = true;
    match kind {
        Some(HACKER_DISABLE | BLACKLOTUS_DISABLE_VEHICLE) => {
            let Some(target) = list.find(target) else {
                return Ok(());
            };
            if crate::contain::relationship(list, ctx, object, target) == Relationship::Allies {
                return Ok(());
            }
            // `setDisabledUntil(DISABLED_HACKED, frame + EffectDuration)`.
            // `properties` already ports the whole finite form: the pause
            // count, the mask's `frame > now` test, the rider and the
            // `SPAWNS_ARE_THE_WEAPONS` slaves.
            let until = ctx.frame.wrapping_add(data.effect_duration);
            crate::properties::set_disabled_until(list, ctx, target, DISABLED_HACKED, until)?;
            // `Object::checkDisabledStatus` clears the bit at `until`; that
            // pass is still an explicit stop in `frame.rs`, so the ignored
            // clearing test documents the gap.
            // A small structure toggles the particle effect off and on; the
            // system is the client's, but its offset draw comes from the
            // logic stream.
            let geometry = list.objects[target].geometry;
            if footprint_area(&geometry) < 300.0
                && kind_of!(
                    &ctx.things.templates[list.objects[target].template],
                    "STRUCTURE"
                )
            {
                let s = state(list, object, module);
                s.do_disable_fx_particles = !s.do_disable_fx_particles;
            }
            if state(list, object, module).do_disable_fx_particles
                && !data.disable_fx_particle_system.is_empty()
                && !data
                    .disable_fx_particle_system
                    .eq_ignore_ascii_case(b"None")
            {
                draw_random_offset_within_footprint(&geometry, ctx.random);
            }
        }
        Some(BLACKLOTUS_CAPTURE | INFANTRY_CAPTURE) => {
            let Some(target) = list.find(target) else {
                return Ok(());
            };
            // A mined building can go off, and either death cancels the capture.
            crate::sticky_bomb::check_and_detonate(list, ctx, target, Some(object))?;
            if list.objects[target].effectively_dead || list.objects[object].effectively_dead {
                return Ok(());
            }
            if list.objects[target].team == list.objects[object].team {
                // A colleague captured it first.
                return Ok(());
            }
            if crate::partition::is_garrisonable(list, ctx, target) {
                // Taking a garrison empties it instead: setting it to our team
                // while we are not in it would be confusing. This is
                // `removeAllContained(TRUE)`: the stealth garrison riders are
                // exposed, and the garrison's own removal recalcs its apparent
                // controlling player.
                crate::capture::remove_all_contained(list, ctx, target, true)?;
            } else {
                // `Object::defect` to our team with one frame of defector flash
                // (`detectionTime = 1`); the visual flash is the client's, but
                // the private undetected-defector status is gameplay.
                let player = crate::upgrade::controlling_player(list, ctx, object);
                if let Some(team) = ctx.players.players[player].default_team {
                    crate::capture::defect_with_detection(list, ctx, target, team, 1)?;
                }
                // Only Black Lotus restarts its recharge here; an infantry
                // capture has been restarting it every preparation frame.
                if kind == Some(BLACKLOTUS_CAPTURE) {
                    start_power_recharge(list, ctx, object, data)?;
                }
                // `recordBuildingCapture()`.
                let player = crate::upgrade::controlling_player(list, ctx, object);
                if let Some(stats) = crate::academy::stats(ctx, player) {
                    stats.structures_captured += 1;
                }
            }
        }
        Some(BLACKLOTUS_STEAL_CASH) => {
            // The original's `desiredAmount` is a hardcoded 1000; the stock
            // `EffectValue` is never read here.
            const DESIRED_CASH: u32 = 1000;
            let Some(target) = list.find(target) else {
                return Ok(());
            };
            let target_player = crate::upgrade::controlling_player(list, ctx, target);
            let source_player = crate::upgrade::controlling_player(list, ctx, object);
            let cash = ctx.players.players[target_player].money.min(DESIRED_CASH);
            if cash > 0 {
                ctx.players.players[target_player].money -= cash;
                let source = &mut ctx.players.players[source_player];
                source.money = source.money.wrapping_add(cash);
                source.money_earned = source.money_earned.wrapping_add(cash as i32);
            }
        }
        Some(DISGUISE_AS_VEHICLE) => {
            if let Some(target) = list.find(target) {
                crate::stealth::disguise_as_object(list, ctx, object, Some(target))?;
            }
        }
        Some(MISSILE_DEFENDER) => {
            if let Some(target) = list.find(target) {
                // The original only attacks when the secondary slot holds a
                // weapon; it locks that slot and asks the AI for an unlimited
                // number of shots at the target.
                crate::ai::attack::update_weapon_set(list, ctx, object);
                if list.objects[object].weapon_set.weapons[1].is_some() {
                    crate::weapon::set_weapon_lock(
                        &mut list.objects[object].weapon_set,
                        1,
                        crate::weapon::WeaponLock::Temporarily,
                    );
                    if let Some(ai) = ai_module(list, object) {
                        crate::ai::attack::ai_attack_object_with_max_shots(
                            list,
                            ctx,
                            object,
                            ai,
                            target,
                            crate::weapon::NO_MAX_SHOTS_LIMIT,
                            CommandSource::Ai,
                        )?;
                    }
                }
            }
        }
        Some(HELIX_NAPALM_BOMB) => {
            // The special object is the bomb; it falls at the owner's
            // position, and `endPreparation` leaves it in the world.
            let _ = create_special_object(list, ctx, object, module, data)?;
        }
        Some(TANKHUNTER_TNT | TIMED_CHARGES | BOOBY_TRAP) => {
            let Some(target) = list.find(target) else {
                return Ok(());
            };
            // A mined target can go off; a death on either side cancels the
            // placement. A booby trap never doubles up on the same target.
            crate::sticky_bomb::check_and_detonate(list, ctx, target, Some(object))?;
            if list.objects[target].effectively_dead || list.objects[object].effectively_dead {
                return Ok(());
            }
            if kind == Some(BOOBY_TRAP)
                && list.objects[target].status & status_bit!("BOOBY_TRAPPED") != 0
            {
                return Ok(());
            }
            if let Some(charge) = create_special_object(list, ctx, object, module, data)? {
                if !crate::sticky_bomb::place_on_target(list, ctx, charge, target, Some(object))? {
                    kill_special_objects(list, ctx, object, module, data)?;
                }
            }
        }
        Some(REMOTE_CHARGES) => {
            if let Some(target) = list.find(target) {
                crate::sticky_bomb::check_and_detonate(list, ctx, target, Some(object))?;
                if list.objects[target].effectively_dead || list.objects[object].effectively_dead {
                    return Ok(());
                }
            }
            let (id, pos) = {
                let s = state(list, object, module);
                (s.target, s.target_pos)
            };
            if id == INVALID_ID && pos == [0.0; 3] {
                // No target and no place: blow up the charges already made.
                let ids = state(list, object, module).special_object_ids.clone();
                for id in ids {
                    if let Some(charge) = list.find(id) {
                        // The original only skips the reveal for a charge
                        // whose `StickyBombUpdate` it actually detonates.
                        let sticky = (0..list.objects[charge].modules.len()).any(|m| {
                            matches!(
                                crate::upgrade::module_data(list, ctx, charge, m),
                                Some(ModuleData::StickyBombUpdate(_))
                            )
                        });
                        crate::sticky_bomb::detonate_charge(list, ctx, charge)?;
                        if sticky {
                            ok_to_lose_stealth = false;
                        }
                    }
                }
            } else {
                let Some(target) = list.find(id) else {
                    return Ok(());
                };
                if let Some(charge) = create_special_object(list, ctx, object, module, data)? {
                    if !crate::sticky_bomb::place_on_target(
                        list,
                        ctx,
                        charge,
                        target,
                        Some(object),
                    )? {
                        kill_special_objects(list, ctx, object, module, data)?;
                    }
                }
            }
        }
        _ => {}
    }
    if data.lose_stealth_on_trigger && ok_to_lose_stealth {
        crate::stealth::mark_as_detected_by_ability(list, ctx, object)?;
    }
    Ok(())
}

/// `finishAbility`: with a target and a flee range, step away from where
/// the ability was used (turning towards the bomb first when the ability
/// flips the object), away from a mine of the owner's already near that
/// place, and move there; otherwise go idle. Either way the ability ends.
fn finish_ability(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    let target = state(list, object, module).target;
    let s = state(list, object, module);
    s.within_start_ability_range = false;
    s.packing = PackingState::None;
    let valid_target = s.target_pos != [0.0; 3] || s.target != INVALID_ID;
    if data.flee_range_after_completion != 0.0 && valid_target {
        let flee = data.flee_range_after_completion;
        let start = list.objects[object].position;
        let [dx, dy] = crate::physics::unit_direction_2d(&list.objects[object]);
        let sign = if data.flip_object_after_unpacking || data.flip_object_after_packing {
            1.0
        } else {
            -1.0
        };
        let mut pos = [
            start[0] + dx * flee * sign,
            start[1] + dy * flee * sign,
            start[2],
        ];
        // Do not run back towards a mine already planted near the place
        // being fled to: step away from that mine instead.
        let player = crate::upgrade::controlling_player(list, ctx, object);
        let mine = crate::partition::closest_object_to_position(list, pos, flee, |other| {
            Ok(
                kind_of!(&ctx.things.templates[list.objects[other].template], "MINE")
                    && crate::upgrade::controlling_player(list, ctx, other) == player,
            )
        })?;
        if let Some(mine) = mine {
            let mp = list.objects[mine].position;
            let mut dir = [pos[0] - mp[0], pos[1] - mp[1]];
            let length = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
            if length != 0.0 {
                dir = [dir[0] / length, dir[1] / length];
            }
            pos = [mp[0] + dir[0] * flee, mp[1] + dir[1] * flee, mp[2]];
        }
        // A zero motive force makes the AI think it is already moving, so
        // the move starts without an idle frame.
        crate::physics::apply_motive_force_of(list, ctx, object, [0.0; 3]);
        if let Some(ai) = ai_module(list, object) {
            crate::ai::moving::ai_move_to_position(list, ctx, object, ai, pos, CommandSource::Ai)?;
            if let Some(target) = list.find(target) {
                let id = list.objects[target].id;
                let ModuleState::Ai(state) = &mut list.objects[object].modules[ai].state else {
                    unreachable!("an AI module");
                };
                state.ignore_obstacle = id;
            }
        }
    } else if ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    }
    on_exit(list, ctx, object, module, data, false)?;
    Ok(())
}

/// Past the trigger: pack if it must, and otherwise it is over.
fn after_trigger(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
    success: bool,
) -> io::Result<()> {
    if need_to_pack(state(list, object, module), data) {
        start_pack_animation(list, ctx, object, module, data, true, success)
    } else {
        finish_ability(list, ctx, object, module, data)
    }
}

/// `SpecialAbilityUpdate::update`.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<u32> {
    // The original validates on every update, before anything else: a charge
    // that detonated or was cleaned up frees its slot even while the ability
    // is inactive with `AlwaysValidateSpecialObjects`.
    validate_special_objects(list, object, module);
    if crate::trace::wants(ctx.frame, list.objects[object].id) {
        let s = state(list, object, module).clone();
        let dist = dist_sqr_to_target(list, object, module);
        eprintln!(
            "T {} {} special {:?} dist_sqr {dist:?} range {}",
            ctx.frame, list.objects[object].id, s, data.start_ability_range
        );
    }
    if list.objects[object].effectively_dead {
        on_delete_instance(list, ctx, object, module, data)?;
        return Ok(calc_sleep_time(list, object, module, data));
    }
    if !state(list, object, module).active {
        return Ok(calc_sleep_time(list, object, module, data));
    }
    let Some(ai) = ai_module(list, object) else {
        on_exit(list, ctx, object, module, data, false)?;
        return Ok(calc_sleep_time(list, object, module, data));
    };
    if crate::ai::ai(list, object, ai).last_command_source != CommandSource::Ai {
        on_exit(list, ctx, object, module, data, false)?;
        return Ok(calc_sleep_time(list, object, module, data));
    }
    // Capture is broken by movement just as by a direct command. Facing the
    // target counts as being in use but not yet started, so it may move.
    let kind = power_type(ctx, data);
    let capture = kind == Some(BLACKLOTUS_CAPTURE) || kind == Some(INFANTRY_CAPTURE);
    if capture {
        let s = state(list, object, module);
        let in_use = s.packing != PackingState::None && s.within_start_ability_range;
        if in_use && !s.facing_initiated && crate::ai::ai(list, object, ai).is_moving() {
            on_exit(list, ctx, object, module, data, false)?;
            return Ok(calc_sleep_time(list, object, module, data));
        }
    }
    if handle_packing_processing(list, ctx, object, module, data)? {
        return Ok(calc_sleep_time(list, object, module, data));
    }
    let target = state(list, object, module).target;
    let missile_defender = kind == Some(MISSILE_DEFENDER);
    let target_dead = target != INVALID_ID
        && list
            .find(target)
            .is_some_and(|t| list.objects[t].effectively_dead);
    // The hacker's building disable falls through the capture team check.
    let target_allied = (capture || kind == Some(HACKER_DISABLE))
        && target != INVALID_ID
        && list
            .find(target)
            .is_some_and(|t| list.objects[t].team == list.objects[object].team);
    // The Missile Defender aborts on a structure outright and on a hidden
    // target even once preparation is complete; the capture powers, the
    // hacker's disable, cash theft and a booby trap only lose a hidden target
    // before the preparation completes, while Black Lotus's vehicle disable
    // always does. Remote and timed charges make the same test only once they
    // have nothing left to unpack (`!needToUnpack()`).
    let target_structure = missile_defender
        && target != INVALID_ID
        && list.find(target).is_some_and(|t| {
            kind_of!(&ctx.things.templates[list.objects[t].template], "STRUCTURE")
        });
    let hidden_before_complete = capture
        || kind == Some(BLACKLOTUS_STEAL_CASH)
        || kind == Some(HACKER_DISABLE)
        || kind == Some(BOOBY_TRAP)
        || ((kind == Some(REMOTE_CHARGES) || kind == Some(TIMED_CHARGES))
            && !need_to_unpack(state(list, object, module), data));
    let target_hidden = ((hidden_before_complete && state(list, object, module).prep_frames != 0)
        || missile_defender
        || kind == Some(BLACKLOTUS_DISABLE_VEHICLE))
        && target != INVALID_ID
        && list.find(target).is_some_and(|t| {
            let o = &list.objects[t];
            o.status & status_bit!("STEALTHED") != 0 && o.status & status_bit!("DETECTED") == 0
        });
    let has_power = data.special_power.as_deref().is_some_and(|power| {
        (0..list.objects[object].modules.len()).any(|m| {
            crate::upgrade::module_data(list, ctx, object, m)
                .and_then(|d| d.special_power_module())
                .is_some_and(|d| d.special_power.as_deref() == Some(power))
        })
    });
    if target_dead || target_structure || target_allied || target_hidden || !has_power {
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
        on_exit(list, ctx, object, module, data, false)?;
        return Ok(calc_sleep_time(list, object, module, data));
    }
    // `isPersistentAbility` and `getDoesPersistenceRequireRecharge`: a
    // persistent ability whose power must recharge freezes the preparation
    // countdown until it is ready. `SPMReady` false still runs
    // `continuePreparation`, as the original does after skipping the
    // decrement.
    let spm_ready = state(list, object, module).prep_frames == 0
        || data.persistent_prep_frames == 0
        || !data.persistence_requires_recharge
        || persistence_recharge_ready(list, ctx, object, data);
    if state(list, object, module).prep_frames != 0 {
        if spm_ready {
            state(list, object, module).prep_frames -= 1;
        }
        if state(list, object, module).prep_frames == 0 {
            trigger_ability_effect(list, ctx, object, module, data)?;
            if data.persistent_prep_frames > 0 {
                // `resetPreparation`: a persistent ability never ends; it
                // waits its persistent time and triggers again.
                state(list, object, module).prep_frames = data.persistent_prep_frames;
                if data.persistence_requires_recharge {
                    start_power_recharge(list, ctx, object, data)?;
                }
            } else {
                end_preparation(list, ctx, object, module, data)?;
                list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
                after_trigger(list, ctx, object, module, data, true)?;
            }
        } else if !continue_preparation(list, ctx, object, module, data)? {
            end_preparation(list, ctx, object, module, data)?;
            list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
            after_trigger(list, ctx, object, module, data, false)?;
        }
    } else if is_within_start_ability_range(list, ctx, object, module, data)? {
        state(list, object, module).within_start_ability_range = true;
        if !is_facing(list, object, module, ai) && need_to_face(state(list, object, module), data) {
            start_facing(list, ctx, object, module, ai)?;
            return Ok(calc_sleep_time(list, object, module, data));
        }
        if need_to_unpack(state(list, object, module), data) {
            start_pack_animation(list, ctx, object, module, data, false, false)?;
            return Ok(calc_sleep_time(list, object, module, data));
        }
        if state(list, object, module).packing == PackingState::Unpacked {
            start_preparation(list, ctx, object, module, data)?;
            if state(list, object, module).prep_frames == 0 {
                trigger_ability_effect(list, ctx, object, module, data)?;
                // The original only repeats here when the persistent
                // ability's power must recharge; otherwise it ends after
                // this trigger even with a persistent preparation time.
                if data.persistent_prep_frames > 0 && data.persistence_requires_recharge {
                    state(list, object, module).prep_frames = data.persistent_prep_frames;
                    start_power_recharge(list, ctx, object, data)?;
                    return Ok(calc_sleep_time(list, object, module, data));
                }
                end_preparation(list, ctx, object, module, data)?;
                list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
                after_trigger(list, ctx, object, module, data, true)?;
            }
        }
    } else if crate::ai::is_idle_now(list, object, ai) {
        approach_target(list, ctx, object, module)?;
    }
    Ok(calc_sleep_time(list, object, module, data))
}

/// The module of the object's for the power, with its data.
pub(crate) fn module_for_power<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    power: &[u8],
) -> Option<(usize, &'a SpecialAbilityUpdateModuleData)> {
    (0..list.objects[object].modules.len()).find_map(|m| {
        match crate::upgrade::module_data(list, ctx, object, m) {
            Some(ModuleData::SpecialAbilityUpdate(d))
                if d.special_power.as_deref() == Some(power) =>
            {
                Some((m, d))
            }
            _ => None,
        }
    })
}
