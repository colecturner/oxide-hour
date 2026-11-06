// Based on EA's ChinookAIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ChinookAIUpdate`: a supply truck that flies, landing for those who want to
//! enter or leave it and taking off again for anything else. It brings a
//! reinforcement team to a destination, lands, empties its container, sets the
//! team active and takes off, and with `TransportsExit` it then heads back off
//! the map. An airfield for healing is not ported.

use super::evacuate;
use super::jet::{do_command, set_locomotor_flags, set_max_lift};
use super::locomotion::scrub_velocity_2d;
use super::moving::{enter_idle, exit_state_to_clear, machine, wake_up_now};
use super::{ai, ai_mut, layer_height};
use crate::build_assistant::{find_position_around, ANY_Z_DELTA};
use crate::capture::remove_all_contained;
use crate::locomotor::{PRECISE_Z_POS, ULTRA_ACCURATE};
use crate::minefield::bounding_circle_radius;
use crate::module::{
    AiCommand, AiStateId, ChinookFlightStatus, CommandSource, LocomotorGoalType, ModuleState,
    LOCOMOTORSET_NORMAL, LOCOMOTORSET_TAXIING,
};
use crate::object::{set_layer, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND};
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

/// The state machine goal object that marks an evacuation-and-exit run. It is
/// not an object: `AIMoveAndEvacuateState` only uses the goal position, and the
/// Chinook sequence keeps its original position there. `INVALID_ID` is no run,
/// the Chinook's own ID is a run that stays, and this is a run that leaves.
pub(super) const EVAC_EXIT_MARKER: ObjectId = u32::MAX;

/// Keep the evacuation run's origin and whether it exits in the machine's goal
/// fields while `ChinookFlight` stands for `LAND_AND_EVAC` or `TAKING_OFF`.
pub(super) fn mark_evac(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    origin: [f32; 3],
    and_exit: bool,
) {
    let id = list.objects[object].id;
    let m = machine(list, object, module);
    m.goal_position = origin;
    m.goal_object = if and_exit { EVAC_EXIT_MARKER } else { id };
    m.goal_path.clear();
}

/// Forget an evacuation run, if any. The machine's goal fields are otherwise
/// zero and empty during a flight.
pub(super) fn clear_evac_markers(list: &mut ObjectList, object: usize, module: usize) {
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
}

/// Forget the flight's own evacuation marker but keep a pending evacuation
/// order's destination and `and_exit`, which `goal_path` carries. A flight leg
/// that the original succeeds into `AI_IDLE` may still have such an order.
fn clear_active_evac_markers(list: &mut ObjectList, object: usize, module: usize) {
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
}

/// Whether the current flight belongs to an evacuation run, and whether it
/// leaves afterwards.
pub(super) fn evac_and_exit(list: &ObjectList, object: usize, module: usize) -> Option<bool> {
    let id = list.objects[object].id;
    let m = ai(list, object, module).machine.as_ref()?;
    if m.goal_object == id {
        Some(false)
    } else if m.goal_object == EVAC_EXIT_MARKER {
        Some(true)
    } else {
        None
    }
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
        // A command replaces any pending command, as `m_pendingCommand` is
        // overwritten, and the pending evacuation marker goes with it. A
        // state in progress keeps its own goal marker.
        machine(list, object, module).goal_path.clear();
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
    // `aiDoCommand` passes the command to the base update, which clears the
    // machine. A Chinook's `MOVE_TO_AND_EVAC` and `HEAD_OFF_MAP` do not lock
    // it, unlike the other transports' states of the same ported kinds.
    evacuate::end_chinook_leg_for_command(list, object, module);
    ai_mut(list, object, module).chinook_pending = None;
    Ok(false)
}

/// `setMyState` to `TAKING_OFF` or `LANDING`, from the AI: the machine is
/// cleared and the flight state entered. A Chinook's evacuation legs clear
/// first as their own unlocked states do, not as the locked transport ones.
pub(super) fn set_flight_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<()> {
    evacuate::end_chinook_leg_for_command(list, object, module);
    exit_state_to_clear(list, ctx, object, module)?;
    begin_flight(list, ctx, object, module, landing)
}

