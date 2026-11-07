// Based on EA's AIStates.cpp and AIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AI_FACE_OBJECT` and `AI_FACE_POSITION`, `AIFaceState`: turning to an
//! object or a place, then idle.

use super::moving::{enter_idle, exit_state_to_clear, machine, wake_up_now};
use super::{ai, ai_mut, template};
use crate::game_logic::is_kind_of;
use crate::module::{AiStateId, ChinookFlightStatus, CommandSource, LocomotorGoalType};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::physics::relative_angle_2d;
use crate::upgrade::module_data;
use iron_dunes_data::module::ModuleData;
use std::io;

/// `aiFaceObject` and `aiFacePosition` through `aiDoCommand`: the dead, a
/// computer player's sleeping units, and a unit that has stopped accepting
/// commands ignore it. A jet's `JetAIUpdate::aiDoCommand` first finds its
/// producer location (so a script-placed jet with no reserved space may fly),
/// then takes the order when not taking off, landing or taxiing, replacing a
/// command already waiting. A flying Chinook's `ChinookAIUpdate::aiDoCommand`
/// first forgets its airfield for healing, then takes the order, replacing any
/// pending command. A flying Chinook's evacuation or head-off-map leg is
/// cleared first, as that command path does. A command given during a flight
/// leg, a parked jet that would take off first, and a landed Chinook that
/// would take off first still need the face command kept for later, which has
/// no `AiCommand` representation yet and is not ported.
pub fn ai_face_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: Option<usize>,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    // `JetAIUpdate::aiDoCommand` calls `getProducerLocation` before it asks
    // whether the command is allowed; that gives a script-placed jet with no
    // reserved parking space its flight locomotors. `ChinookAIUpdate::aiDoCommand`
    // likewise forgets its airfield for healing before the gate. Both changes
    // survive a command the unit then ignores.
    if ai(list, object, module).jet.is_some() {
        super::jet::get_producer_location(list, ctx, object, module);
    }
    if ai(list, object, module).chinook.is_some() {
        super::chinook::set_airfield_for_healing(list, ctx, object, module, INVALID_ID);
    }
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if !super::deliver::is_accepting_commands(list, object, module) {
        return Ok(());
    }
    if super::moving::is_computer_controlled(list, ctx, object)
        && ai(list, object, module).attitude == super::AI_SLEEP
    {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        return Ok(());
    }
    let (jet, chinook) = {
        let state = ai(list, object, module);
        (
            state.jet.as_ref().map(|jet| {
                (
                    jet.allow_air_loco,
                    jet.takeoff_in_progress,
                    jet.landing_in_progress,
                    jet.taxi_in_progress,
                )
            }),
            state.chinook,
        )
    };
    if let Some((allow_air_loco, takeoff, landing, taxi)) = jet {
        if takeoff || landing || taxi {
            return Err(super::unsupported(
                "a jet taking off, landing or taxiing told to face something is not ported",
            ));
        }
        if !allow_air_loco {
            return Err(super::unsupported(
                "a jet that may not fly told to face something is not ported",
            ));
        }
        // `JetAIUpdate::aiDoCommand` replaces a command waiting outside a
        // flight leg: it clears `HAS_PENDING_COMMAND` and lets the base
        // update take this one. `m_mostRecentCommand` would hold the face
        // command itself, which `AiCommand` cannot yet represent.
        ai_mut(list, object, module)
            .jet
            .as_mut()
            .expect("a jet")
            .has_pending_command = false;
    } else if let Some(status) = chinook {
        if status != ChinookFlightStatus::Flying {
            return Err(super::unsupported(match status {
                ChinookFlightStatus::Landed => {
                    "a landed Chinook told to face something is not ported"
                }
                ChinookFlightStatus::TakingOff => {
                    "a Chinook taking off told to face something is not ported"
                }
                ChinookFlightStatus::Landing => {
                    "a Chinook landing told to face something is not ported"
                }
                ChinookFlightStatus::DoingCombatDrop => {
                    "a Chinook doing a combat drop told to face something is not ported"
                }
                ChinookFlightStatus::Flying => unreachable!(),
            }));
        }
        // A flying Chinook passes the command through `ChinookAIUpdate` to
        // `SupplyTruckAIUpdate`, which replaces any pending command and
        // clears the machine. Its evacuation and head-off-map legs do not
        // lock it, unlike the other transports' states of those kinds.
        let state = ai_mut(list, object, module);
        state.chinook_pending = None;
        state.chinook_pending_repair = None;
        state.chinook_to_land = false;
        super::evacuate::end_chinook_leg_for_command(list, object, module);
    }
    ai_face(list, ctx, object, module, target, pos, source)
}

/// `AIUpdateInterface::privateFaceObject` and `privateFacePosition`: only
/// a mobile unit turns. The position is taken as given; clipping it to the
/// map's edges matters only for a place off the map.
pub(crate) fn ai_face(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: Option<usize>,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    let o = &list.objects[object];
    if is_kind_of(&ctx.things.templates[o.template], "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let id = target.map_or(INVALID_ID, |t| list.objects[t].id);
    let m = machine(list, object, module);
    if target.is_some() {
        m.goal_object = id;
    } else {
        m.goal_position = pos;
    }
    let state = ai_mut(list, object, module);
    state.blocked_frames = 0;
    state.is_blocked = false;
    state.is_blocked_and_stuck = false;
    state.last_command_source = source;
    // AIFaceState::onEnter.
    let state = ai(list, object, module);
    let can_turn_in_place = state
        .current_locomotor
        .is_some_and(|l| template(ctx, &state.locomotor_set.locomotors[l]).min_speed == 0.0);
    if target.is_some() && list.find(id).is_none() {
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let m = machine(list, object, module);
    m.state = AiStateId::Face {
        object: target.is_some(),
        can_turn_in_place,
    };
    // `StateMachine::internalSetState`: anytime the state changes, stop
    // sleeping.
    m.sleep_till = 0;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIFaceState::update`: within about two degrees it is done; otherwise
/// it turns in place, or heads for what it faces. Either way, then idle.
pub(super) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::Face {
        object: of_object,
        can_turn_in_place,
    } = machine(list, object, module).state
    else {
        unreachable!("a facing state");
    };
    let m = machine(list, object, module);
    let (goal, mut pos) = (m.goal_object, m.goal_position);
    if of_object {
        let Some(target) = list.find(goal) else {
            enter_idle(list, ctx, object, module);
            return Ok(());
        };
        pos = list.objects[target].position;
    }
    const REL_THRESH: f32 = 0.035;
    let rel = relative_angle_2d(&list.objects[object], pos);
    if rel.abs() < REL_THRESH {
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    ai_mut(list, object, module).locomotor_goal = if can_turn_in_place {
        LocomotorGoalType::Angle(list.objects[object].orientation + rel)
    } else {
        LocomotorGoalType::PositionExplicit(pos)
    };
    Ok(())
}
