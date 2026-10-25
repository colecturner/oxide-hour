// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Moving a unit to a position: `aiMoveToPosition`, which puts an idle
//! unit's state machine in `AI_MOVE_TO`; the state's entry adjusts the
//! destination, claims it and asks the pathfinder for a path, which the
//! pathfinder's queue finds (`doPathfind`), and its update takes the
//! path. Following a path is not ported.
use super::{ai, ai_mut, unsupported, AI_SLEEP};
use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::locomotor::{surface, DONUT_TIME_DELAY_FRAMES, ULTRA_ACCURATE};
use crate::module::{
    AiStateId, CommandSource, LocomotorGoalType, ModuleKind, MoveToState, FAST_AS_POSSIBLE,
};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::pathfind::destination::{
    adjust_destination, snap_closest_goal_position, valid_movement_position, world_to_cell,
};
use crate::pathfind::path::Path;
use crate::pathfind::search::{find_path, is_line_passable};
use crate::pathfind::{
    ai_module, maximum_pathfind_extent, queue_for_path, radius_and_center, remove_goal, update_goal,
};
use crate::physics::is_doing_ground_movement;
use crate::player::{PlayerType, Relationship};
use crate::update::{UpdateRef, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use std::io;

/// `OBJECT_STATUS_IMMOBILE`, `OBJECT_STATUS_PARACHUTING` and
/// `OBJECT_STATUS_RIDER8`.
const OBJECT_STATUS_IMMOBILE: u128 = 1 << 42;
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
const OBJECT_STATUS_RIDER8: u128 = 1 << 37;

/// `OBJECT_STATUS_IS_USING_ABILITY`.
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;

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
        path_goal_position: [0.0; 3],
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
/// fails, which is not ported; with one, the state stops waiting, keeps
/// the goal the path is for, claims the path's end (or, not adjusting
/// its destination, gives up its claim), and gives up its one more
/// repath unless the path is only the closest. Following the path is
/// not ported.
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
    let (waiting, retry_path) = {
        let ai = ai(list, object, module);
        (ai.waiting_for_path, ai.retry_path)
    };
    let last = ai(list, object, module)
        .path
        .as_ref()
        .map(|p| p.nodes[p.last().expect("a node")].position);
    let AiStateId::MoveTo(state) = &mut machine(list, object, module).state else {
        unreachable!("the move-to state");
    };
    if state.waiting_for_path {
        state.path_timestamp = now;
        if waiting {
            return Ok(UPDATE_SLEEP_NONE);
        }
        let Some(last) = last else {
            return Err(unsupported("a move that found no path is not ported"));
        };
        state.waiting_for_path = false;
        state.path_goal_position = state.goal_position;
        let adjusts = state.adjusts_destination;
        if adjusts {
            update_goal(list, ctx, object, last)?;
        } else {
            remove_goal(list, ctx, object)?;
        }
        if !retry_path {
            let AiStateId::MoveTo(state) = &mut machine(list, object, module).state else {
                unreachable!("the move-to state");
            };
            state.try_one_more_repath = false;
        }
    }
    Err(unsupported("following a path is not ported"))
}

/// `AIUpdateInterface::doPathfind`, as the pathfinder's queue reaches
/// the unit: a unit still waiting computes its path to the destination
/// it asked for (no safe, approach or attack path is ever asked for),
/// claims the path's end if that is its final goal and it moves on the
/// ground, waits again if it is to queue later, and otherwise wakes.
pub(crate) fn do_pathfind(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if !ai(list, object, module).waiting_for_path {
        return Ok(());
    }
    ai_mut(list, object, module).waiting_for_path = false;
    let destination = ai(list, object, module).requested_destination;
    compute_path(list, ctx, object, module, destination)?;
    let state = ai(list, object, module);
    if state.is_final_goal && is_doing_ground_movement(list, ctx, object, state)? {
        if let Some(path) = &state.path {
            let last = path.nodes[path.last().expect("a node")].position;
            update_goal(list, ctx, object, last)?;
        }
    }
    let state = ai_mut(list, object, module);
    if state.queue_for_path_frame > ctx.frame {
        state.waiting_for_path = true;
    }
    if !state.waiting_for_path {
        wake_up_now(list, ctx, object, module);
    }
    Ok(())
}