/// `ChinookTakeoffOrLandingState::onEnter`: on transport duty it loses its
/// supplies, and it stops drifting. It lands at the nearest clear place below
/// and takes off to its locomotor's height. `MOVE_TO_AND_EVAC` enters it
/// without clearing the state machine first.
pub(super) fn begin_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<()> {
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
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
/// dead, it goes on. A landing of `LAND_AND_EVAC(_AND_EXIT)` empties the
/// container and sets the team active (`EVAC_AND_TAKEOFF`/`EVAC_AND_EXIT`),
/// then `TAKING_OFF`/`TAKEOFF_AND_EXIT` starts; a take-off of `TAKING_OFF`
/// goes idle, of `TAKEOFF_AND_EXIT` heads off the map. `AI_IDLE` is the only
/// state that takes a pending command, so one given during an evacuation leg
/// waits for the take-off that follows rather than short-circuiting it.
pub(super) fn update_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::ChinookFlight { dest, landing } = machine(list, object, module).state else {
        unreachable!("a Chinook's flight");
    };
    let mut done = list.objects[object].effectively_dead;
    if !done {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionExplicit(dest);
        let pos = list.objects[object].position;
        let d = [0, 1, 2].map(|i| pos[i] - dest[i]);
        done = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 3.0 * 3.0;
    }
    if !done {
        return Ok(());
    }
    exit_flight(list, ctx, object, module)?;
    let dead = list.objects[object].effectively_dead;
    if dead {
        clear_evac_markers(list, object, module);
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let Some(and_exit) = evac_and_exit(list, object, module) else {
        // A plain `TAKING_OFF` or `LANDING` succeeds into `AI_IDLE`, where a
        // move-and-evacuate order given during the flight is reconstituted
        // and checks the status and distance again.
        clear_active_evac_markers(list, object, module);
        enter_idle(list, ctx, object, module);
        return Ok(());
    };
    let origin = ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine")
        .goal_position;
    if landing {
        // `LAND_AND_EVAC`/`LAND_AND_EVAC_AND_EXIT` succeed into
        // `EVAC_AND_TAKEOFF`/`EVAC_AND_EXIT`, which empty the container and
        // set the team active, then `TAKING_OFF`; a pending command waits for
        // that take-off rather than skipping the evacuation. `begin_flight`
        // clears the flight's goal path; keep the pending evacuation marker
        // that `goal_path` carries, as `m_pendingCommand` survives the state
        // change in the original.
        let pending = machine(list, object, module).goal_path.clone();
        remove_all_contained(list, ctx, object, false)?;
        let team = list.objects[object].team;
        ctx.teams.teams[team].set_active();
        begin_flight(list, ctx, object, module, false)?;
        mark_evac(list, object, module, origin, and_exit);
        machine(list, object, module).goal_path = pending;
        return Ok(());
    }
    if and_exit {
        // `TAKEOFF_AND_EXIT` succeeds into `HEAD_OFF_MAP`, so a pending
        // command is never reconstituted: the Chinook leaves the map.
        clear_evac_markers(list, object, module);
        return evacuate::enter_chinook_head_off_map(list, ctx, object, module, origin);
    }
    // `EVAC_AND_TAKEOFF` succeeds into `TAKING_OFF`, then `AI_IDLE`: a pending
    // command is taken by the next idle update.
    clear_active_evac_markers(list, object, module);
    enter_idle(list, ctx, object, module);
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

/// The passenger attack of `ChinookAIUpdate::update`: a Chinook with a victim
/// gives it to each rider with no victim of its own, if the container lets
/// passengers fire. `aiAttackObject(victim, 999, CMD_FROM_AI)` is a shot
/// limit, not the commented-out `privateAttackObject(victim, 9999, ...)`.
fn attack_passengers(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let Some(victim) = list.find(ai(list, object, module).current_victim) else {
        return Ok(());
    };
    if !crate::contain::is_passenger_allowed_to_fire(list, ctx, object, None)? {
        return Ok(());
    }
    // `getContainedItemsList`'s order, held while each rider's AI changes.
    let riders =
        crate::contain::contained_items(list, object).map_or(Vec::new(), <[usize]>::to_vec);
    for rider in riders {
        let Some(rider_module) = crate::pathfind::ai_module(list, rider) else {
            continue;
        };
        // `getCurrentVictim()` is null both for no victim and for one no
        // longer in the lookup table.
        if list
            .find(ai(list, rider, rider_module).current_victim)
            .is_some()
        {
            continue;
        }
        crate::ai::attack::ai_attack_object_with_max_shots(
            list,
            ctx,
            rider,
            rider_module,
            victim,
            999,
            CommandSource::Ai,
        )?;
    }
    Ok(())
}

/// `ChinookAIUpdate::update`, with no airfield for healing. With a container,
/// when idle: a pending command goes ahead, it lands for those wanting to
/// enter or leave, and with none it takes off again. On every tenth frame, a
/// rider with no victim joins its own attack, if the container lets passengers
/// fire. Its rotor wash (a client effect, drawing from the client random
/// stream) is only near the ground. Then the supply truck update.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if crate::contain::contain_module_data(list, ctx, object).is_some() {
        let waiting = has_objects_wanting_to_enter_or_exit(list, object);
        let idle = {
            let state = ai_mut(list, object, module);
            state.chinook_waiting = waiting;
            state.is_idle_base()
        };
        if idle {
            let status = ai(list, object, module).chinook.expect("a Chinook");
            let pending = ai_mut(list, object, module).chinook_pending.take();
            if let Some((command, source)) = pending {
                // A move-and-evacuate order that waited for a flight leg, or
                // for the take-off a far landing needed, is reconstituted
                // here; the original's `aiDoCommand` would run it now. Its
                // pending marker is in `goal_path`, not the machine's goal
                // object, which a combat drop or evacuation run keeps using.
                let resume = match &command {
                    AiCommand::MoveTo(destination) => {
                        evacuate::pending_evac(list, object, module, *destination)
                            .map(|and_exit| (*destination, and_exit))
                    }
                    _ => None,
                };
                if let Some((destination, and_exit)) = resume {
                    evacuate::resume_chinook_move_and_evacuate(
                        list,
                        ctx,
                        object,
                        module,
                        destination,
                        and_exit,
                    )?;
                } else {
                    do_command(list, ctx, object, module, command, source)?;
                }
            } else if waiting && status != ChinookFlightStatus::Landed {
                set_flight_state(list, ctx, object, module, true)?;
            } else if !waiting && status == ChinookFlightStatus::Landed {
                set_flight_state(list, ctx, object, module, false)?;
            }
        }
        if ctx.frame % 10 == 1 {
            attack_passengers(list, ctx, object, module)?;
        }
    }
    super::update_supply_truck(list, ctx, object, module)
}
