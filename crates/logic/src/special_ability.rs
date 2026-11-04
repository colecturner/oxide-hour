// Based on EA's SpecialAbilityUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpecialAbilityUpdate`: what a unit does for a special power it must walk
//! up to and work at: approach, unpack, prepare, trigger, pack, finish. Of the
//! powers, a bomb truck's disguise and Black Lotus's capture of a building are
//! ported; the rest stop by name when ordered, as does anything of the others'
//! data that these do not use: fleeing afterward and persistence. Sounds and
//! the capture's laser and flashing are the client's.

use crate::art::condition_bit;
use crate::module::{CommandSource, ModuleState};
use crate::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::pathfind::{ai_module, PATHFIND_CELL_SIZE_F};
use crate::player::Relationship;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use iron_dunes_data::module::{ModuleData, SpecialAbilityUpdateModuleData};
use iron_dunes_data::special_power::SPECIAL_POWER_NAMES;
use std::io;

/// `SPECIAL_ABILITY_HUGE_DISTANCE`.
const HUGE_DISTANCE: f32 = 10_000_000.0;

/// `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING`.
const BLACKLOTUS_CAPTURE: &str = "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING";

/// The powers `initiateIntentToDoSpecialPower` turns off on another module.
const EXCLUSIVE_ABILITIES: [&str; 7] = [
    "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK",
    "SPECIAL_BLACKLOTUS_STEAL_CASH_HACK",
    BLACKLOTUS_CAPTURE,
    "SPECIAL_REMOTE_CHARGES",
    "SPECIAL_TIMED_CHARGES",
    "SPECIAL_INFANTRY_CAPTURE_BUILDING",
    "SPECIAL_BOOBY_TRAP",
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
#[derive(Debug, Clone, Default, PartialEq)]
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
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut SpecialAbility {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SpecialAbility(state) => state,
        _ => unreachable!("a special ability"),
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
/// exclusive abilities on the object are told to stop. (Only capture and
/// disguise are ported, and the original's list leaves disguise alone.)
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
    if kind != "SPECIAL_DISGUISE_AS_VEHICLE" && kind != BLACKLOTUS_CAPTURE {
        return Err(unsupported(format!(
            "the special ability {kind} is not ported"
        )));
    }
    let id = target.map_or(INVALID_ID, |t| list.objects[t].id);
    let pos = target.is_none().then_some(target_pos).flatten();
    let s = state(list, object, module);
    *s = SpecialAbility {
        target: id,
        target_pos: pos.unwrap_or([0.0; 3]),
        packing: PackingState::Packed,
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
        if other != module
            && matches!(
                list.objects[object].modules[other].state,
                ModuleState::SpecialAbility(_)
            )
            && crate::upgrade::module_data(list, ctx, object, other)
                .and_then(|d| match d {
                    ModuleData::SpecialAbilityUpdate(d) => d.special_power.as_deref(),
                    _ => None,
                })
                .and_then(|name| ctx.special_powers.find(name))
                .is_some_and(|power| {
                    EXCLUSIVE_ABILITIES.contains(&SPECIAL_POWER_NAMES[power.power_type])
                })
        {
            on_exit(list, object, other);
        }
    }
    crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
    Ok(true)
}

/// `SpecialAbilityUpdate::onExit`.
fn on_exit(list: &mut ObjectList, object: usize, module: usize) {
    clear_conditions(
        list,
        object,
        &["UNPACKING", "PACKING", "FIRING_A", "RAISING_FLAG"],
    );
    list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
    let s = state(list, object, module);
    s.active = false;
    s.within_start_ability_range = false;
    s.packing = PackingState::None;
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
/// condition, and the AI kept busy.
fn start_pack_animation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
    packing: bool,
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
    if let Some(ai) = ai_module(list, object) {
        crate::ai::moving::ai_busy(list, ctx, object, ai, CommandSource::Ai)?;
    }
    Ok(())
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
    Ok(dist_sqr <= range * range && crate::ai::mood::has_line_of_sight(list, ctx, object, target)?)
}

/// `isFacing`: once begun, it is facing until idle, and then done.
fn is_facing(list: &mut ObjectList, object: usize, module: usize, ai: usize) -> bool {
    let idle = crate::ai::ai(list, object, ai).is_idle();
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
    crate::ai::deliver::reset_dynamic_physics(list, ctx, object);
    let s = state(list, object, module);
    s.facing_initiated = true;
    let (id, pos) = (s.target, s.target_pos);
    if let Some(target) = list.find(id) {
        crate::ai::face::ai_face(list, ctx, object, ai, Some(target), pos, CommandSource::Ai)?;
    } else if pos != [0.0; 3] {
        crate::ai::face::ai_face(list, ctx, object, ai, None, pos, CommandSource::Ai)?;
    }
    Ok(())
}

/// `continuePreparation`: within its abort range, if it has one, and a
/// captured building is still an enemy's to take. (The other powers' own
/// tests are of powers not ported.)
fn continue_preparation(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> bool {
    if data.ability_abort_range < HUGE_DISTANCE
        && !dist_sqr_to_target(list, object, module)
            .is_none_or(|d| d <= data.ability_abort_range * data.ability_abort_range)
    {
        return false;
    }
    if power_type(ctx, data) != Some(BLACKLOTUS_CAPTURE) {
        return true;
    }
    let target = state(list, object, module).target;
    let Some(target) = list.find(target) else {
        return false;
    };
    crate::contain::relationship(list, ctx, object, target) != Relationship::Allies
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
/// unit is idle and using the ability. Black Lotus's capture gives up on a
/// building that is already an ally's before it starts.
fn start_preparation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    state(list, object, module).prep_frames = data.preparation_frames;
    if power_type(ctx, data) == Some(BLACKLOTUS_CAPTURE) {
        let target = state(list, object, module).target;
        if let Some(target) = list.find(target) {
            if crate::contain::relationship(list, ctx, object, target) == Relationship::Allies {
                return Ok(());
            }
            clear_conditions(list, object, &["UNPACKING"]);
            list.objects[object].module_conditions |= condition_bit("FIRING_A");
        }
    }
    if let Some(power) = data.special_power.as_deref() {
        crate::special_power::mark_triggered(list, ctx, object, power)?;
    }
    if ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    }
    list.objects[object].status |= crate::death::status_bit("USING_ABILITY");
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
    let kind = power_type(ctx, data);
    let target = state(list, object, module).target;
    if kind == Some(BLACKLOTUS_CAPTURE) {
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
            start_power_recharge(list, ctx, object, data)?;
        }
    } else if let Some(target) = list.find(target) {
        crate::stealth::disguise_as_object(list, ctx, object, Some(target))?;
    }
    if data.lose_stealth_on_trigger {
        crate::stealth::mark_as_detected_by_ability(list, ctx, object)?;
    }
    Ok(())
}

