// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIInternalMoveToState`, the move every move state runs inside: its
//! `onEnter` (destination, path, sound, moving condition) and `update`
//! (arrival, repathing) (AIStates.cpp).

use super::*;

/// An `AIInternalMoveToState` heading for `goal`, as its `onEnter` starts.
pub(in crate::ai) fn new_move_to(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    goal: [f32; 3],
    adjusts_destination: bool,
) -> MoveToState {
    MoveToState {
        goal_position: goal,
        path_goal_position: [0.0; 3],
        blocked_repath_timestamp: 0,
        adjusts_destination,
        waiting_for_path: ai(list, object, module).waiting_for_path,
        try_one_more_repath: true,
        path_timestamp: 0,
    }
}

/// `AIInternalMoveToState::onEnter`: an immobile object fails to the idle
/// state; otherwise the current locomotor starts its move (the donut
/// timer) and, if ultra-accurate, keeps the destination as it is; the AI
/// starts moving. A destination it may adjust (not while parachuting or
/// for `RIDER8`) moves to the nearest place the unit can claim and reach,
/// or snaps to the nearest goal, and is claimed. The path is requested;
/// the state stops at the path's end and goes as fast as possible. A unit
/// already under motive force takes the moving (or, on a cliff, climbing)
/// model condition at once.
pub(in crate::ai) fn internal_on_enter(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: &mut MoveToState,
) -> io::Result<()> {
    if list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0 {
        // `AIInternalMoveToState::onEnter` returns `STATE_FAILURE`. The
        // states whose `onEnter` is here (`AIMoveToState`,
        // `AIFollowPathState`, `AIAttackMoveToState` and `AIEnterState`)
        // check this first ([`move_on_enter_fails`]) and enter their
        // failure state, `AI_IDLE`; so does `AI_MOVE_OUT_OF_THE_WAY`.
        // The other states built on this one (a jet's landing, a
        // docking or evacuation leg, a guard's return, a wander) live in
        // other modules and still stop by name, because their callers
        // must choose the failure state themselves.
        return Err(unsupported("an immobile unit's failed move is not ported"));
    }
    let adjusts = internal_on_enter_before_path(list, ctx, object, module, state)?;
    // computePath.
    state.waiting_for_path = true;
    request_path(list, ctx, object, module, state.goal_position, adjusts)?;
    starting_move(ai_mut(list, object, module));
    internal_on_enter_after_path(list, ctx, object, module);
    Ok(())
}

/// Whether `AIInternalMoveToState::onEnter` would fail: the object is
/// `OBJECT_STATUS_IMMOBILE`.
pub(super) fn move_on_enter_fails(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0
}

/// `AIInternalMoveToState::getAdjustsDestination`: a parachuting unit,
/// or one whose AI may not adjust its destination
/// (`isAllowedToAdjustDestination`), never adjusts; otherwise the
/// state's own flag, `adjusts`, says. Every check of the flag goes
/// through this, so a parachute that drifts to its landing spot neither
/// claims the cells at its path's end nor pops to a goal at the end of
/// its move.
pub(in crate::ai) fn get_adjusts_destination(
    list: &ObjectList,
    object: usize,
    module: usize,
    adjusts: bool,
) -> bool {
    if list.objects[object].status & OBJECT_STATUS_PARACHUTING != 0 {
        return false;
    }
    if !is_allowed_to_adjust_destination(ai(list, object, module)) {
        return false;
    }
    adjusts
}

/// `isAllowedToAdjustDestination`: always, except for a Chinook that has
/// landed or whose current locomotor allows invalid positions
/// (`ChinookAIUpdate`'s override).
pub(super) fn is_allowed_to_adjust_destination(state: &crate::module::AiState) -> bool {
    match state.chinook {
        None => true,
        Some(crate::module::ChinookFlightStatus::Landed) => false,
        Some(_) => state.current_locomotor.is_none_or(|current| {
            state.locomotor_set.locomotors[current].flags & ALLOW_INVALID_POSITION == 0
        }),
    }
}

