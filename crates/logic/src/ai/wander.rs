// Based on EA's AIStates.cpp and AIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIWanderState`, `AIPanicState`, `AIWanderInPlaceState` and
//! `AIFollowWaypointPathExactState`: moves that go on from one goal to the
//! next on their own, and `AIMoveAwayFromRepulsorsState`, which a repulsor
//! found while wandering or idle sends a unit into.

use super::moving::{
    calc_extra_path_distance, check_can_follow, clear_for_command, compute_waypoint_goal,
    end_follow_waypoint_path, ending_move, enter_idle, exit_follow_waypoint_path,
    get_adjusts_destination, internal_move_status, internal_on_enter, internal_on_enter_after_path,
    internal_on_enter_before_path, machine, new_move_to, request_path, request_safe_path,
    wake_up_now, waypoints, MoveStatus,
};
use super::{ai, ai_mut, closest_repulsor, template};
use crate::locomotor::ALLOW_INVALID_POSITION;
use crate::module::{
    AiCommand, AiStateId, CommandSource, FollowExactState, MoveAwayFromRepulsorsState,
    WanderInPlaceState, WanderState, FAST_AS_POSSIBLE,
};
use crate::object::{NewObjectContext, ObjectList, LAYER_GROUND};
use crate::pathfind::destination::snap_position;
use crate::pathfind::path::Path;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use std::io;

/// `WAYPOINT_PATH_LIMIT`.
const WAYPOINT_PATH_LIMIT: usize = 1024;

/// The offset a locomotor with a wander width wants: some cells either way.
fn wander_offset(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    old: [f32; 2],
) -> [f32; 2] {
    let state = ai(list, object, module);
    let Some(current) = state.current_locomotor else {
        return old;
    };
    let factor = template(ctx, &state.locomotor_set.locomotors[current]).wander_width_factor;
    if factor <= 0.0 {
        return old;
    }
    let delta = ((factor + 0.5).floor() as i32).max(1);
    let x = ctx.random.inclusive_i32(-delta, delta) as f32 * PATHFIND_CELL_SIZE_F;
    let y = ctx.random.inclusive_i32(-delta, delta) as f32 * PATHFIND_CELL_SIZE_F;
    [x, y]
}

/// `m_timer` and `findClosestRepulsor`: a unit that can be repulsed looks
/// every so often. Whether it found one, and fails its state.
fn look_for_repulsor(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    timer: &mut i32,
    wait_frames: i32,
) -> io::Result<bool> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if !kind_of!(thing, "CAN_BE_REPULSED") {
        return Ok(false);
    }
    *timer -= 1;
    if *timer < 0 {
        *timer = wait_frames;
        let range = list.objects[object].vision_range;
        return Ok(closest_repulsor(list, ctx, object, range)?.is_some());
    }
    Ok(false)
}

