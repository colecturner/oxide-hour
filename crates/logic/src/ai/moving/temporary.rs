// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Temporary states: `aiMoveAwayFromUnit` with
//! `AI_MOVE_OUT_OF_THE_WAY`, `doQuickExit`, `aiBusy`, and
//! `updateStateMachine` of a temporary state (AIUpdate.cpp, AIStates.cpp).

use super::*;

/// `AIUpdateInterface::aiMoveAwayFromUnit`, from the AI, through
/// `aiDoCommand`: the dead, and a computer player's units asleep, ignore
/// it. Then `privateMoveAwayFromUnit`: nor will an AI dead or an object
/// that cannot move (a jet's own rules are not ported). A unit already
/// moving away from this one only stops colliding for two seconds if
/// blocked. Otherwise it notes the two units it is moving from, and,
/// when the unit has a path, looks for a way clear of both their paths
/// (pathing through units if it must), which it takes in the temporary
/// `AI_MOVE_OUT_OF_THE_WAY` state for at most ten seconds, moving its own
/// allies out of the way.
pub fn ai_move_away_from_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    unit: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    // `DozerAIUpdate::aiDoCommand`'s `AICMD_MOVE_AWAY_FROM_UNIT`: a dozer
    // with a current task ignores it unless the other unit is a dozer too
    // (`reference/ea-DozerAIUpdate.cpp` 2360-2375). `WorkerAIUpdate` has no
    // such case and moves away.
    let other_is_dozer = kind_of!(&ctx.things.templates[list.objects[unit].template], "DOZER");
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let is_dozer_ai = ctx.things.templates[list.objects[object].template].behavior_modules[i]
        .name
        .as_slice()
        == b"DozerAIUpdate";
    if is_dozer_ai && !other_is_dozer && crate::ai::dozer::has_current_task(list, object, module) {
        return Ok(());
    }
    let id = list.objects[unit].id;
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::MoveAwayFromUnit(id),
        source_ai(),
    )? {
        return Ok(());
    }
    if !crate::ai::jet::is_allowed_to_move_away(list, object, module) {
        return Ok(());
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if ai(list, object, module).is_ai_dead || kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} moving out of the way is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    let no_collide = kind_of!(thing, "NO_COLLIDE");
    let id = list.objects[unit].id;
    let now = ctx.frame;
    let state = ai_mut(list, object, module);
    if is_moving_away_from(state, id) {
        if state.is_blocked {
            state.ignore_collisions_until = now + 2 * LOGICFRAMES_PER_SECOND;
        }
        return Ok(());
    }
    state.move_out_of_way[1] = state.move_out_of_way[0];
    state.move_out_of_way[0] = id;
    let other2 = state.move_out_of_way[1];
    let path_of = |list: &ObjectList, at: usize| {
        ai_module(list, at).and_then(|m| ai(list, at, m).path.clone())
    };
    let path2 = list.find(other2).and_then(|at| path_of(list, at));
    let Some(unit_path) = path_of(list, unit) else {
        return Ok(());
    };
    let path2 = path2.as_ref();
    let mut new_path = get_move_away_from_path(list, ctx, object, unit, &unit_path, path2)?;
    if new_path.is_none() && !ai(list, object, module).can_path_through_units {
        ai_mut(list, object, module).set_can_path_through_units(true);
        new_path = get_move_away_from_path(list, ctx, object, unit, &unit_path, path2)?;
    }
    let Some(new_path) = new_path else {
        return Ok(());
    };
    destroy_path(list, object, module);
    ai_mut(list, object, module).path = Some(new_path);
    wake_up_now(list, ctx, object, module);
    set_temporary_move_out_of_the_way(list, ctx, object, module)?;
    if ai(list, object, module).path.is_some() && !no_collide {
        move_allies(list, ctx, object, module)?;
    }
    Ok(())
}