/// [`internal_on_enter`] up to `computePath`: whether the destination may
/// be adjusted.
pub(in crate::ai) fn internal_on_enter_before_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: &mut MoveToState,
) -> io::Result<bool> {
    let now = ctx.frame;
    let o = &list.objects[object];
    let (status, ai_state) = (o.status, ai_mut(list, object, module));
    if let Some(current) = ai_state.current_locomotor {
        let locomotor = &mut ai_state.locomotor_set.locomotors[current];
        locomotor.donut_timer = now + DONUT_TIME_DELAY_FRAMES;
        if locomotor.flags & ULTRA_ACCURATE != 0 {
            state.adjusts_destination = false;
        }
    }
    starting_move(ai_mut(list, object, module));
    set_moving_condition_on_enter(list, ctx, object);
    let adjusts = get_adjusts_destination(list, object, module, state.adjusts_destination);
    if adjusts && status & OBJECT_STATUS_RIDER8 == 0 {
        if !adjust_destination(list, ctx, object, &mut state.goal_position)? {
            snap_closest_goal_position(list, ctx, object, &mut state.goal_position)?;
        }
        let layer = layer_for_destination(list, ctx, state.goal_position)?;
        update_goal(list, ctx, object, state.goal_position, layer)?;
    }
    Ok(adjusts)
}

/// [`internal_on_enter`] after `computePath`, ending with
/// `startMoveSound`.
pub(in crate::ai) fn internal_on_enter_after_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let ai_state = ai_mut(list, object, module);
    ai_state.path_extra_distance = 0.0;
    ai_state.desired_speed = FAST_AS_POSSIBLE;
    start_move_sound(list, ctx, object);
}

/// `AIInternalMoveToState::startMoveSound`: a body worse than damaged
/// plays `SoundMoveStartDamaged`, otherwise `SoundMoveStart`, following
/// the object. The looping fallbacks (`SoundMoveLoop`,
/// `SoundMoveLoopDamaged`), which the state stops again on exit, are
/// not played yet.
pub(super) fn start_move_sound(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let field = if crate::body::damage_state(list, object) > crate::body::BODY_DAMAGED {
        "SoundMoveStartDamaged"
    } else {
        "SoundMoveStart"
    };
    let id = list.objects[object].id;
    let thing = &ctx.things.templates[list.objects[object].template];
    list.fx_events.object_sound(thing, field, id);
}

