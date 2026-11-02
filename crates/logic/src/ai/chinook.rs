// Based on EA's ChinookAIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ChinookAIUpdate`: a supply truck that flies, landing for those who want to
//! enter or leave it and taking off again for anything else. An airfield for
//! healing, passengers joining its attacks, combat drops and its evacuation
//! runs are not ported; the last of these stops by name.

use super::jet::{do_command, set_locomotor_flags, set_max_lift};
use super::locomotion::scrub_velocity_2d;
use super::moving::{enter_idle, exit_state_to_clear, machine, wake_up_now};
use super::{ai, ai_mut, layer_height};
use crate::build_assistant::{find_position_around, ANY_Z_DELTA};
use crate::locomotor::{PRECISE_Z_POS, ULTRA_ACCURATE};
use crate::minefield::bounding_circle_radius;
use crate::module::{
    AiCommand, AiStateId, ChinookFlightStatus, CommandSource, LocomotorGoalType, ModuleState,
    LOCOMOTORSET_NORMAL, LOCOMOTORSET_TAXIING,
};
use crate::object::{set_layer, NewObjectContext, ObjectList, LAYER_GROUND};
use crate::pathfind::destination::adjust_to_landing_destination;
use crate::physics::physics_module;
use crate::upgrade::module_data;
use iron_dunes_data::locomotor::BIGNUM;
use iron_dunes_data::module::ModuleData;
use std::io;

/// `chooseLocomotorSet`.
fn choose_set(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    set: usize,
) {
    let Some(ModuleData::ChinookAiUpdate(data)) = module_data(list, ctx, object, module) else {
        unreachable!("a Chinook's AI module");
    };
    let [x, y, _] = list.objects[object].position;
    let surfaces = list.pathfinder.valid_surfaces_at(x, y);
    let now = ctx.frame;
    ai_mut(list, object, module).choose_locomotor_set(
        &data.supply.ai,
        set,
        ctx.locomotors,
        now,
        ctx.random,
        surfaces,
    );
}

/// `aiDoCommand` before the supply truck's: whether the Chinook took the
/// command to itself. Taking off, landing or dropping it waits. To idle or leave a
/// factory it passes through; anything else, on the ground, waits for it to
/// take off. Forgetting an airfield for healing changes nothing, none being
/// set. The caller has asked `isAllowedToRespondToAiCommands`.
pub(super) fn intercept_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<bool> {
    let status = ai(list, object, module).chinook.expect("a Chinook");
    let store = |list: &mut ObjectList, command| {
        ai_mut(list, object, module).chinook_pending = Some((command, source));
    };
    if matches!(
        status,
        ChinookFlightStatus::TakingOff
            | ChinookFlightStatus::Landing
            | ChinookFlightStatus::DoingCombatDrop
    ) {
        store(list, command);
        return Ok(true);
    }
    let passes = matches!(
        command,
        AiCommand::Idle
            | AiCommand::FollowPath {
                exit_production: true,
                ..
            }
    );
    if !passes && status != ChinookFlightStatus::Flying {
        store(list, command);
        set_flight_state(list, ctx, object, module, false)?;
        return Ok(true);
    }
    ai_mut(list, object, module).chinook_pending = None;
    Ok(false)
}

