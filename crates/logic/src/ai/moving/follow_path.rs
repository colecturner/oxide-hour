// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `aiFollowPath` and `AIFollowPathState`: moving to each point of a list
//! in turn (AIUpdate.cpp, AIStates.cpp).

use super::*;

/// `AIUpdateInterface::aiFollowPath` (or, with `exit_production`,
/// `aiFollowExitProductionPath`), through `aiDoCommand` as
/// [`ai_move_to_position`] is, then `privateFollowPath`: an immobile or
/// disabled object stays; an idle unit's machine is cleared (the idle
/// state has no exit), its goal set to the path's last point, the path
/// kept as the goal path, the command's source kept, the object to
/// ignore as an obstacle taken, and it enters the follow-path state. A
/// busy unit, whose state would exit first, is not ported. A dozer's or
/// worker's default command clears `ACTIVELY_CONSTRUCTING`; a player's
/// cancels the task it is running before going to the base command, then
/// resets its dozer machine.
#[allow(clippy::too_many_arguments)]
pub fn ai_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: Vec<[f32; 3]>,
    ignore: ObjectId,
    source: CommandSource,
    exit_production: bool,
) -> io::Result<()> {
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let command = AiCommand::FollowPath {
        path: path.clone(),
        ignore,
        exit_production,
    };
    if intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    private_follow_path(
        list,
        ctx,
        object,
        module,
        path,
        ignore,
        source,
        exit_production,
    )
}