/// `AIStateMachine::setTemporaryState(AI_MOVE_OUT_OF_THE_WAY)`: a state
/// already there exits, losing the path just found, so that the new one
/// has none to take and fails at once. `AIMoveOutOfTheWayState::onEnter`
/// heads for the path's end, adjusting it, and keeps the path
/// (`computePath`); an `OBJECT_STATUS_IMMOBILE` unit fails the internal
/// move, so the state exits (destroying the path) and none is kept.
pub(super) fn set_temporary_move_out_of_the_way(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    if ai(list, object, module).path.is_none() {
        exit_temporary_state(list, object, module);
        return Ok(());
    }
    if move_on_enter_fails(list, object) {
        // `AIMoveOutOfTheWayState::onEnter` passes on the internal move's
        // failure; `StateMachine::setTemporaryState` then exits the state
        // it just entered, whose `onExit` destroys the path and clears
        // the through-units and moved-out-of-way flags, and keeps no
        // temporary state.
        exit_out_of_the_way(list, object, module);
        return Ok(());
    }
    let move_to = out_of_the_way_on_enter(list, ctx, object, module)?;
    machine(list, object, module).temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + 10 * LOGICFRAMES_PER_SECOND,
        is_move_to: false,
        busy: false,
        running,
        follow: None,
    });
    Ok(())
}

/// `AIMoveOutOfTheWayState::onEnter`, the unit having a path: it heads for
/// the path's end, and its `computePath` only keeps the path it has.
pub(in crate::ai) fn out_of_the_way_on_enter(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<MoveToState> {
    let path = ai(list, object, module).path.as_ref().expect("a path");
    let goal = path.nodes[path.last().expect("a node")].position;
    let mut move_to = new_move_to(list, object, module, goal, true);
    internal_on_enter_before_path(list, ctx, object, module, &mut move_to)?;
    move_to.waiting_for_path = true;
    let state = ai_mut(list, object, module);
    if state.is_blocked_and_stuck {
        state.set_can_path_through_units(true);
    }
    internal_on_enter_after_path(list, ctx, object, module);
    Ok(move_to)
}

/// `AIMoveOutOfTheWayState::onExit`, but for the machine's temporary state.
pub(in crate::ai) fn exit_out_of_the_way(list: &mut ObjectList, object: usize, module: usize) {
    let state = ai_mut(list, object, module);
    state.movement_complete = true;
    state.is_moving = false;
    destroy_path(list, object, module);
    let state = ai_mut(list, object, module);
    state.can_path_through_units = false;
    state.move_out_of_way = [INVALID_ID; 2];
}

/// `AIStateMachine::setTemporaryState(AI_MOVE_TO)`: a state already there
/// exits, and the state enters ([`move_to_on_enter`]), for 20 seconds.
pub(super) fn set_temporary_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    let Some(move_to) = move_to_on_enter(list, ctx, object, module)? else {
        return Ok(());
    };
    machine(list, object, module).temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + 20 * LOGICFRAMES_PER_SECOND,
        is_move_to: true,
        busy: false,
        running,
        follow: None,
    });
    Ok(())
}

/// `AIMoveOutOfTheWayState::onExit`: the move ends and its path goes, it
/// stops pathing through units and forgets the units it moved from. A
/// temporary `AI_MOVE_TO` only ends the move; being the machine's one
/// instance of that state, a current `AI_MOVE_TO` carries on from it.
pub(super) fn exit_temporary_state(list: &mut ObjectList, object: usize, module: usize) {
    let m = machine(list, object, module);
    if m.temporary.as_ref().is_some_and(|t| t.follow.is_some()) {
        // `AIFollowPathState::onExit`.
        m.temporary = None;
        exit_follow_path(ai_mut(list, object, module));
        return;
    }
    if m.temporary.as_ref().is_some_and(|t| t.busy) {
        m.temporary = None;
        return;
    }
    if m.temporary.as_ref().is_some_and(|t| t.is_move_to) {
        let temporary = m.temporary.take().expect("a temporary state");
        if let AiStateId::MoveTo(state) = &mut m.state {
            *state = temporary.move_to;
        }
        ending_move(ai_mut(list, object, module));
        return;
    }
    exit_out_of_the_way(list, object, module);
    machine(list, object, module).temporary = None;
}