/// `setMyState` to `TAKING_OFF` or `LANDING`, from the AI, and
/// `ChinookTakeoffOrLandingState::onEnter`: on transport duty it loses its
/// supplies, and it stops drifting. It lands at the nearest clear place below
/// and takes off to its locomotor's height.
fn set_flight_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<()> {
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = crate::object::INVALID_ID;
    m.sleep_till = 0;
    wake_up_now(list, ctx, object, module);
    let state = ai_mut(list, object, module);
    state.last_command_source = CommandSource::Ai;
    state.chinook = Some(if landing {
        ChinookFlightStatus::Landing
    } else {
        ChinookFlightStatus::TakingOff
    });
    if landing {
        state.number_boxes = 0;
    }
    if let Some(p) = physics_module(list, ctx, object) {
        if let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state {
            scrub_velocity_2d(physics, 0.0);
        }
    }
    choose_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
    set_locomotor_flags(list, object, module, PRECISE_Z_POS | ULTRA_ACCURATE, 0);
    let pos = list.objects[object].position;
    let mut dest = pos;
    let layer = super::highest_layer_for_destination(list, ctx, dest)?;
    dest[2] = layer_height(list, ctx, dest[0], dest[1], layer)?;
    if landing {
        let radius = bounding_circle_radius(&list.objects[object].geometry) * 100.0;
        if let Some(found) = find_position_around(list, ctx, dest, radius, ANY_Z_DELTA, None)? {
            dest = found;
            adjust_to_landing_destination(list, ctx, object, &mut dest)?;
        }
        // Recalculated, as a place found is on the ground proper even if a
        // bridge is above it.
        let layer = super::highest_layer_for_destination(list, ctx, [dest[0], dest[1], pos[2]])?;
        dest[2] = layer_height(list, ctx, dest[0], dest[1], layer)?;
        set_layer(list, ctx, object, layer)?;
    } else {
        let state = ai(list, object, module);
        if let Some(current) = state.current_locomotor {
            dest[2] += state.locomotor_set.locomotors[current].preferred_height;
        }
        set_layer(list, ctx, object, LAYER_GROUND)?;
    }
    machine(list, object, module).state = AiStateId::ChinookFlight { dest, landing };
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `ChinookTakeoffOrLandingState::update`: within three units of its place, or
/// dead, it goes idle.
pub(super) fn update_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::ChinookFlight { dest, .. } = machine(list, object, module).state else {
        unreachable!("a Chinook's flight");
    };
    let mut done = list.objects[object].effectively_dead;
    if !done {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionExplicit(dest);
        let pos = list.objects[object].position;
        let d = [0, 1, 2].map(|i| pos[i] - dest[i]);
        done = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 3.0 * 3.0;
    }
    if done {
        exit_flight(list, ctx, object, module)?;
        enter_idle(list, ctx, object, module);
    }
    Ok(())
}

/// `ChinookTakeoffOrLandingState::onExit`.
pub(super) fn exit_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::ChinookFlight { landing, .. } = machine(list, object, module).state else {
        unreachable!("a Chinook's flight");
    };
    ai_mut(list, object, module).chinook = Some(if landing {
        ChinookFlightStatus::Landed
    } else {
        ChinookFlightStatus::Flying
    });
    set_locomotor_flags(list, object, module, 0, PRECISE_Z_POS | ULTRA_ACCURATE);
    // A dead one's lift may fight with its slow death.
    if !list.objects[object].effectively_dead {
        set_max_lift(list, object, module, BIGNUM);
    }
    if landing {
        choose_set(list, ctx, object, module, LOCOMOTORSET_TAXIING);
    } else {
        set_layer(list, ctx, object, LAYER_GROUND)?;
    }
    Ok(())
}

/// `OpenContain::hasObjectsWantingToEnterOrExit`: anyone in the state of
/// entering it or leaving it.
fn has_objects_wanting_to_enter_or_exit(list: &ObjectList, object: usize) -> bool {
    let id = list.objects[object].id;
    list.objects.iter().any(|o| {
        o.modules.iter().any(|m| match &m.state {
            ModuleState::Ai(ai) => {
                ai.machine
                    .as_ref()
                    .is_some_and(|machine| match &machine.state {
                        AiStateId::Enter(enter) => enter.goal == id,
                        AiStateId::Exit { goal } => *goal == id,
                        _ => false,
                    })
            }
            _ => false,
        })
    })
}

/// `ChinookAIUpdate::update`, with no airfield for healing and no victim for
/// its passengers on every tenth frame. With a container, when idle: a pending
/// command goes ahead, it lands for those wanting to enter or leave, and with
/// none it takes off again. Its rotor wash (a client effect, drawing from the
/// client random stream) is only near the ground. Then the supply truck update.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if crate::contain::contain_module_data(list, ctx, object).is_some() {
        let waiting = has_objects_wanting_to_enter_or_exit(list, object);
        let state = ai_mut(list, object, module);
        state.chinook_waiting = waiting;
        if state.is_idle_base() {
            let status = state.chinook.expect("a Chinook");
            if let Some((command, source)) = state.chinook_pending.take() {
                do_command(list, ctx, object, module, command, source)?;
            } else if waiting && status != ChinookFlightStatus::Landed {
                set_flight_state(list, ctx, object, module, true)?;
            } else if !waiting && status == ChinookFlightStatus::Landed {
                set_flight_state(list, ctx, object, module, false)?;
            }
        }
    }
    super::update_supply_truck(list, ctx, object, module)
}