/// The cell under the object (`getCell` of its layer at its position).
pub(super) fn cell_under(
    list: &ObjectList,
    object: usize,
) -> Option<crate::pathfind::PathfindCell> {
    let o = &list.objects[object];
    let x =
        crate::partition::real_to_int(o.position[0] * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    let y =
        crate::partition::real_to_int(o.position[1] * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    list.pathfinder.cell_on(o.layer, x, y).copied()
}

/// `AIInternalMoveToState::onEnter` (`ea-AIStates.cpp:1638-1658`): a unit
/// already under motive force goes straight to its moving animation, or
/// climbing on a cliff cell, so a redirected unit does not pop into idle
/// for a frame; a dozer that is also a harvester (the worker) moves.
pub(super) fn set_moving_condition_on_enter(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) {
    let motive = crate::physics::physics(list, ctx, object)
        .is_some_and(|p| p.motive_force_expires > ctx.frame);
    let flag = if motive {
        // Retail takes CLIMBING when there is no cell, too.
        let open = cell_under(list, object).is_some_and(|c| c.kind != CellType::Cliff);
        Some(if open { "MOVING" } else { "CLIMBING" })
    } else {
        let thing = &ctx.things.templates[list.objects[object].template];
        (kind_of!(thing, "DOZER") && kind_of!(thing, "HARVESTER")).then_some("MOVING")
    };
    if let Some(flag) = flag {
        list.objects[object].module_conditions |= crate::art::condition_bit(flag);
    }
}

/// `AIInternalMoveToState::update` (`ea-AIStates.cpp:1830-1866`): climbing
/// or rappelling (moving backwards) on an unpinched cliff cell; a unit
/// blocked for over a quarter second is not moving; otherwise it moves.
pub(super) fn update_moving_conditions(list: &mut ObjectList, object: usize, module: usize) {
    let (climbing, rappelling, moving) = (
        crate::art::condition_bit("CLIMBING"),
        crate::art::condition_bit("RAPPELLING"),
        crate::art::condition_bit("MOVING"),
    );
    let mut set = moving;
    if cell_under(list, object).is_some_and(|c| c.kind == CellType::Cliff && !c.pinched) {
        let state = ai(list, object, module);
        let backwards = state
            .current_locomotor
            .is_some_and(|i| state.locomotor_set.locomotors[i].flags & MOVING_BACKWARDS != 0);
        let conditions = &mut list.objects[object].module_conditions;
        if backwards {
            set = rappelling;
            *conditions &= !climbing;
        } else {
            set = climbing;
            *conditions &= !rappelling;
        }
    }
    let blocked = ai(list, object, module).blocked_frames > LOGICFRAMES_PER_SECOND / 4;
    let conditions = &mut list.objects[object].module_conditions;
    if blocked {
        *conditions &= !moving;
    } else {
        if set == moving {
            *conditions &= !(climbing | rappelling);
        }
        *conditions |= moving | set;
    }
}

/// `AIUpdateInterface::friend_startingMove`.
pub(in crate::ai) fn starting_move(ai: &mut crate::module::AiState) {
    ai.movement_complete = false;
    ai.is_moving = true;
    ai.blocked_frames = 0;
    ai.is_blocked_and_stuck = false;
}

/// The machine's `AIInternalMoveToState`: of the temporary state if it
/// has one, whose update stands in for the current state's, or of the
/// move-to or follow-path state.
pub(super) fn internal(list: &mut ObjectList, object: usize, module: usize) -> &mut MoveToState {
    let m = machine(list, object, module);
    if let Some(temporary) = m
        .temporary
        .as_mut()
        .filter(|t| !t.busy && (t.is_move_to || t.running))
    {
        return match &mut temporary.follow {
            Some(follow) => &mut follow.move_to,
            None => &mut temporary.move_to,
        };
    }
    match &mut m.state {
        AiStateId::MoveTo(state)
        | AiStateId::ReturningForLanding(state)
        | AiStateId::ReturnToDeadAirfield(state) => state,
        AiStateId::JetFlight(state) => &mut state.follow.move_to,
        AiStateId::Taxi(state) => &mut state.move_to,
        AiStateId::FollowPath(state) => &mut state.move_to,
        AiStateId::FollowWaypointPath(state) => match &mut state.attack {
            Some(attack) => match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            },
            None => &mut state.move_to,
        },
        AiStateId::MoveAndEvacuate(state) => &mut state.move_to,
        AiStateId::ChinookMoveToBuilding(state) => &mut state.move_to,
        AiStateId::MoveAndDelete(state) => &mut state.move_to,
        AiStateId::Wander(state) => &mut state.move_to,
        AiStateId::WanderInPlace(state) => &mut state.move_to,
        AiStateId::MoveAwayFromRepulsors(state) => &mut state.move_to,
        AiStateId::MoveAndTighten(state) => &mut state.move_to,
        AiStateId::FollowWaypointExact(state) => &mut state.move_to,
        AiStateId::AttackMoveTo(state) => match &mut state.attack {
            Some(attack) => match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            },
            None => &mut state.move_to,
        },
        AiStateId::Enter(state) => &mut state.move_to,
        AiStateId::Dock(state) => &mut state.move_to,
        AiStateId::Hunt(state) => {
            let attack = state.attack.as_mut().expect("an attack");
            match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            }
        }
        AiStateId::Guard(state) => match &mut state.attack {
            Some(attack) => match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            },
            None => &mut state.move_to,
        },
        AiStateId::Attack(state) => match state.stage {
            AttackStage::Pursue => &mut state.pursue_move,
            _ => &mut state.approach_move,
        },
        _ => unreachable!("a move state"),
    }
}

