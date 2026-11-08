// Based on EA's AIStates.cpp and AIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AI_FACE_OBJECT` and `AI_FACE_POSITION`, `AIFaceState`: turning to an
//! object or a place, then idle.

use super::moving::{enter_idle, exit_state_to_clear, machine, wake_up_now};
use super::{ai, ai_mut, template};
use crate::game_logic::is_kind_of;
use crate::module::{AiCommand, AiStateId, CommandSource, LocomotorGoalType};
use crate::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::physics::relative_angle_2d;
use crate::upgrade::module_data;
use iron_dunes_data::module::ModuleData;
use std::io;

/// `isAllowedToRespondToAiCommands`, as `DeliverPayloadAIUpdate` extends it:
/// the dead, a unit that no longer accepts commands, a computer player's
/// sleeping unit, and a unit that forbids player commands ignore one.
pub(super) fn allowed_to_respond(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> bool {
    if list.objects[object].effectively_dead {
        return false;
    }
    if !super::deliver::is_accepting_commands(list, object, module) {
        return false;
    }
    if super::moving::is_computer_controlled(list, ctx, object)
        && ai(list, object, module).attitude == super::AI_SLEEP
    {
        return false;
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        return false;
    }
    true
}

/// `aiFaceObject` and `aiFacePosition` through `aiDoCommand`: the dead, a
/// computer player's sleeping units, and a unit that has stopped accepting
/// commands ignore it. A jet's `JetAIUpdate::aiDoCommand` first finds its
/// producer location (so a script-placed jet with no reserved space may fly),
/// then keeps the order in `m_mostRecentCommand`; taking off or landing it
/// pends it, a parked jet that may not fly takes off first, and otherwise it
/// passes through. A Chinook's `ChinookAIUpdate::aiDoCommand`
/// first forgets its airfield for healing, then keeps the order: taking off,
/// landing or dropping it pends it, and a Chinook on the ground takes off
/// first. Either keeps the face command for its update to reconstitute.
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
    if !allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    let command = match target {
        Some(target) => AiCommand::FaceObject(list.objects[target].id),
        None => AiCommand::FacePosition(pos),
    };
    if super::hack::intercept_pending(list, ctx, object, module, command.clone(), source)? {
        return Ok(());
    }
    if (ai(list, object, module).jet.is_some() || ai(list, object, module).chinook.is_some())
        && super::jet::intercept_command(list, ctx, object, module, command, source)?
    {
        return Ok(());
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
    let goal = match target {
        Some(t) => FaceGoal::Object(list.objects[t].id),
        None => FaceGoal::Position(pos),
    };
    ai_face_inner(list, ctx, object, module, goal, source)
}

/// `AICMD_FACE_OBJECT` past the command gate: the target is looked up by ID
/// as `AICommandParmsStorage::reconstitute` does, so a target that has gone
/// leaves nothing to face and `AIFaceState::onEnter` fails to idle.
pub(super) fn ai_face_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    target: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    // `AICommandParmsStorage::reconstitute` resolves the ID, so a target
    // that has gone is the null object `privateFaceObject` is given.
    let target = if list.find(target).is_some() {
        target
    } else {
        INVALID_ID
    };
    ai_face_inner(list, ctx, object, module, FaceGoal::Object(target), source)
}

/// `AICMD_FACE_POSITION` past the command gate.
pub(super) fn ai_face_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    ai_face_inner(list, ctx, object, module, FaceGoal::Position(pos), source)
}

/// What `privateFaceObject` or `privateFacePosition` sets as the goal.
#[derive(Clone, Copy)]
enum FaceGoal {
    Object(ObjectId),
    Position([f32; 3]),
}

fn ai_face_inner(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: FaceGoal,
    source: CommandSource,
) -> io::Result<()> {
    let o = &list.objects[object];
    if is_kind_of(&ctx.things.templates[o.template], "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    match goal {
        FaceGoal::Object(id) => m.goal_object = id,
        FaceGoal::Position(pos) => m.goal_position = pos,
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
    let of_object = matches!(goal, FaceGoal::Object(_));
    if let FaceGoal::Object(id) = goal {
        if list.find(id).is_none() {
            // `AIFaceState::onEnter` fails with a null goal object, and the
            // failure transition enters `AI_IDLE`.
            enter_idle(list, ctx, object, module);
            return Ok(());
        }
    }
    let m = machine(list, object, module);
    m.state = AiStateId::Face {
        object: of_object,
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