/// `AIUpdateInterface::doQuickExit`, for a unit a tunnel puts out in a
/// hurry: the path becomes the machine's goal path and
/// `AI_FOLLOW_EXITPRODUCTION_PATH` its temporary state for ten seconds,
/// so the current state (a tunnel network guard) stays as it is
/// (`reference/ea-AIUpdate.cpp:3875-3888`). `AIStateMachine::setTemporaryState`
/// first exits any temporary state, and one whose `onEnter` fails exits
/// at once (`AIStates.cpp:927-972`). The machine's one exit-production
/// `AIFollowPathState` keeps its retries and adjust flag between entries.
pub(crate) fn do_quick_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: Vec<[f32; 3]>,
) -> io::Result<()> {
    machine(list, object, module).goal_path = path;
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    if list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0
        || machine(list, object, module).goal_path.is_empty()
    {
        // `AIInternalMoveToState::onEnter` fails for the immobile, and
        // `AIFollowPathState::onEnter` for an empty path: the state exits.
        exit_follow_path(ai_mut(list, object, module));
        return Ok(());
    }
    let adjusts = machine(list, object, module).follow_path_adjusts[1];
    let mut follow = follow_path_on_enter(list, ctx, object, module, true, adjusts)?;
    let m = machine(list, object, module);
    follow.retry_count = m.follow_path_retry_count[1];
    m.follow_path_adjusts[1] = follow.move_to.adjusts_destination;
    let move_to = follow.move_to.clone();
    m.temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + 10 * LOGICFRAMES_PER_SECOND,
        is_move_to: false,
        busy: false,
        running,
        follow: Some(follow),
    });
    Ok(())
}

/// `AIUpdateInterface::aiBusy`: it does nothing until told otherwise.
pub(crate) fn ai_busy(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    if locked_into_reinforcement_run(list, object, module) {
        // `privateBusy`'s clear and state are refused while the machine is
        // locked; the command source is still kept.
        ai_mut(list, object, module).last_command_source = source;
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let state = ai_mut(list, object, module);
    state.last_command_source = source;
    {
        let machine = state.machine.as_mut().expect("a machine");
        // `AIStateMachine::clear`: `internalClear` forgets the goal object
        // and position (`reference/ea-StateMachine.cpp:333-338`), and the
        // goal path goes (`reference/ea-AIStates.cpp:1025-1035`). A unit
        // unpacking for a special ability so no longer heads for its
        // target when something later moves it in a temporary state.
        machine.goal_object = INVALID_ID;
        machine.goal_position = [0.0; 3];
        machine.goal_path.clear();
        // `StateMachine::internalSetState` stops any state-machine sleep.
        machine.sleep_till = 0;
        machine.state = AiStateId::Busy;
    }
    // `AIStateMachine::setState` -> `friend_notifyStateMachineChanged`
    // -> `wakeUpNow`.
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `setTemporaryState(AI_BUSY, UPDATE_SLEEP_NONE)`: any other ends for it, and it
/// runs out of time on the next frame unless set again.
pub(in crate::ai) fn set_busy_temporary_state(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    let move_to = new_move_to(list, object, module, [0.0; 3], false);
    machine(list, object, module).temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + UPDATE_SLEEP_NONE,
        is_move_to: false,
        busy: true,
        running,
        follow: None,
    });
}