/// `finishAbility`: idle, or fleeing (not ported), and the ability is over.
fn finish_ability(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    let s = state(list, object, module);
    s.within_start_ability_range = false;
    s.packing = PackingState::None;
    let valid_target = s.target_pos != [0.0; 3] || s.target != INVALID_ID;
    if data.flee_range_after_completion != 0.0 && valid_target {
        return Err(unsupported(
            "fleeing after a special ability is not ported".to_owned(),
        ));
    }
    if ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
    }
    on_exit(list, object, module);
    Ok(())
}

/// Past the trigger: pack if it must, and otherwise it is over.
fn after_trigger(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialAbilityUpdateModuleData,
) -> io::Result<()> {
    if need_to_pack(state(list, object, module), data) {
        start_pack_animation(list, ctx, object, module, data, true)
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
    if list.objects[object].effectively_dead {
        on_exit(list, object, module);
        return Ok(calc_sleep_time(list, object, module, data));
    }
    if !state(list, object, module).active {
        return Ok(calc_sleep_time(list, object, module, data));
    }
    let Some(ai) = ai_module(list, object) else {
        on_exit(list, object, module);
        return Ok(calc_sleep_time(list, object, module, data));
    };
    if crate::ai::ai(list, object, ai).last_command_source != CommandSource::Ai {
        on_exit(list, object, module);
        return Ok(calc_sleep_time(list, object, module, data));
    }
    // Capture is broken by movement just as by a direct command. Facing the
    // target counts as being in use but not yet started, so it may move.
    let capture = power_type(ctx, data) == Some(BLACKLOTUS_CAPTURE);
    if capture {
        let s = state(list, object, module);
        let in_use = s.packing != PackingState::None && s.within_start_ability_range;
        if in_use && !s.facing_initiated && crate::ai::ai(list, object, ai).is_moving() {
            on_exit(list, object, module);
            return Ok(calc_sleep_time(list, object, module, data));
        }
    }
    if handle_packing_processing(list, ctx, object, module, data)? {
        return Ok(calc_sleep_time(list, object, module, data));
    }
    let target = state(list, object, module).target;
    let target_dead = target != INVALID_ID
        && list
            .find(target)
            .is_some_and(|t| list.objects[t].effectively_dead);
    let target_allied = capture
        && target != INVALID_ID
        && list
            .find(target)
            .is_some_and(|t| list.objects[t].team == list.objects[object].team);
    // A hidden target slips away before the preparation completes; one still
    // hidden once it has is caught.
    let target_hidden = capture
        && state(list, object, module).prep_frames != 0
        && target != INVALID_ID
        && list.find(target).is_some_and(|t| {
            let o = &list.objects[t];
            o.status & crate::death::status_bit("STEALTHED") != 0
                && o.status & crate::death::status_bit("DETECTED") == 0
        });
    let has_power = data.special_power.as_deref().is_some_and(|power| {
        (0..list.objects[object].modules.len()).any(|m| {
            crate::upgrade::module_data(list, ctx, object, m)
                .and_then(|d| d.special_power_module())
                .is_some_and(|d| d.special_power.as_deref() == Some(power))
        })
    });
    if target_dead || target_allied || target_hidden || !has_power {
        crate::ai_player::ai_idle_from(list, ctx, object, CommandSource::Ai)?;
        on_exit(list, object, module);
        return Ok(calc_sleep_time(list, object, module, data));
    }
    if data.persistent_prep_frames > 0 {
        return Err(unsupported(
            "a persistent special ability is not ported".to_owned(),
        ));
    }
    if state(list, object, module).prep_frames != 0 {
        state(list, object, module).prep_frames -= 1;
        if state(list, object, module).prep_frames == 0 {
            trigger_ability_effect(list, ctx, object, module, data)?;
            list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
            after_trigger(list, ctx, object, module, data)?;
        } else if !continue_preparation(list, ctx, object, module, data) {
            list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
            after_trigger(list, ctx, object, module, data)?;
        }
    } else if is_within_start_ability_range(list, ctx, object, module, data)? {
        state(list, object, module).within_start_ability_range = true;
        if !is_facing(list, object, module, ai) && need_to_face(state(list, object, module), data) {
            start_facing(list, ctx, object, module, ai)?;
            return Ok(calc_sleep_time(list, object, module, data));
        }
        if need_to_unpack(state(list, object, module), data) {
            start_pack_animation(list, ctx, object, module, data, false)?;
            return Ok(calc_sleep_time(list, object, module, data));
        }
        if state(list, object, module).packing == PackingState::Unpacked {
            start_preparation(list, ctx, object, module, data)?;
            if state(list, object, module).prep_frames == 0 {
                trigger_ability_effect(list, ctx, object, module, data)?;
                list.objects[object].status &= !crate::death::status_bit("USING_ABILITY");
                after_trigger(list, ctx, object, module, data)?;
            }
        }
    } else if crate::ai::ai(list, object, ai).is_idle() {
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
