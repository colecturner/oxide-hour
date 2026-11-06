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
use std::io;

/// `aiFaceObject` and `aiFacePosition` through `aiDoCommand`: the dead
/// ignore it. A jet takes it when its `JetAIUpdate::aiDoCommand` passes it
/// to the base update: allowed to fly, not taking off, landing or taxiing,
/// with no command waiting (the original would replace one, which is not
/// modelled) and a locomotor. A Chinook takes it when flying with no
/// command waiting, as its `ChinookAIUpdate::aiDoCommand` does. A flying
/// Chinook's evacuation or head-off-map leg is cleared first, as that
/// command path does. The flight legs themselves, and a landed Chinook
/// that would take off first, still need the command kept for later,
/// which is not ported.
pub fn ai_face_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: Option<usize>,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if !super::deliver::is_accepting_commands(list, object, module) {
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
                    jet.has_pending_command,
                    state.current_locomotor.is_some(),
                )
            }),
            state
                .chinook
                .map(|status| (status, state.chinook_pending.is_some())),
        )
    };
    if let Some((allow_air_loco, takeoff, landing, taxi, pending, has_locomotor)) = jet {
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
        if pending {
            return Err(super::unsupported(
                "a jet with a pending command told to face something is not ported",
            ));
        }
        if !has_locomotor {
            return Err(super::unsupported(
                "a jet with no current locomotor told to face something is not ported",
            ));
        }
    } else if let Some((status, pending)) = chinook {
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
        if pending {
            return Err(super::unsupported(
                "a Chinook with a pending command told to face something is not ported",
            ));
        }
        // A flying Chinook passes the command to `SupplyTruckAIUpdate`, which
        // clears the machine. Its evacuation and head-off-map legs do not
        // lock it, unlike the other transports' states of those kinds.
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
