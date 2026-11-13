// Based on EA's GameLogicDispatch.cpp and AIGroup.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The unit-order cases of `GameLogic::logicMessageDispatcher`
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/System/GameLogicDispatch.cpp:500-1400`):
//! each reads its arguments unconditionally, then orders the transient group
//! (`list.ai_groups`) through the `AIGroup::group*` wrappers from
//! `GameLogic/AI/AIGroup.cpp`. The transient group is destroyed by the
//! dispatcher epilogue, not here.
//!
//! `MSG_DO_SPECIAL_POWER_OVERRIDE_DESTINATION` deliberately falls through
//! into `MSG_DO_ATTACK_OBJECT`, reading its `Coord3D` argument's first four
//! bytes as an `ObjectID`, as retail does (`:1183-1227`).

use std::io;

use super::Message;
use crate::ai::group::{
    group_attack_move_to_position, group_attack_object, group_attack_position, group_combat_drop,
    group_create_formation, group_dock, group_enter, group_force_attack_object, group_get_healed,
    group_get_repaired, group_guard_object, group_guard_position, group_hack_internet, group_idle,
    group_is_idle, group_move_to_position, group_move_to_position_append,
    group_override_special_power_destination, group_release_weapon_lock, group_repair,
    group_resume_construction, group_scatter, group_set_mine_clearing_detail,
    group_set_weapon_lock,
};
use crate::command_list::MessageArgument;
use crate::module::{CommandSource, GuardMode};
use crate::object::{NewObjectContext, ObjectId, ObjectList};
use crate::upgrade::controlling_player;
use crate::weapon::{WeaponLock, NO_MAX_SHOTS_LIMIT};

/// `MSG_DO_WEAPON`.
const MSG_DO_WEAPON: i32 = 1037;
/// `MSG_DO_WEAPON_AT_LOCATION`.
const MSG_DO_WEAPON_AT_LOCATION: i32 = 1038;
/// `MSG_DO_WEAPON_AT_OBJECT`.
const MSG_DO_WEAPON_AT_OBJECT: i32 = 1039;
/// `MSG_DO_SPECIAL_POWER`.
const MSG_DO_SPECIAL_POWER: i32 = 1040;
/// `MSG_DO_SPECIAL_POWER_AT_LOCATION`.
const MSG_DO_SPECIAL_POWER_AT_LOCATION: i32 = 1041;
/// `MSG_DO_SPECIAL_POWER_AT_OBJECT`.
const MSG_DO_SPECIAL_POWER_AT_OBJECT: i32 = 1042;
/// `MSG_EXIT`.
const MSG_EXIT: i32 = 1053;
/// `MSG_EVACUATE`.
const MSG_EVACUATE: i32 = 1054;
/// `MSG_COMBATDROP_AT_LOCATION`.
const MSG_COMBATDROP_AT_LOCATION: i32 = 1056;
/// `MSG_COMBATDROP_AT_OBJECT`.
const MSG_COMBATDROP_AT_OBJECT: i32 = 1057;
/// `MSG_DO_ATTACK_OBJECT`.
const MSG_DO_ATTACK_OBJECT: i32 = 1059;
/// `MSG_DO_FORCE_ATTACK_OBJECT`.
const MSG_DO_FORCE_ATTACK_OBJECT: i32 = 1060;
/// `MSG_DO_FORCE_ATTACK_GROUND`.
const MSG_DO_FORCE_ATTACK_GROUND: i32 = 1061;
/// `MSG_GET_REPAIRED`.
const MSG_GET_REPAIRED: i32 = 1062;
/// `MSG_GET_HEALED`.
const MSG_GET_HEALED: i32 = 1063;
/// `MSG_DO_REPAIR`.
const MSG_DO_REPAIR: i32 = 1064;
/// `MSG_RESUME_CONSTRUCTION`.
const MSG_RESUME_CONSTRUCTION: i32 = 1065;
/// `MSG_ENTER`.
const MSG_ENTER: i32 = 1066;
/// `MSG_DOCK`.
const MSG_DOCK: i32 = 1067;
/// `MSG_DO_MOVETO`.
const MSG_DO_MOVETO: i32 = 1068;
/// `MSG_DO_ATTACKMOVETO`.
const MSG_DO_ATTACKMOVETO: i32 = 1069;
/// `MSG_DO_FORCEMOVETO`.
const MSG_DO_FORCEMOVETO: i32 = 1070;
/// `MSG_ADD_WAYPOINT`.
const MSG_ADD_WAYPOINT: i32 = 1071;
/// `MSG_DO_GUARD_POSITION`.
const MSG_DO_GUARD_POSITION: i32 = 1072;
/// `MSG_DO_GUARD_OBJECT`.
const MSG_DO_GUARD_OBJECT: i32 = 1073;
/// `MSG_DO_STOP`.
const MSG_DO_STOP: i32 = 1074;
/// `MSG_DO_SCATTER`.
const MSG_DO_SCATTER: i32 = 1075;
/// `MSG_INTERNET_HACK`.
const MSG_INTERNET_HACK: i32 = 1076;
/// `MSG_SWITCH_WEAPONS`.
const MSG_SWITCH_WEAPONS: i32 = 1079;
/// `MSG_DO_SPECIAL_POWER_OVERRIDE_DESTINATION`.
const MSG_DO_SPECIAL_POWER_OVERRIDE_DESTINATION: i32 = 1086;
/// `MSG_DO_SALVAGE`.
const MSG_DO_SALVAGE: i32 = 1087;
/// `MSG_CREATE_FORMATION`.
const MSG_CREATE_FORMATION: i32 = 1094;
/// `MSG_SET_MINE_CLEARING_DETAIL`.
const MSG_SET_MINE_CLEARING_DETAIL: i32 = 1096;
/// `PRIMARY_WEAPON`.
const PRIMARY_WEAPON: usize = 0;

/// `GameMessage::getArgument`, `None` past the count.
fn argument(msg: &Message, index: usize) -> Option<&MessageArgument> {
    msg.arguments.get(index)
}

/// The argument's four bytes read as the union's `Int`, whatever type they
/// were recorded as. The original casts `m_data` with no type check.
fn integer_argument(msg: &Message, index: usize) -> Option<i32> {
    Some(match argument(msg, index)? {
        MessageArgument::Integer(value) => *value,
        MessageArgument::Real(value) => value.to_bits() as i32,
        MessageArgument::Boolean(value) => i32::from(*value),
        MessageArgument::ObjectId(value)
        | MessageArgument::DrawableId(value)
        | MessageArgument::TeamId(value)
        | MessageArgument::Timestamp(value) => *value as i32,
        MessageArgument::Pixel(value) => value[0],
        MessageArgument::WideChar(value) => i32::from(*value),
        MessageArgument::Location(value) => value[0].to_bits() as i32,
        MessageArgument::PixelRegion(value) => value[0],
    })
}

/// The argument's four bytes read as an `ObjectID` (`UnsignedInt`), whatever
/// type they were recorded as. This is how retail reads the `Coord3D` of
/// `MSG_DO_SPECIAL_POWER_OVERRIDE_DESTINATION` when it falls through.
fn object_id_argument(msg: &Message, index: usize) -> Option<ObjectId> {
    integer_argument(msg, index).map(|value| value as u32)
}

/// The argument read as a `Coord3D`.
fn location_argument(msg: &Message, index: usize) -> io::Result<[f32; 3]> {
    match argument(msg, index) {
        Some(MessageArgument::Location(value)) => Ok(*value),
        _ => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!(
                "game message {} argument {} is not a location",
                msg.kind, index
            ),
        )),
    }
}

/// The argument's four bytes read as the union's `Real`, whatever type they
/// were recorded as. The original casts `m_data` with no type check.
fn real_argument(msg: &Message, index: usize) -> Option<f32> {
    Some(match argument(msg, index)? {
        MessageArgument::Real(value) => *value,
        MessageArgument::Integer(value) => f32::from_bits(*value as u32),
        MessageArgument::Boolean(value) => f32::from_bits(u32::from(*value)),
        MessageArgument::ObjectId(value)
        | MessageArgument::DrawableId(value)
        | MessageArgument::TeamId(value)
        | MessageArgument::Timestamp(value) => f32::from_bits(*value),
        MessageArgument::Pixel(value) => f32::from_bits(value[0] as u32),
        MessageArgument::WideChar(value) => f32::from_bits(u32::from(*value)),
        MessageArgument::Location(value) => value[0],
        MessageArgument::PixelRegion(value) => f32::from_bits(value[0] as u32),
    })
}

/// `INVALID_ANGLE`, the original's "no orientation" argument.
const INVALID_ANGLE: f32 = -100.0;

/// The group's live members in `m_memberList` order.
fn members(list: &ObjectList, group: u32) -> Vec<usize> {
    list.ai_group_members(group)
}

/// `GuardMode` as the message's integer.
fn guard_mode(message: &Message, index: usize) -> GuardMode {
    match integer_argument(message, index) {
        Some(1) => GuardMode::WithoutPursuit,
        Some(2) => GuardMode::FlyingUnitsOnly,
        _ => GuardMode::Normal,
    }
}

/// `SpecialPowerStore::findSpecialPowerTemplateByID`, for the group
/// wrappers, which pass the template's name to the ported power modules.
fn special_power_name<'a>(ctx: &'a NewObjectContext<'_>, id: u32) -> Option<&'a [u8]> {
    ctx.special_powers
        .find_by_id(id)
        .map(|power| power.name.as_slice())
}

/// `AIGroup::groupDoSpecialPower`'s required-science gate per member
/// (`AIGroup.cpp:2648-2656`).
fn has_power_science(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> bool {
    let Some(template) = ctx.special_powers.find(power) else {
        return false;
    };
    if template.required_science == iron_dunes_data::science::SCIENCE_INVALID {
        return true;
    }
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].has_science(template.required_science)
}

/// The member loop of `groupDoSpecialPower`, `...AtLocation` and
/// `...AtObject`: each member with the required science runs `apply`.
fn group_do_special_power(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    power: &[u8],
    apply: impl Fn(&mut ObjectList, &mut NewObjectContext<'_>, usize) -> io::Result<()>,
) -> io::Result<()> {
    for &member in group {
        if !has_power_science(list, ctx, member, power) {
            continue;
        }
        apply(list, ctx, member)?;
    }
    Ok(())
}

/// `AIGroup::groupDoSpecialPower`'s body for one member past the science
/// gate: `ActionManager::canDoSpecialPower` (the power's type, a fully
/// charged module and a no-target kind) decides whether the module's
/// `doSpecialPower` runs, and a member that uses it gives itself away as a
/// defector (`AIGroup.cpp:2658-2665`).
fn do_special_power_from_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    options: u32,
) -> io::Result<()> {
    if !crate::special_power::can_do_special_power_from_player(list, ctx, object, power)? {
        return Ok(());
    }
    crate::special_power::do_special_power_with_options(list, ctx, object, power, options)?;
    crate::capture::clear_undetected_defector(list, object);
    Ok(())
}

/// `AIGroup::groupDoSpecialPowerAtLocation`'s body for one member past the
/// science gate (`AIGroup.cpp:2705-2713`): the module fires only when
/// `ActionManager::canDoSpecialPowerAtLocation` (as the player, with the
/// source requirements: a fully charged module) allows it, and the member
/// then gives itself away as a defector.
fn do_special_power_at_location_from_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    pos: [f32; 3],
    angle: Option<f32>,
    options: u32,
) -> io::Result<()> {
    if !crate::special_power::can_do_special_power_at_location_from_player(
        list, ctx, object, power, pos,
    )? {
        return Ok(());
    }
    crate::special_power::do_special_power_at_location_with_options_and_angle(
        list, ctx, object, power, pos, angle, options,
    )?;
    crate::capture::clear_undetected_defector(list, object);
    Ok(())
}

/// `AIGroup::groupDoSpecialPowerAtObject`'s body for one member past the
/// science gate (`AIGroup.cpp:2745-2752`), gated by
/// `ActionManager::canDoSpecialPowerAtObject` as the player.
fn do_special_power_at_object_from_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    target: usize,
    options: u32,
) -> io::Result<()> {
    if !crate::special_power::can_do_special_power_at_object_from_player(
        list, ctx, object, power, target,
    )? {
        return Ok(());
    }
    crate::special_power::do_special_power_at_object_with_options(
        list, ctx, object, power, target, options,
    )?;
    crate::capture::clear_undetected_defector(list, object);
    Ok(())
}

/// `MSG_DO_ATTACK_OBJECT` and the fallthrough of
/// `MSG_DO_SPECIAL_POWER_OVERRIDE_DESTINATION`
/// (`GameLogicDispatch.cpp:1207-1227`).
fn do_attack_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
    group: &mut Option<u32>,
) -> io::Result<()> {
    let Some(enemy) = object_id_argument(msg, 0).and_then(|id| list.find(id)) else {
        return Ok(());
    };
    let Some(id) = *group else {
        return Ok(());
    };
    let order = members(list, id);
    group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
    group_attack_object(
        list,
        ctx,
        &order,
        enemy,
        NO_MAX_SHOTS_LIMIT,
        CommandSource::Player,
    )
}

/// The optional source group of the special-power messages: retail creates
/// and destroys a one-member group when the source object exists, else uses
/// the selection (`GameLogicDispatch.cpp:687-772`).
fn source_group(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, source: usize) -> u32 {
    let id = list.ai_groups.create_group();
    let object = &list.objects[source];
    let thing = &ctx.things.templates[object.template];
    let has_ai = object
        .modules
        .iter()
        .any(|m| matches!(m.state, crate::module::ModuleState::Ai(_)));
    if has_ai
        || crate::game_logic::is_kind_of(thing, "STRUCTURE")
        || crate::game_logic::is_kind_of(thing, "ALWAYS_SELECTABLE")
    {
        let member = object.id;
        list.ai_groups.add_member(id, member);
    }
    id
}

/// Handle `msg` if its type belongs here.
pub fn handle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
    group: &mut Option<u32>,
) -> io::Result<bool> {
    match msg.kind {
        // `MSG_DO_FORCEMOVETO` (`:788-800`) has its own case with the same
        // body as the move: the force is the client's choice of message,
        // and the logic orders an ordinary group move.
        MSG_DO_MOVETO | MSG_DO_SALVAGE | MSG_DO_FORCEMOVETO => {
            let dest = location_argument(msg, 0)?;
            if let Some(id) = *group {
                let order = members(list, id);
                group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                group_move_to_position(list, ctx, &order, dest, CommandSource::Player)?;
            }
        }
        MSG_DO_ATTACK_OBJECT => do_attack_object(list, ctx, msg, group)?,
        MSG_ADD_WAYPOINT => {
            let dest = location_argument(msg, 0)?;
            if let Some(id) = *group {
                let order = members(list, id);
                group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                group_move_to_position_append(list, ctx, &order, dest, CommandSource::Player)?;
            }
        }
        MSG_DO_GUARD_POSITION => {
            let pos = location_argument(msg, 0)?;
            let mode = guard_mode(msg, 1);
            if let Some(id) = *group {
                let order = members(list, id);
                group_guard_position(list, ctx, &order, pos, mode, CommandSource::Player)?;
            }
        }
        // `:847-860`: an object that is gone ends the case before the
        // guard mode is read.
        MSG_DO_GUARD_OBJECT => {
            if let Some(guarded) = object_id_argument(msg, 0).and_then(|id| list.find(id)) {
                let mode = guard_mode(msg, 1);
                if let Some(id) = *group {
                    let order = members(list, id);
                    group_guard_object(list, ctx, &order, guarded, mode, CommandSource::Player)?;
                }
            }
        }
        MSG_DO_STOP => {
            if let Some(id) = *group {
                let order = members(list, id);
                group_idle(list, ctx, &order, CommandSource::Player)?;
            }
        }
        MSG_ENTER => {
            let goal = object_id_argument(msg, 1).and_then(|id| list.find(id));
            if let (Some(goal), Some(id)) = (goal, *group) {
                let order = members(list, id);
                group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                group_enter(list, ctx, &order, goal, CommandSource::Player)?;
            }
        }
        MSG_DO_ATTACKMOVETO => {
            let dest = location_argument(msg, 0)?;
            if let Some(id) = *group {
                let order = members(list, id);
                group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                group_attack_move_to_position(list, ctx, &order, dest, CommandSource::Player)?;
            }
        }
        MSG_DO_WEAPON => {
            let slot = integer_argument(msg, 0).unwrap_or(0) as usize;
            let max_shots = integer_argument(msg, 1).unwrap_or(0);
            if let Some(id) = *group {
                let order = members(list, id);
                if group_set_weapon_lock(list, &order, slot, WeaponLock::Temporarily) {
                    group_attack_position(
                        list,
                        ctx,
                        &order,
                        None,
                        max_shots,
                        CommandSource::Player,
                    )?;
                }
            }
        }
        MSG_DO_WEAPON_AT_LOCATION => {
            let slot = integer_argument(msg, 0).unwrap_or(0) as usize;
            let pos = location_argument(msg, 1)?;
            let max_shots = integer_argument(msg, 2).unwrap_or(0);
            if let Some(id) = *group {
                let order = members(list, id);
                if group_set_weapon_lock(list, &order, slot, WeaponLock::Temporarily) {
                    group_attack_position(
                        list,
                        ctx,
                        &order,
                        Some(pos),
                        max_shots,
                        CommandSource::Player,
                    )?;
                }
            }
        }
        MSG_DO_WEAPON_AT_OBJECT => {
            let slot = integer_argument(msg, 0).unwrap_or(0) as usize;
            let target = object_id_argument(msg, 1).and_then(|id| list.find(id));
            let max_shots = integer_argument(msg, 2).unwrap_or(0);
            if let (Some(target), Some(id)) = (target, *group) {
                let order = members(list, id);
                if group_set_weapon_lock(list, &order, slot, WeaponLock::Temporarily) {
                    group_attack_object(
                        list,
                        ctx,
                        &order,
                        target,
                        max_shots,
                        CommandSource::Player,
                    )?;
                }
            }
        }
        MSG_DO_SPECIAL_POWER => {
            let power_id = integer_argument(msg, 0).unwrap_or(0) as u32;
            let options = integer_argument(msg, 1).unwrap_or(0) as u32;
            let source = object_id_argument(msg, 2).and_then(|id| list.find(id));
            // A missing template makes the member loop do nothing, but the
            // source group is still created and destroyed, consuming an id.
            let power = special_power_name(ctx, power_id)
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
            if let Some(source) = source {
                let id = source_group(list, ctx, source);
                let order = members(list, id);
                group_do_special_power(list, ctx, &order, &power, |list, ctx, object| {
                    do_special_power_from_player(list, ctx, object, &power, options)
                })?;
                list.ai_groups.destroy_group(id);
            } else if let Some(id) = *group {
                let order = members(list, id);
                group_do_special_power(list, ctx, &order, &power, |list, ctx, object| {
                    do_special_power_from_player(list, ctx, object, &power, options)
                })?;
            }
        }
        MSG_DO_SPECIAL_POWER_AT_LOCATION => {
            let power_id = integer_argument(msg, 0).unwrap_or(0) as u32;
            let pos = location_argument(msg, 1)?;
            // `objectInWay` (argument 3) is read only by the unported
            // `ActionManager::canDoSpecialPowerAtLocation`; the module's own
            // location form never sees it. The angle (argument 2) reaches
            // `OCLSpecialPower`'s created objects.
            let angle = real_argument(msg, 2).filter(|angle| *angle != INVALID_ANGLE);
            let options = integer_argument(msg, 4).unwrap_or(0) as u32;
            let source = object_id_argument(msg, 5).and_then(|id| list.find(id));
            let power = special_power_name(ctx, power_id)
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
            if let Some(source) = source {
                let id = source_group(list, ctx, source);
                let order = members(list, id);
                group_do_special_power(list, ctx, &order, &power, |list, ctx, object| {
                    do_special_power_at_location_from_player(
                        list, ctx, object, &power, pos, angle, options,
                    )
                })?;
                list.ai_groups.destroy_group(id);
            } else if let Some(id) = *group {
                let order = members(list, id);
                group_do_special_power(list, ctx, &order, &power, |list, ctx, object| {
                    do_special_power_at_location_from_player(
                        list, ctx, object, &power, pos, angle, options,
                    )
                })?;
            }
        }
        MSG_DO_SPECIAL_POWER_AT_OBJECT => {
            let power_id = integer_argument(msg, 0).unwrap_or(0) as u32;
            let target = object_id_argument(msg, 1).and_then(|id| list.find(id));
            let Some(target) = target else {
                return Ok(true);
            };
            let options = integer_argument(msg, 2).unwrap_or(0) as u32;
            let source = object_id_argument(msg, 3).and_then(|id| list.find(id));
            let power = special_power_name(ctx, power_id)
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
            if let Some(source) = source {
                let id = source_group(list, ctx, source);
                let order = members(list, id);
                group_do_special_power(list, ctx, &order, &power, |list, ctx, object| {
                    do_special_power_at_object_from_player(
                        list, ctx, object, &power, target, options,
                    )
                })?;
                list.ai_groups.destroy_group(id);
            } else if let Some(id) = *group {
                let order = members(list, id);
                group_do_special_power(list, ctx, &order, &power, |list, ctx, object| {
                    do_special_power_at_object_from_player(
                        list, ctx, object, &power, target, options,
                    )
                })?;
            }
        }
        MSG_EXIT => {
            let exiter = object_id_argument(msg, 0).and_then(|id| list.find(id));
            let Some(exiter) = exiter else {
                return Ok(true);
            };
            let Some(id) = *group else {
                return Ok(true);
            };
            // `getSingleObjectFromSelection`: the first selected id (retail
            // only asserts a single selection in debug builds).
            let Some(container) = members(list, id).first().copied() else {
                return Ok(true);
            };
            let player = usize::try_from(msg.player).ok();
            if player != Some(controlling_player(list, ctx, exiter)) {
                return Ok(true);
            }
            group_release_weapon_lock(list, &[exiter], WeaponLock::Temporarily);
            let module = list.objects[exiter]
                .modules
                .iter()
                .rposition(|m| matches!(m.state, crate::module::ModuleState::Ai(_)));
            if let Some(module) = module {
                let container = list.objects[container].id;
                crate::ai::deliver::ai_exit_from(
                    list,
                    ctx,
                    exiter,
                    module,
                    CommandSource::Player,
                    Some(container),
                )?;
            }
        }
        MSG_EVACUATE => {
            if let Some(id) = *group {
                let order = members(list, id);
                group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                crate::ai::evacuate::group_evacuate(list, ctx, &order, CommandSource::Player)?;
            }
        }
        MSG_COMBATDROP_AT_LOCATION => {
            let pos = location_argument(msg, 0)?;
            if let Some(id) = *group {
                let order = members(list, id);
                group_combat_drop(list, ctx, &order, None, pos, CommandSource::Player)?;
            }
        }
        MSG_COMBATDROP_AT_OBJECT => {
            let Some(target) = object_id_argument(msg, 0).and_then(|id| list.find(id)) else {
                // Retail dereferences the target's position without a null
                // check; a playback that reached this cannot be matched.
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "MSG_COMBATDROP_AT_OBJECT with a missing target dereferences NULL in \
                     retail 1.04",
                ));
            };
            let pos = list.objects[target].position;
            if let Some(id) = *group {
                let order = members(list, id);
                group_combat_drop(list, ctx, &order, Some(target), pos, CommandSource::Player)?;
            }
        }
        MSG_DO_FORCE_ATTACK_OBJECT => {
            let enemy = object_id_argument(msg, 0).and_then(|id| list.find(id));
            if let (Some(enemy), Some(id)) = (enemy, *group) {
                let order = members(list, id);
                group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                group_force_attack_object(
                    list,
                    ctx,
                    &order,
                    enemy,
                    NO_MAX_SHOTS_LIMIT,
                    CommandSource::Player,
                )?;
            }
        }
        MSG_DO_FORCE_ATTACK_GROUND => {
            let pos = location_argument(msg, 0)?;
            if let Some(id) = *group {
                let order = members(list, id);
                let requires_primary_weapon = !group_is_idle(list, &order);
                if requires_primary_weapon {
                    group_set_weapon_lock(list, &order, PRIMARY_WEAPON, WeaponLock::Temporarily);
                } else {
                    group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                }
                group_attack_position(
                    list,
                    ctx,
                    &order,
                    Some(pos),
                    NO_MAX_SHOTS_LIMIT,
                    CommandSource::Player,
                )?;
                if requires_primary_weapon {
                    group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                }
            }
        }
        MSG_GET_REPAIRED => {
            let depot = object_id_argument(msg, 0).and_then(|id| list.find(id));
            if let (Some(depot), Some(id)) = (depot, *group) {
                let order = members(list, id);
                group_get_repaired(list, ctx, &order, depot, CommandSource::Player)?;
            }
        }
        // `:1122-1136`.
        MSG_GET_HEALED => {
            let heal_dest = object_id_argument(msg, 0).and_then(|id| list.find(id));
            if let (Some(heal_dest), Some(id)) = (heal_dest, *group) {
                let order = members(list, id);
                group_get_healed(list, ctx, &order, heal_dest, CommandSource::Player)?;
            }
        }
        MSG_DO_REPAIR => {
            let target = object_id_argument(msg, 0).and_then(|id| list.find(id));
            if let (Some(target), Some(id)) = (target, *group) {
                let order = members(list, id);
                group_repair(list, ctx, &order, target)?;
            }
        }
        MSG_RESUME_CONSTRUCTION => {
            let target = object_id_argument(msg, 0).and_then(|id| list.find(id));
            if let (Some(target), Some(id)) = (target, *group) {
                let order = members(list, id);
                group_resume_construction(list, ctx, &order, target)?;
            }
        }
        MSG_DOCK => {
            let dock = object_id_argument(msg, 0).and_then(|id| list.find(id));
            if let (Some(dock), Some(id)) = (dock, *group) {
                let order = members(list, id);
                group_dock(list, ctx, &order, dock, CommandSource::Player)?;
            }
        }
        MSG_DO_SCATTER => {
            if let Some(id) = *group {
                let order = members(list, id);
                group_scatter(list, ctx, &order, CommandSource::Player)?;
            }
        }
        MSG_INTERNET_HACK => {
            if let Some(id) = *group {
                let order = members(list, id);
                group_release_weapon_lock(list, &order, WeaponLock::Temporarily);
                group_hack_internet(list, ctx, &order, CommandSource::Player)?;
            }
        }
        MSG_SWITCH_WEAPONS => {
            let slot = integer_argument(msg, 0).unwrap_or(0) as usize;
            if let Some(id) = *group {
                let order = members(list, id);
                group_set_weapon_lock(list, &order, slot, WeaponLock::Permanently);
            }
        }
        MSG_DO_SPECIAL_POWER_OVERRIDE_DESTINATION => {
            let loc = location_argument(msg, 0)?;
            let source = object_id_argument(msg, 2).and_then(|id| list.find(id));
            if let Some(source) = source {
                let id = source_group(list, ctx, source);
                let order = members(list, id);
                group_override_special_power_destination(list, ctx, &order, loc);
                list.ai_groups.destroy_group(id);
            } else if let Some(id) = *group {
                let order = members(list, id);
                group_override_special_power_destination(list, ctx, &order, loc);
            }
            // No `break`: retail falls through into `MSG_DO_ATTACK_OBJECT`
            // and re-reads argument 0 as an `ObjectID`.
            do_attack_object(list, ctx, msg, group)?;
        }
        MSG_CREATE_FORMATION => {
            if let Some(id) = *group {
                let order = members(list, id);
                group_create_formation(list, &order);
            }
        }
        MSG_SET_MINE_CLEARING_DETAIL => {
            if let Some(id) = *group {
                let order = members(list, id);
                group_set_mine_clearing_detail(list, ctx, &order, true);
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