/// `aiDoCommand`'s `AICMD_FOLLOW_PATH` past the overrides, then
/// `privateFollowPath`; see [`ai_follow_path`].
#[allow(clippy::too_many_arguments)]
pub(super) fn private_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: Vec<[f32; 3]>,
    ignore: ObjectId,
    source: CommandSource,
    exit_production: bool,
) -> io::Result<()> {
    if exit_production && ai(list, object, module).jet.is_some() {
        return crate::ai::jet::follow_exit_production_path(
            list, ctx, object, module, ignore, source,
        );
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let name = thing.behavior_modules[i].name.as_slice();
    let worker = name == b"WorkerAIUpdate";
    let dozer = name == b"DozerAIUpdate";
    if worker || dozer {
        // WorkerAIUpdate::aiDoCommand and DozerAIUpdate::aiDoCommand: any
        // command stops showing it building; the machines exist, and the
        // default command (repair and resume construction have their own
        // arms and never come here) from a player cancels the task it is
        // doing before going to the base's command, then resets its dozer
        // machine. A command not from a player leaves its task.
        list.objects[object].module_conditions &=
            !crate::art::condition_bit("ACTIVELY_CONSTRUCTING");
        if source == CommandSource::Player {
            cancel_current_task(list, ctx, object)?;
        }
    } else if !MOVING_AI_MODULES.contains(&name) && name != b"AssaultTransportAIUpdate" {
        // An assault transport's machine is the plain AIStateMachine.
        return Err(unsupported(&format!(
            "a unit with {} following a path is not ported",
            String::from_utf8_lossy(name)
        )));
    }
    let o = &list.objects[object];
    // Object::isMobile.
    if kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateFollowPath`'s clear, goal position and state are refused
        // while the machine is locked. `AIStateMachine::setGoalPath` does
        // not check the lock, and the source and ignored obstacle are the
        // AI's own, so they still change.
        let m = machine(list, object, module);
        if let Some(&goal) = path.last() {
            m.goal_position = goal;
        }
        m.goal_path = path;
        let state = ai_mut(list, object, module);
        state.last_command_source = source;
        state.ignore_obstacle = ignore;
        return Ok(());
    }
    if !crate::ai::is_idle_now(list, object, module) {
        exit_state_to_clear(list, ctx, object, module)?;
    }
    // AIStateMachine::clear: StateMachine::clear and internalClear, the
    // goal path, and friend_notifyStateMachineChanged.
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    let m = machine(list, object, module);
    if let Some(&goal) = path.last() {
        m.goal_position = goal;
    }
    m.goal_path = path;
    let state = ai_mut(list, object, module);
    state.last_command_source = source;
    state.ignore_obstacle = ignore;
    enter_follow_path(list, ctx, object, module, exit_production)?;
    if (worker || dozer) && source == CommandSource::Player {
        // When a player issues commands, the dozer re-evaluates what it is
        // doing.
        reset_primary_machine(list, ctx, object);
    }
    if worker && is_clearing_mines(list, ctx, object) && ai(list, object, module).number_boxes > 0 {
        // If clearing mines, the worker drops any boxes it was carrying.
        ai_mut(list, object, module).number_boxes = 0;
    }
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::aiFollowPathAppend` through `aiDoCommand` and
/// `privateFollowPathAppend` (`reference/ea-AIUpdate.cpp:2691-2692,
/// 3351-3380`): a mid-path follow gets the point added to its goal path (not
/// when it is already the last one, as `AIStateMachine::addToGoalPath`
/// does); a unit already moving keeps its goal as the path's first point and
/// then follows on to the new one; an idle unit follows to the point alone.
/// The command goes through the `aiDoCommand` overrides as itself, so a jet
/// that keeps it pending joins the point to its movement only when it is done
/// (`JetAIUpdate`'s `m_mostRecentCommand` holds `AICMD_FOLLOW_PATH_APPEND`).
/// `privateFollowPathAppend` calls `privateFollowPath` directly, past the
/// overrides.
pub fn ai_follow_path_append(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    reset_assault_transport_for_command(list, object, module, source);
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::FollowPathAppend(pos),
        source,
    )? {
        return Ok(());
    }
    let effectively_moving =
        ai(list, object, module).is_moving() || ai(list, object, module).waiting_for_path;
    let following = matches!(
        ai(list, object, module)
            .machine
            .as_ref()
            .expect("a machine")
            .state,
        AiStateId::FollowPath(_)
    );
    if following && !machine(list, object, module).goal_path.is_empty() && effectively_moving {
        let path = &mut machine(list, object, module).goal_path;
        if path.last() != Some(&pos) {
            path.push(pos);
        }
        return Ok(());
    }
    let path = if effectively_moving {
        vec![machine(list, object, module).goal_position, pos]
    } else {
        vec![pos]
    };
    private_follow_path(list, ctx, object, module, path, INVALID_ID, source, false)
}

/// `StateMachine::internalSetState` with `AIFollowPathState::onEnter`:
/// the state heads for the goal path's first point (a path with none
/// fails to the idle state). The exit production path lets the unit
/// path through units and keeps its destination as it is. Then
/// [`internal_on_enter`], with the destination adjusted as the state was
/// made to (it is entered once: leaving it is not ported). With a next
/// point, the unit is to go on past this one by the distance to it (and
/// four cells more if another follows), and does not adjust its
/// destination; at the last, it adjusts it as the path's end may be,
/// and a projectile's locomotor becomes precise in height. No unit is in
/// a formation as a game starts.
pub(super) fn enter_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    exit_production: bool,
) -> io::Result<()> {
    machine(list, object, module).sleep_till = 0;
    if list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0 {
        // `AIInternalMoveToState::onEnter` fails; `AI_FOLLOW_PATH`'s
        // failure state is `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    if machine(list, object, module).goal_path.is_empty() {
        // `AIFollowPathState::onEnter` fails on an empty path and the
        // machine goes to its failure state, `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let adjusts = machine(list, object, module).follow_path_adjusts[usize::from(exit_production)];
    let mut state = follow_path_on_enter(list, ctx, object, module, exit_production, adjusts)?;
    let machine = machine(list, object, module);
    state.retry_count = machine.follow_path_retry_count[usize::from(exit_production)];
    machine.follow_path_adjusts[usize::from(exit_production)] = state.move_to.adjusts_destination;
    machine.state = AiStateId::FollowPath(state);
    Ok(())
}

/// [`enter_follow_path`], to whichever state wraps it, its destination
/// adjusted as the state is set to.
pub(in crate::ai) fn follow_path_on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    exit_production: bool,
    mut adjusts: bool,
) -> io::Result<FollowPathState> {
    let path = machine(list, object, module).goal_path.clone();
    let Some(&pos) = path.first() else {
        // `AIFollowPathState::onEnter` fails on an empty path and the
        // machine goes to its failure state, `AI_IDLE`. The callers that
        // can command an empty path check it before this; a jet's runway
        // path always has a point.
        enter_idle(list, ctx, object, module);
        return Ok(FollowPathState {
            move_to: new_move_to(list, object, module, [0.0; 3], false),
            exit_production,
            index: -1,
            adjust_final: true,
            retry_count: 10,
        });
    };
    if exit_production {
        let state = ai_mut(list, object, module);
        state.set_can_path_through_units(true);
        adjusts = false;
    }
    let mut move_to = new_move_to(list, object, module, pos, adjusts);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let adjust_final = true;
    if let Some(next) = path.get(1) {
        let (dx, dy) = (next[0] - pos[0], next[1] - pos[1]);
        let mut offset = (dx * dx + dy * dy).sqrt();
        if path.get(2).is_some() {
            offset += 4.0 * PATHFIND_CELL_SIZE_F;
        }
        ai_mut(list, object, module).path_extra_distance = offset;
        move_to.adjusts_destination = false;
    } else {
        move_to.adjusts_destination = adjust_final;
        ai_mut(list, object, module).path_extra_distance = 0.0;
        let thing = &ctx.things.templates[list.objects[object].template];
        if kind_of!(thing, "PROJECTILE") {
            set_precise_z_pos(list, object, module);
        }
    }
    Ok(FollowPathState {
        move_to,
        exit_production,
        index: 0,
        adjust_final,
        retry_count: 10,
    })
}