/// `StateReturnType`, of those the internal move returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ai) enum MoveStatus {
    Continue,
    Arrived,
    Failed,
}

/// [`internal_move_status`] for states that go on alike whether the move
/// arrived or failed (these states' failure and success both go to idle or
/// their next step): whether it has ended.
pub(super) fn update_internal_move_to(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    Ok(internal_move_status(list, ctx, object, module)? != MoveStatus::Continue)
}

/// `AIInternalMoveToState::update`: see [`update_move_to`]. The temporary
/// skirmish team group is in `AIFollowWaypointPathState::update`, not this
/// base state; see [`update_follow_waypoint_path`].
pub(in crate::ai) fn internal_move_status(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<MoveStatus> {
    let now = ctx.frame;
    let (waiting, retry_path) = {
        let ai = ai(list, object, module);
        (ai.waiting_for_path, ai.retry_path)
    };
    let last = ai(list, object, module).path.as_ref().map(|p| {
        let node = &p.nodes[p.last().expect("a node")];
        (node.position, node.layer)
    });
    let taxiing = matches!(machine(list, object, module).state, AiStateId::Taxi(_));
    let temporary = machine(list, object, module)
        .temporary
        .as_ref()
        .filter(|t| !t.busy && (t.is_move_to || t.running));
    // A temporary exit-production path is an `AIFollowPathState`, whose
    // `computePath` is the internal move's own.
    let out_of_the_way = temporary.is_some_and(|t| !t.is_move_to && t.follow.is_none()) || taxiing;
    let temporary = temporary.is_some();
    let attacking = match &machine(list, object, module).state {
        AiStateId::Attack(_) => true,
        AiStateId::AttackMoveTo(state) => state.attack.is_some(),
        AiStateId::Hunt(_) => true,
        AiStateId::Guard(state) => state.attack.is_some(),
        AiStateId::FollowWaypointPath(state) => state.attack.is_some(),
        _ => false,
    };
    let state = internal(list, object, module);
    if state.waiting_for_path {
        state.path_timestamp = now;
        if waiting {
            return Ok(MoveStatus::Continue);
        }
        let Some((last, last_layer)) = last else {
            if out_of_the_way {
                return Ok(MoveStatus::Arrived);
            }
            return Ok(MoveStatus::Failed);
        };
        state.waiting_for_path = false;
        state.path_goal_position = state.goal_position;
        let adjusts = state.adjusts_destination;
        if get_adjusts_destination(list, object, module, adjusts) {
            update_goal(list, ctx, object, last, last_layer)?;
        } else {
            remove_goal(list, ctx, object)?;
        }
        if !retry_path {
            let state = internal(list, object, module);
            state.try_one_more_repath = false;
        }
    }
    let now = ctx.frame;
    let state = ai(list, object, module);
    let has_path = state.path.is_some();
    let mut force_recompute = !has_path;
    if state.is_blocked_and_stuck || state.blocked_frames > 2 * LOGICFRAMES_PER_SECOND {
        force_recompute = true;
        let state = internal(list, object, module);
        state.blocked_repath_timestamp = now;
    }
    update_moving_conditions(list, object, module);
    let thing = &ctx.things.templates[list.objects[object].template];
    if can_compute_quick_path(list, ctx, object, module)? && kind_of!(thing, "PROJECTILE") {
        // Paths are cheap to compute, so do not delay recomputing them.
        internal(list, object, module).path_timestamp = 0;
        force_recompute = true;
    }
    if has_path {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionOnPath;
    }
    let pos = list.objects[object].position;
    let state = internal(list, object, module);
    if (force_recompute || now.wrapping_sub(state.path_timestamp) > MIN_REPATH_TIME)
        && (force_recompute
            || !is_same_position(pos, state.path_goal_position, state.goal_position))
    {
        if attacking && !temporary {
            if !crate::ai::chase::compute_path_of_current_stage(list, ctx, object, module)? {
                return Ok(MoveStatus::Failed);
            }
            if ai(list, object, module).path.is_none() {
                return Ok(MoveStatus::Continue);
            }
            ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionOnPath;
            return arrival(list, ctx, object, module, pos);
        }
        // AIMoveAwayFromRepulsorsState::computePath: its one path was asked
        // for as it began. After that, it stops moving.
        let moving_away = (!temporary)
            .then(|| match &mut machine(list, object, module).state {
                AiStateId::MoveAwayFromRepulsors(away) => {
                    let ok = away.ok_to_repath_times > 0;
                    if ok {
                        away.ok_to_repath_times -= 1;
                    }
                    Some(ok)
                }
                _ => None,
            })
            .flatten();
        if moving_away == Some(false) {
            return Ok(MoveStatus::Failed);
        }
        // AIMoveAndTightenState::computePath: the approach path stays; a
        // stuck unit asks once for an ordinary path to its goal, and fails
        // when stuck again.
        let stuck = ai(list, object, module).is_blocked_and_stuck;
        let tightening = (!temporary)
            .then(|| match &mut machine(list, object, module).state {
                AiStateId::MoveAndTighten(tighten) => {
                    if !stuck {
                        return Some(true);
                    }
                    let ok = tighten.ok_to_repath_times > 0;
                    if ok {
                        tighten.ok_to_repath_times -= 1;
                    }
                    Some(ok)
                }
                _ => None,
            })
            .flatten();
        if tightening == Some(false) {
            return Ok(MoveStatus::Failed);
        }
        let state = internal(list, object, module);
        if moving_away.is_some() {
            // No request: what it asked for is on its way or here.
        } else if tightening.is_some() {
            if stuck {
                state.waiting_for_path = true;
                let goal = state.goal_position;
                request_path(list, ctx, object, module, goal, true)?;
            }
        } else if out_of_the_way {
            state.waiting_for_path = true;
            // AIMoveOutOfTheWayState::computePath: the path it has stays, a
            // stuck unit pathing through units from now on.
            let ai_state = ai_mut(list, object, module);
            if ai_state.is_blocked_and_stuck {
                ai_state.set_can_path_through_units(true);
            }
        } else {
            // computePath: request the path, then start the move; EA's
            // friendStartingMove clears the blocked frames and the stuck
            // flag here, so the queued search does not patch on the stale
            // flag from the last frame.
            state.waiting_for_path = true;
            let (goal, adjusts) = (state.goal_position, state.adjusts_destination);
            let adjusts = get_adjusts_destination(list, object, module, adjusts);
            request_path(list, ctx, object, module, goal, adjusts)?;
            starting_move(ai_mut(list, object, module));
        }
        let ai_state = ai_mut(list, object, module);
        if ai_state.path.is_none() {
            return Ok(MoveStatus::Continue);
        }
        ai_state.locomotor_goal = LocomotorGoalType::PositionOnPath;
    }
    arrival(list, ctx, object, module, pos)
}

/// The end of `AIInternalMoveToState::update`: has it arrived?
pub(super) fn arrival(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
) -> io::Result<MoveStatus> {
    let adjusts = internal(list, object, module).adjusts_destination;
    let adjusts = get_adjusts_destination(list, object, module, adjusts);
    let dist = locomotor_distance_to_goal(list, ctx, object, module)?;
    let state = ai(list, object, module);
    let Some(current) = state.current_locomotor else {
        return Ok(MoveStatus::Continue);
    };
    if dist < state.locomotor_set.locomotors[current].close_enough_dist {
        if is_doing_ground_movement(list, ctx, object, state)? {
            let path = state.path.as_ref().expect("a path");
            let goal = path.nodes[path.last().expect("a node")].position;
            let delta = [pos[0] - goal[0], pos[1] - goal[1]];
            if (delta[0] * delta[0] + delta[1] * delta[1]).sqrt() > 4.0 * PATHFIND_CELL_SIZE_F {
                return Ok(MoveStatus::Continue);
            }
        }
        if adjusts {
            ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
        }
        return Ok(MoveStatus::Arrived);
    }
    Ok(MoveStatus::Continue)
}