/// `AIUpdateInterface::computePath` on the ground: the old path goes
/// (unless the unit is blocked and stuck, whose path would be patched,
/// which is not ported), and the pathfinder finds a path to a
/// destination the unit can stand on. An ultra-accurate locomotor ends
/// the path exactly at the destination. The locomotor heads along the
/// path, and allies blocking it are moved out of the way. A unit that
/// flies, or one off the map going off it, or one going part of the way
/// in a clear line, would take a straight path; a unit with no path
/// would take the closest one; neither is ported.
fn compute_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> io::Result<()> {
    if !ai(list, object, module).is_blocked_and_stuck {
        ai_mut(list, object, module).path = None;
    }
    let state = ai(list, object, module);
    let surfaces = state.locomotor_set.valid_surfaces;
    if surfaces & surface("AIR") != 0 && !is_doing_ground_movement(list, ctx, object, state)? {
        return Err(unsupported("a flying unit's quick path is not ported"));
    }
    ai_mut(list, object, module).retry_path = false;
    let hi = maximum_pathfind_extent(ctx);
    let inside = |p: [f32; 3]| 0.0 < p[0] && p[0] < hi[0] && 0.0 < p[1] && p[1] < hi[1];
    let pos = list.objects[object].position;
    if !inside(destination) && !inside(pos) {
        return Err(unsupported(
            "the quick path of a unit off the map is not ported",
        ));
    }
    let state = ai(list, object, module);
    if !state.is_final_goal
        && is_line_passable(list, ctx, object, surfaces, pos, destination, false, true)?
    {
        return Err(unsupported(
            "a unit's quick path in a clear line is not ported",
        ));
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let crusher = thing.crusher_level > 0;
    let mut new_path = None;
    if valid_movement_position(list, crusher, surfaces, destination) {
        if ai(list, object, module).is_blocked_and_stuck {
            return Err(unsupported("patching a blocked unit's path is not ported"));
        }
        let downhill = ai(list, object, module).locomotor_set.downhill_only;
        new_path = find_path(list, ctx, object, surfaces, downhill, pos, destination)?;
    }
    if new_path.is_none() && ai(list, object, module).path.is_none() {
        return Err(unsupported("finding a unit's closest path is not ported"));
    }
    if let Some(mut path) = new_path {
        let state = ai(list, object, module);
        let ultra_accurate = state
            .current_locomotor
            .is_some_and(|c| state.locomotor_set.locomotors[c].flags & ULTRA_ACCURATE != 0);
        if ultra_accurate {
            path.update_last_node(destination);
        }
        let no_collide = is_kind_of(thing, "NO_COLLIDE");
        let state = ai_mut(list, object, module);
        state.path = Some(path);
        state.locomotor_goal = LocomotorGoalType::PositionOnPath;
        if !no_collide {
            move_allies(list, ctx, object, module)?;
        }
    }
    // A stuck unit keeping its old path, with no new one, was turned away
    // above.
    let state = ai_mut(list, object, module);
    state.path_timestamp = ctx.frame;
    state.blocked_frames = 0;
    state.is_blocked_and_stuck = false;
    Ok(())
}

/// `Pathfinder::moveAllies`: only for a path blocked by allies (or any
/// dozer's or harvester's), the allies standing on the cells around its
/// nodes, from the end back to before the first, would be asked to move
/// out of the way, which is not ported: not infantry by infantry, nor
/// vehicles by infantry unless the path is blocked, nor allies moving,
/// attacking, busy or using an ability.
fn move_allies(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let path: &Path = ai(list, object, module).path.as_ref().expect("a path");
    if !is_kind_of(thing, "DOZER") && !is_kind_of(thing, "HARVESTER") && !path.blocked_by_ally {
        return Ok(());
    }
    let (radius, center) = radius_and_center(&o.geometry);
    let above = radius + i32::from(center);
    let infantry = is_kind_of(thing, "INFANTRY");
    let mut node = path.last();
    while let Some(n) = node {
        if Some(n) == path.first() {
            break;
        }
        let (cell, _) = world_to_cell(list, path.nodes[n].position);
        for i in cell[0] - radius..cell[0] + above {
            for j in cell[1] - radius..cell[1] + above {
                let Some(c) = list.pathfinder.cell(i, j) else {
                    continue;
                };
                let pos_unit = c.info.map_or(INVALID_ID, |info| info.pos_unit);
                if pos_unit == INVALID_ID || pos_unit == o.id {
                    continue;
                }
                let Some(other) = list.find(pos_unit) else {
                    continue;
                };
                if relationship(list, ctx, object, other) != Relationship::Allies {
                    continue;
                }
                let them = &ctx.things.templates[list.objects[other].template];
                if infantry && is_kind_of(them, "INFANTRY") {
                    continue;
                }
                if infantry && !path.blocked_by_ally {
                    continue;
                }
                let Some(their_module) = ai_module(list, other) else {
                    continue;
                };
                let theirs = ai(list, other, their_module);
                // No attacking or busy state is ported.
                if theirs.is_moving()
                    || list.objects[other].status & OBJECT_STATUS_IS_USING_ABILITY != 0
                {
                    continue;
                }
                return Err(unsupported(
                    "moving an ally out of a path's way is not ported",
                ));
            }
        }
        node = path.nodes[n].prev;
    }
    Ok(())
}