/// `AIStateMachine::updateStateMachine` of a temporary state, the dead
/// leaving it and any other updating ([`update_internal_move_to`]): a
/// temporary `AI_MOVE_TO` whose move the mood matrix turns into an attack
/// move gives way to `AI_ATTACK_MOVE_TO`, which updates next frame as the
/// temporary update's `CONTINUE` returns from the machine. Any other ends
/// on arriving or running out of time (`AI_MOVE_TO` also on failing).
/// Whether the current state updates this frame too.
pub(crate) fn update_temporary_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let temporary = machine(list, object, module)
        .temporary
        .as_ref()
        .expect("a temporary state");
    let (is_move_to, frame_end, goal) = (
        temporary.is_move_to,
        temporary.frame_end,
        temporary.move_to.goal_position,
    );
    if temporary.follow.is_some() {
        // `AIFollowPathState::update` of `AI_FOLLOW_EXITPRODUCTION_PATH`,
        // which has no check for a dead owner either.
        let running = |list: &mut ObjectList, on: bool| {
            if let Some(t) = &mut machine(list, object, module).temporary {
                t.running = on;
            }
        };
        running(list, true);
        let status = follow_path_status(list, ctx, object, module)?;
        running(list, false);
        if status == MoveStatus::Continue && frame_end >= ctx.frame {
            return Ok(false);
        }
        exit_temporary_state(list, object, module);
        return Ok(true);
    }
    if temporary.busy {
        // `AIBusyState::update` continues even for a dead owner: a unit
        // dying while it packs or unpacks keeps idling until the state's
        // frame limit, and the main state does not run that frame
        // (`ea-AIStateMachine.h:350`, `ea-AIStates.cpp:868-891`).
        if frame_end >= ctx.frame {
            return Ok(false);
        }
        exit_temporary_state(list, object, module);
        return Ok(true);
    }
    // `AIMoveToState::update`'s mood matrix, whose `m_isMoveTo` is true
    // for this temporary `AI_MOVE_TO` and false for a move out of the way.
    // Its `m_goalPosition` is the temporary move's goal, adjusted by
    // `onEnter`, not the machine's unadjusted goal.
    if is_move_to && move_becomes_attack_move(list, ctx, object, module) {
        ai_attack_move_to_position(list, ctx, object, module, goal, CommandSource::Ai)?;
        if matches!(
            machine(list, object, module).state,
            AiStateId::AttackMoveTo(_)
        ) {
            // `privateAttackMoveToPosition` cleared the machine and entered
            // `AI_ATTACK_MOVE_TO`, whose `onEnter` started its move in place
            // of the temporary's. The old temporary state updates on once
            // more after the command, as `AIMoveToState::update` does, and
            // its own move decides whether it ended. With
            // RETAIL_COMPATIBLE_CRC, `AIStateMachine::clear` kept the
            // temporary state, so a move that continues stays and converts
            // again next frame. As in the plain move below, a dead owner
            // does not end it: `AIMoveToState::update` has no such check.
            update_move_to_goal(list, ctx, object, module);
            let ended = internal_move_status(list, ctx, object, module)? != MoveStatus::Continue;
            if !ended && frame_end >= ctx.frame {
                // The temporary would continue, so the machine returns as it
                // does for any temporary state: the new state is next frame.
                return Ok(false);
            }
            exit_temporary_state(list, object, module);
            return Ok(true);
        }
        // The command changed nothing (dead, asleep, intercepted or not
        // mobile), so the temporary move goes on as any other.
    }
    let running = |list: &mut ObjectList, on: bool| {
        if let Some(t) = &mut machine(list, object, module).temporary {
            t.running = on;
        }
    };
    running(list, true);
    // Only `AIMoveOutOfTheWayState::update` ends for a dead owner;
    // `AIMoveToState::update` has no such check (`ea-AIStates.cpp:2076-2155,
    // 2177-2182`). A temporary `AI_MOVE_TO` therefore keeps steering a dead
    // jet toward its goal, and as it returns `CONTINUE` the machine never
    // reaches `AIDeadState::update`'s `setLocomotorGoalNone`
    // (`ea-AIStates.cpp:868-881, 1515-1520`).
    let arrived = if is_move_to {
        update_move_to_goal(list, ctx, object, module);
        internal_move_status(list, ctx, object, module)? != MoveStatus::Continue
    } else {
        list.objects[object].effectively_dead || update_internal_move_to(list, ctx, object, module)?
    };
    running(list, false);
    if !arrived && frame_end >= ctx.frame {
        return Ok(false);
    }
    exit_temporary_state(list, object, module);
    Ok(true)
}
