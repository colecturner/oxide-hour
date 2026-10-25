// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Moving a unit to a position: `aiMoveToPosition`, which puts an idle
//! unit's state machine in `AI_MOVE_TO`; the state's entry adjusts the
//! destination, claims it and asks the pathfinder for a path, and its
//! update waits for that path. Following a path is not ported.
use super::{ai, ai_mut, unsupported, AI_SLEEP};
use crate::game_logic::is_kind_of;
use crate::locomotor::{DONUT_TIME_DELAY_FRAMES, ULTRA_ACCURATE};
use crate::module::{AiStateId, CommandSource, ModuleKind, MoveToState, FAST_AS_POSSIBLE};
use crate::object::{NewObjectContext, ObjectList};
use crate::pathfind::destination::{adjust_destination, snap_closest_goal_position};
use crate::pathfind::{queue_for_path, update_goal};
use crate::physics::is_doing_ground_movement;
use crate::player::PlayerType;
use crate::update::{UpdateRef, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use std::io;

/// `OBJECT_STATUS_IMMOBILE`, `OBJECT_STATUS_PARACHUTING` and
/// `OBJECT_STATUS_RIDER8`.
const OBJECT_STATUS_IMMOBILE: u128 = 1 << 42;
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
const OBJECT_STATUS_RIDER8: u128 = 1 << 37;

/// `AI_ALERT` and `AI_AGGRESSIVE`, the attitudes that make a computer
/// player's move an attack move.
const AI_ALERT: i32 = 1;
const AI_AGGRESSIVE: i32 = 2;

/// The AI modules whose moves are ported: the base module, and the
/// transport's, which only adds attack orders for its passengers.
const MOVING_AI_MODULES: [&[u8]; 2] = [b"AIUpdateInterface", b"TransportAIUpdate"];

/// The machine of an AI module with one.
fn machine(list: &mut ObjectList, object: usize, module: usize) -> &mut crate::module::AiMachine {
    ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
}

/// `UpdateModule::setWakeFrame` for the AI module.
fn set_wake_frame(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, module: usize) {
    let o = &list.objects[object];
    let phase = o.modules[module].update_phase(&ctx.things.templates[o.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        ctx.frame,
        UPDATE_SLEEP_NONE,
        phase,
    );
}

/// `AIUpdateInterface::wakeUpNow` (with `SLEEPY_AI`), from outside the
/// module's own update: a module asleep past next frame wakes next frame.
fn wake_up_now(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, module: usize) {
    let next = list.objects[object].modules[module]
        .update
        .map_or(0, |u| u.next_call_frame());
    let wake_frame = if next > ctx.frame {
        next - ctx.frame
    } else {
        UPDATE_SLEEP_NONE
    };
    if wake_frame > UPDATE_SLEEP_NONE {
        set_wake_frame(list, ctx, object, module);
    }
}

/// The mood matrix's controller: a computer player's unit has a mood,
/// a human player's does not.
fn is_computer_controlled(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type == PlayerType::Computer
}

/// `AIUpdateInterface::aiMoveToPosition`, through `aiDoCommand`: the
/// dead, and a computer player's units asleep, ignore it. Then
/// `privateMoveToPosition`: an immobile or disabled object stays; an
/// idle unit's machine is cleared (the idle state has no exit), its
/// goal set where it is told (a player's command, clipped to the map,
/// is not ported), its blocked state cleared, the command's source kept,
/// and it enters `AI_MOVE_TO`. Each change of state wakes the module.
/// A unit busy with something else would move in a temporary state,
/// which is not ported, nor are the other AI modules' moves.
pub fn ai_move_to_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice()) {
        return Err(unsupported(&format!(
            "moving a unit with {}, to a position, is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    if is_kind_of(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if source == CommandSource::Player {
        return Err(unsupported("a player's move command is not ported"));
    }
    if !ai(list, object, module).is_idle() {
        return Err(unsupported(
            "a busy unit's move to a position, in a temporary state, is not ported",
        ));
    }
    // AIStateMachine::clear: StateMachine::clear and internalClear.
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    wake_up_now(list, ctx, object, module);
    // setGoalPositionClipped, from the AI or a script, as given.
    machine(list, object, module).goal_position = pos;
    let state = ai_mut(list, object, module);
    state.blocked_frames = 0;
    state.is_blocked = false;
    state.is_blocked_and_stuck = false;
    state.last_command_source = source;
    enter_move_to(list, ctx, object, module)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `StateMachine::internalSetState(AI_MOVE_TO)` with
/// `AIMoveToState::onEnter`: the state may adjust its destination (it
/// has no goal object), heading for the machine's goal position. Then
/// `AIInternalMoveToState::onEnter`: an immobile object fails, which is
/// not ported; the current locomotor starts its move (the donut timer)
/// and, if ultra-accurate, keeps the destination as it is; the AI starts
/// moving. A destination it may adjust (not while parachuting or for
/// `RIDER8`) moves to the nearest place the unit can claim and reach,
/// or snaps to the nearest goal, and is claimed. The path is requested;
/// the state stops at the path's end and goes as fast as possible. The
/// moving and climbing model conditions are the drawable's, not kept.
fn enter_move_to(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let now = ctx.frame;
    let goal = machine(list, object, module).goal_position;
    machine(list, object, module).sleep_till = 0;
    let mut state = MoveToState {
        goal_position: goal,
        adjusts_destination: true,
        waiting_for_path: ai(list, object, module).waiting_for_path,
        try_one_more_repath: true,
        path_timestamp: 0,
    };
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_IMMOBILE != 0 {
        return Err(unsupported("an immobile unit's failed move is not ported"));
    }
    let (status, ai_state) = (o.status, ai_mut(list, object, module));
    if let Some(current) = ai_state.current_locomotor {
        let locomotor = &mut ai_state.locomotor_set.locomotors[current];
        locomotor.donut_timer = now + DONUT_TIME_DELAY_FRAMES;
        if locomotor.flags & ULTRA_ACCURATE != 0 {
            state.adjusts_destination = false;
        }
    }
    starting_move(ai_mut(list, object, module));
    let adjusts = status & OBJECT_STATUS_PARACHUTING == 0 && state.adjusts_destination;
    if adjusts && status & OBJECT_STATUS_RIDER8 == 0 {
        if !adjust_destination(list, ctx, object, &mut state.goal_position)? {
            snap_closest_goal_position(list, ctx, object, &mut state.goal_position)?;
        }
        update_goal(list, ctx, object, state.goal_position)?;
    }
    // computePath.
    state.waiting_for_path = true;
    request_path(list, ctx, object, module, state.goal_position, adjusts)?;
    starting_move(ai_mut(list, object, module));
    let ai_state = ai_mut(list, object, module);
    ai_state.path_extra_distance = 0.0;
    ai_state.desired_speed = FAST_AS_POSSIBLE;
    machine(list, object, module).state = AiStateId::MoveTo(state);
    Ok(())
}

/// `AIUpdateInterface::friend_startingMove`.
fn starting_move(ai: &mut crate::module::AiState) {
    ai.movement_complete = false;
    ai.is_moving = true;
    ai.blocked_frames = 0;
    ai.is_blocked_and_stuck = false;
}

/// `AIUpdateInterface::requestPath`: the destination is kept, and the
/// unit waits while the pathfinder queues it. A unit flying through the
/// air would take a straight path at once, and one asking again within
/// three frames of its last path would wait a second; neither is
/// ported.
fn request_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    is_final_goal: bool,
) -> io::Result<()> {
    let state = ai_mut(list, object, module);
    state.requested_destination = destination;
    state.is_final_goal = is_final_goal;
    let air = crate::locomotor::surface("AIR");
    if ai(list, object, module).locomotor_set.valid_surfaces & air != 0
        && !is_doing_ground_movement(list, ctx, object, ai(list, object, module))?
    {
        return Err(unsupported("a flying unit's quick path is not ported"));
    }
    let state = ai_mut(list, object, module);
    state.waiting_for_path = true;
    if state.path_timestamp > ctx.frame.wrapping_sub(3) {
        return Err(unsupported(
            "asking for a path again within three frames is not ported",
        ));
    }
    let id = list.objects[object].id;
    queue_for_path(list, id);
    Ok(())
}

/// `AIMoveToState::update` while waiting for its path: a computer
/// player's alert or aggressive unit would turn the move into an attack
/// move, and a missile chase its goal, which are not ported. Then
/// `AIInternalMoveToState::update`: waiting, the state notes the frame
/// and continues while the AI waits. A wait that ended without a path
/// fails, and following a path is not ported.
pub(crate) fn update_move_to(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let thing = &ctx.things.templates[list.objects[object].template];
    let mob_member = is_kind_of(thing, "INFANTRY") && is_kind_of(thing, "IGNORED_IN_GUI");
    let attitude = ai(list, object, module).attitude;
    if !mob_member
        && is_computer_controlled(list, ctx, object)
        && (attitude == AI_ALERT || attitude == AI_AGGRESSIVE)
    {
        return Err(unsupported(
            "a move turned into an attack move is not ported",
        ));
    }
    if is_kind_of(thing, "PROJECTILE") {
        return Err(unsupported("a missile's move is not ported"));
    }
    let now = ctx.frame;
    let waiting = ai(list, object, module).waiting_for_path;
    let AiStateId::MoveTo(state) = &mut machine(list, object, module).state else {
        unreachable!("the move-to state");
    };
    if !state.waiting_for_path {
        return Err(unsupported("following a path is not ported"));
    }
    state.path_timestamp = now;
    if !waiting {
        return Err(unsupported("a move that found no path is not ported"));
    }
    Ok(UPDATE_SLEEP_NONE)
}