/// `AIMoveAwayFromRepulsorsState::onEnter`: panicking, on the safe path it
/// asks for, its goal becoming that path's end. With no repulsor left, the
/// state fails to wandering in place, as it does at the end of the path.
pub(super) fn enter_move_away_from_repulsors(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let range = list.objects[object].vision_range;
    let Some(enemy) = closest_repulsor(list, ctx, object, range)? else {
        return enter_wander_in_place(list, ctx, object, module);
    };
    crate::spawn::choose_locomotor_set(
        list,
        ctx,
        object,
        module,
        crate::module::LOCOMOTORSET_PANIC,
    );
    crate::pathfind::remove_goal(list, ctx, object)?;
    let enemy = list.objects[enemy].id;
    request_safe_path(list, ctx, object, module, enemy);
    let position = list.objects[object].position;
    let mut move_to = new_move_to(list, object, module, position, false);
    internal_on_enter_before_path(list, ctx, object, module, &mut move_to)?;
    internal_on_enter_after_path(list, ctx, object, module);
    let m = machine(list, object, module);
    m.sleep_till = 0;
    // computePath, as the move began, took the one repath allowed.
    m.state = AiStateId::MoveAwayFromRepulsors(Box::new(MoveAwayFromRepulsorsState {
        move_to,
        ok_to_repath_times: 0,
        check_for_path: true,
    }));
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIMoveAwayFromRepulsorsState::update`; however its move ends, the unit
/// wanders in place.
pub(super) fn update_move_away_from_repulsors(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = ai(list, object, module);
    let last = (!state.waiting_for_path)
        .then(|| {
            state
                .path
                .as_ref()
                .map(|path| path.nodes[path.last().expect("a node")].position)
        })
        .flatten();
    let AiStateId::MoveAwayFromRepulsors(away) = &mut machine(list, object, module).state else {
        unreachable!("a move away from repulsors");
    };
    if away.check_for_path {
        if let Some(last) = last {
            away.move_to.goal_position = last;
            away.move_to.adjusts_destination = false;
            away.check_for_path = false;
        }
    }
    if internal_move_status(list, ctx, object, module)? != MoveStatus::Continue {
        ending_move(ai_mut(list, object, module));
        enter_wander_in_place(list, ctx, object, module)?;
    }
    Ok(())
}

/// `aiWander` or `aiPanic`, through `aiDoCommand`, then `privateWander` or
/// `privatePanic` and the state's `onEnter`.
pub fn ai_wander(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    panic: bool,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::Wander { waypoint, panic };
    if !check_can_follow(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    let group_offset = wander_offset(list, ctx, object, module, [0.0; 2]);
    let id = list.objects[object].id;
    let (goal, adjusts, _) =
        compute_waypoint_goal(list, ctx, object, module, waypoint, group_offset)?;
    let mut move_to = new_move_to(list, object, module, goal, adjusts);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    ai_mut(list, object, module).path_extra_distance = calc_extra_path_distance(ctx, waypoint);
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::Wander(Box::new(WanderState {
        move_to,
        current_waypoint: waypoint,
        prior_waypoint: None,
        group_offset,
        timer: 0,
        wait_frames: 10 + (id & 0x7) as i32,
        panic,
    }));
    wake_up_now(list, ctx, object, module);
    Ok(())
}

fn wander(list: &mut ObjectList, object: usize, module: usize) -> &mut WanderState {
    match &mut machine(list, object, module).state {
        AiStateId::Wander(state) => state,
        _ => unreachable!("a wander state"),
    }
}

/// `AIFollowWaypointPathState::getNextWaypoint` with EA's compiled
/// `ALLOW_BACKTRACK`: a link chosen uniformly from all of them, including
/// the one just used. The machine's goal is left at the waypoint just
/// reached, as `setGoalPosition` sets it before returning the next.
pub(super) fn next_waypoint_allow_backtrack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
) -> Option<usize> {
    machine(list, object, module).goal_position = waypoints(ctx)[current].location;
    let links = &waypoints(ctx)[current].links;
    if links.is_empty() {
        return None;
    }
    let which = ctx.random.inclusive_i32(0, links.len() as i32 - 1);
    Some(links[which as usize])
}

/// `AIWanderState::update` and `AIPanicState::update`: a move that ends goes
/// on to a next waypoint with a new offset (a panic only if it arrived), and
/// the state ends only at the end of the path.
pub(super) fn update_wander(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let status = internal_move_status(list, ctx, object, module)?;
    let state = wander(list, object, module);
    let (mut timer, wait_frames) = (state.timer, state.wait_frames);
    let repulsed = look_for_repulsor(list, ctx, object, &mut timer, wait_frames)?;
    let state = wander(list, object, module);
    state.timer = timer;
    if repulsed {
        end_follow_waypoint_path(list, object, module);
        return enter_move_away_from_repulsors(list, ctx, object, module);
    }
    let state = wander(list, object, module);
    let done = if state.panic {
        status == MoveStatus::Arrived
    } else {
        status != MoveStatus::Continue
    };
    if !done {
        return Ok(());
    }
    let current = state.current_waypoint;
    let Some(next) = next_waypoint_allow_backtrack(list, ctx, object, module, current) else {
        ai_mut(list, object, module).completed_waypoint = Some(current);
        exit_follow_waypoint_path(list, ctx, object, module);
        return Ok(());
    };
    let old = wander(list, object, module).group_offset;
    let group_offset = wander_offset(list, ctx, object, module, old);
    let (goal, adjusts, _) = compute_waypoint_goal(list, ctx, object, module, next, group_offset)?;
    let state = wander(list, object, module);
    state.prior_waypoint = Some(current);
    state.current_waypoint = next;
    state.group_offset = group_offset;
    state.move_to.goal_position = goal;
    state.move_to.adjusts_destination = adjusts;
    state.move_to.waiting_for_path = true;
    let adjusts = get_adjusts_destination(list, object, module, adjusts);
    // `AIInternalMoveToState::computePath`: the request, then
    // `friend_startingMove`, so a move a temporary state's exit just ended
    // is no longer complete and the unit keeps its path until the new one.
    request_path(list, ctx, object, module, goal, adjusts)?;
    super::moving::starting_move(ai_mut(list, object, module));
    Ok(())
}

/// `aiWanderInPlace`, through `aiDoCommand`, then `privateWanderInPlace` and
/// the state's `onEnter`.
pub fn ai_wander_in_place(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    if !check_can_follow(list, ctx, object, module, AiCommand::WanderInPlace, source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    enter_wander_in_place(list, ctx, object, module)
}

/// `AIWanderInPlaceState::onEnter`.
fn enter_wander_in_place(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let origin = list.objects[object].position;
    crate::spawn::choose_locomotor_set(
        list,
        ctx,
        object,
        module,
        crate::module::LOCOMOTORSET_WANDER,
    );
    let goal = in_place_goal(list, ctx, object, module, origin);
    let id = list.objects[object].id;
    let mut move_to = new_move_to(list, object, module, goal, true);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::WanderInPlace(Box::new(WanderInPlaceState {
        move_to,
        origin,
        timer: 0,
        wait_frames: 10 + (id & 0x7) as i32,
    }));
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// A random goal some cells around the origin, as far as the locomotor's
/// wander radius, or three cells without a locomotor.
fn in_place_goal(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    origin: [f32; 3],
) -> [f32; 3] {
    let state = ai(list, object, module);
    let delta = state.current_locomotor.map_or(3, |current| {
        let radius =
            template(ctx, &state.locomotor_set.locomotors[current]).wander_about_point_radius;
        (radius / PATHFIND_CELL_SIZE_F + 0.5).floor() as i32
    });
    let x = ctx.random.inclusive_i32(-delta, delta) as f32 * PATHFIND_CELL_SIZE_F;
    let y = ctx.random.inclusive_i32(-delta, delta) as f32 * PATHFIND_CELL_SIZE_F;
    [origin[0] + x, origin[1] + y, origin[2]]
}

/// `AIWanderInPlaceState::update`: a move that ends is followed by another,
/// and the state never ends by itself.
pub(super) fn update_wander_in_place(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let status = internal_move_status(list, ctx, object, module)?;
    let AiStateId::WanderInPlace(state) = &mut machine(list, object, module).state else {
        unreachable!("a wander in place state");
    };
    let (mut timer, wait_frames, origin) = (state.timer, state.wait_frames, state.origin);
    let repulsed = look_for_repulsor(list, ctx, object, &mut timer, wait_frames)?;
    let AiStateId::WanderInPlace(state) = &mut machine(list, object, module).state else {
        unreachable!("a wander in place state");
    };
    state.timer = timer;
    if repulsed {
        ending_move(ai_mut(list, object, module));
        return enter_move_away_from_repulsors(list, ctx, object, module);
    }
    if status == MoveStatus::Continue {
        return Ok(());
    }
    let goal = in_place_goal(list, ctx, object, module, origin);
    let mut move_to = new_move_to(list, object, module, goal, true);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let AiStateId::WanderInPlace(state) = &mut machine(list, object, module).state else {
        unreachable!("a wander in place state");
    };
    state.move_to = move_to;
    Ok(())
}

/// `aiFollowWaypointPathExact` and its `AsTeam`, through `aiDoCommand`, then
/// the private call and `AIFollowWaypointPathExactState::onEnter`: as a team,
/// at the group's speed, each at its offset from the center. The unit may
/// path through others, and leave the map.
pub fn ai_follow_waypoint_path_exact(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    as_team: bool,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::FollowWaypointPathExact { waypoint, as_team };
    if !check_can_follow(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    let location = waypoints(ctx)[waypoint].location;
    machine(list, object, module).goal_position = location;
    let mut speed = FAST_AS_POSSIBLE;
    let mut offset = [0.0; 2];
    if as_team {
        let team = list.objects[object].team;
        // `AIFollowWaypointPathExactState::onEnter` reads `ai->getGroup()`
        // (`reference/.../AIStates.cpp:4300-4312`); no group leaves
        // FAST_AS_POSSIBLE and a zero offset. The no-group fallback keeps
        // direct callers' existing team-wide behaviour.
        let members = match list.ai_group_of_object(object) {
            Some(group) => {
                speed = list.recompute_ai_group_speed(ctx, group).unwrap_or(speed);
                list.ai_group_members(group)
            }
            None => super::group::team_group(list, ctx, team),
        };
        let center = super::group::group_center(list, &members);
        let position = list.objects[object].position;
        offset = [position[0] - center[0], position[1] - center[1]];
    }
    ai_mut(list, object, module).set_can_path_through_units(true);
    // The waypoint goes to the machine's goal only. The state's own
    // `AIInternalMoveToState::m_goalPosition` is never set: it keeps the
    // constructor's zero (`AIStateMachine.h:253`), and that is what the
    // exact state's repaths request (`AIStates.cpp:1607`), as when a
    // destroyed object's path is gone.
    let mut move_to = new_move_to(list, object, module, [0.0; 3], false);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    set_path_from_waypoint(list, ctx, object, module, waypoint, offset)?;
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= ALLOW_INVALID_POSITION;
    }
    state.desired_speed = speed;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::FollowWaypointExact(Box::new(FollowExactState {
        move_to,
        last_waypoint: waypoint,
    }));
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::setPathFromWaypoint`: from where the unit is along the
/// first links, the last point snapped to the pathfinder's grid; no search.
fn set_path_from_waypoint(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    offset: [f32; 2],
) -> io::Result<()> {
    let mut path = Path::default();
    path.prepend_node(list.objects[object].position, LAYER_GROUND);
    path.is_optimized = true;
    let ways = waypoints(ctx);
    let mut way = Some(waypoint);
    let mut count = 0;
    while let Some(at) = way {
        let mut position = ways[at].location;
        position[0] += offset[0];
        position[1] += offset[1];
        let next = ways[at].links.first().copied();
        if next.is_none() {
            position = snap_position(list, ctx, object, position)?;
        }
        path.append_at_tail(position, LAYER_GROUND);
        way = next;
        count += 1;
        if count > WAYPOINT_PATH_LIMIT {
            break;
        }
    }
    let state = ai_mut(list, object, module);
    state.path = Some(path);
    state.waiting_for_path = false;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIFollowWaypointPathExactState::update`: the move, which ending ends it.
pub(super) fn update_follow_exact(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    ai_mut(list, object, module).set_can_path_through_units(true);
    if internal_move_status(list, ctx, object, module)? != MoveStatus::Continue {
        exit_follow_exact(list, ctx, object, module);
        enter_idle(list, ctx, object, module);
    }
    Ok(())
}

/// `AIFollowWaypointPathExactState::onExit`.
pub(super) fn exit_follow_exact(
    list: &mut ObjectList,
    _ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let AiStateId::FollowWaypointExact(exact) = &machine(list, object, module).state else {
        unreachable!("an exact path");
    };
    let last = exact.last_waypoint;
    let state = ai_mut(list, object, module);
    ending_move(state);
    state.completed_waypoint = Some(last);
    state.can_path_through_units = false;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !ALLOW_INVALID_POSITION;
    }
}