/// `AIFollowPathState::update`, as a state: see [`follow_path_status`].
/// Ended, it goes idle.
pub(crate) fn update_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if follow_path_status(list, ctx, object, module)? != MoveStatus::Continue {
        exit_follow_path(ai_mut(list, object, module));
        enter_idle(list, ctx, object, module);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// Whether the followed path updating is one of the machine's own
/// `AIFollowPathState` objects (`AI_FOLLOW_PATH` or
/// `AI_FOLLOW_EXITPRODUCTION_PATH`, the latter also as a temporary state),
/// not a jet's wrapped one.
pub(super) fn is_machines_follow_path(m: &crate::module::AiMachine) -> bool {
    m.temporary
        .as_ref()
        .is_some_and(|t| t.running && t.follow.is_some())
        || matches!(m.state, AiStateId::FollowPath(_))
}

pub(super) fn follow_state(
    list: &mut ObjectList,
    object: usize,
    module: usize,
) -> &mut FollowPathState {
    let m = machine(list, object, module);
    if m.temporary
        .as_ref()
        .is_some_and(|t| t.running && t.follow.is_some())
    {
        return m
            .temporary
            .as_mut()
            .and_then(|t| t.follow.as_mut())
            .expect("a temporary exit path");
    }
    match &mut m.state {
        AiStateId::FollowPath(state) => state,
        AiStateId::JetFlight(state) => &mut state.follow,
        _ => unreachable!("a followed path"),
    }
}

/// `AIFollowPathState::update`: the machine's goal is the point it heads
/// for, and the move updates ([`update_move_to`]'s internal part). A move
/// that ends goes on to the next point (one that failed tries its point
/// again, up to its retries), skipping those within a cell of the unit,
/// with the obstacle it left no longer ignored. Past the last, it is done;
/// otherwise the move starts afresh, the last point's destination adjusted
/// if the unit is on the ground (failing there, it fails), and a
/// projectile's locomotor made precise in height.
pub(in crate::ai) fn follow_path_status(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<MoveStatus> {
    let goal = internal(list, object, module).goal_position;
    machine(list, object, module).goal_position = goal;
    let status = internal_move_status(list, ctx, object, module)?;
    if status == MoveStatus::Continue {
        return Ok(MoveStatus::Continue);
    }
    let path = machine(list, object, module).goal_path.clone();
    let [x, y, _] = list.objects[object].position;
    let state = follow_state(list, object, module);
    if status == MoveStatus::Failed && state.retry_count > 0 {
        state.retry_count -= 1;
        // The retries belong to the machine's state object, not this entry.
        let (retries, exit_production) = (state.retry_count, state.exit_production);
        let machine = machine(list, object, module);
        if is_machines_follow_path(machine) {
            machine.follow_path_retry_count[usize::from(exit_production)] = retries;
        }
    } else {
        state.index += 1;
    }
    let state = follow_state(list, object, module);
    let mut index = state.index as usize;
    while let Some(pos) = path.get(index) {
        let (dx, dy) = (pos[0] - x, pos[1] - y);
        if dx * dx + dy * dy >= PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F {
            break;
        }
        index += 1;
    }
    state.index = index as i32;
    let adjust_final = state.adjust_final;
    ai_mut(list, object, module).ignore_obstacle = crate::object::INVALID_ID;
    let Some(&pos) = path.get(index) else {
        return Ok(MoveStatus::Arrived);
    };
    starting_move(ai_mut(list, object, module));
    let mut goal = pos;
    let adjusts = if let Some(next) = path.get(index + 1) {
        let (dx, dy) = (next[0] - pos[0], next[1] - pos[1]);
        let mut offset = (dx * dx + dy * dy).sqrt();
        if path.get(index + 2).is_some() {
            offset += 4.0 * PATHFIND_CELL_SIZE_F;
        }
        ai_mut(list, object, module).path_extra_distance = offset;
        false
    } else {
        let adjusts =
            adjust_final && is_doing_ground_movement(list, ctx, object, ai(list, object, module))?;
        if get_adjusts_destination(list, object, module, adjusts) {
            if !adjust_destination(list, ctx, object, &mut goal)? {
                return Ok(MoveStatus::Failed);
            }
            let layer = layer_for_destination(list, ctx, goal)?;
            update_goal(list, ctx, object, goal, layer)?;
        }
        let thing = &ctx.things.templates[list.objects[object].template];
        if kind_of!(thing, "PROJECTILE") {
            set_precise_z_pos(list, object, module);
        }
        adjusts
    };
    let state = internal(list, object, module);
    state.goal_position = goal;
    state.adjusts_destination = adjusts;
    state.waiting_for_path = true;
    // The machine's `AIFollowPathState` object is made once, so the flag
    // it leaves here is the one the next follow path inherits. A jet's
    // wrapped follow path is a different state object and does not touch it.
    if is_machines_follow_path(machine(list, object, module)) {
        let kind = usize::from(follow_state(list, object, module).exit_production);
        machine(list, object, module).follow_path_adjusts[kind] = adjusts;
    }
    let adjusts = get_adjusts_destination(list, object, module, adjusts);
    request_path(list, ctx, object, module, goal, adjusts)?;
    Ok(MoveStatus::Continue)
}

/// `AIUpdateInterface::getCurLocomotor` and `Locomotor::setUsePreciseZPos`:
/// a projectile keeps its height on the last segment of its path.
pub(super) fn set_precise_z_pos(list: &mut ObjectList, object: usize, module: usize) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= PRECISE_Z_POS;
    }
}

/// `AIFollowPathState::onExit`: the move ends, and it no longer paths
/// through units nor keeps a precise height.
pub(in crate::ai) fn exit_follow_path(state: &mut crate::module::AiState) {
    ending_move(state);
    state.can_path_through_units = false;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !crate::locomotor::PRECISE_Z_POS;
    }
}
