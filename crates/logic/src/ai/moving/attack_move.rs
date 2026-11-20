// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `aiAttackMoveToPosition` and `AIAttackMoveToState`: a move that stops
//! to fight what it meets (AIUpdate.cpp, AIStates.cpp).

use super::*;

/// `AIUpdateInterface::aiAttackMoveToPosition`, through `aiDoCommand`,
/// from the AI on a unit moving: the dead, and a computer player's units
/// asleep, ignore it, and an immobile or disabled object stays. Then
/// `privateAttackMoveToPosition`: the machine is cleared
/// (`AIInternalMoveToState::onExit` ends the move, and an ultra-accurate
/// unit's final position is only for a saved game), its goal set where
/// it is told, the command's source kept, and it enters
/// `AI_ATTACK_MOVE_TO`. The weapon current after that entry then gets the
/// command's shot limit, no limit from everything but a command button
/// ([`ai_attack_move_to_position_limited`]). An assault transport's attack
/// move is not ported: its own `m_isAttackMove` re-issue state is not
/// modelled.
pub fn ai_attack_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    let unlimited = crate::weapon::NO_MAX_SHOTS_LIMIT;
    ai_attack_move_to_position_limited(list, ctx, object, module, pos, unlimited, source)
}

/// [`ai_attack_move_to_position`] with the command's shot limit, as
/// `Object::doCommandButtonAtPosition` passes its button's.
pub fn ai_attack_move_to_position_limited(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` resets its own state for a
    // command from outside the AI and keeps the attack move's goal.
    assault_transport_command(
        list,
        object,
        module,
        source,
        AssaultCommand::AttackMove(pos),
    );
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
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::AttackMove(pos),
        source,
    )? {
        return Ok(());
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} attack moving is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    if kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateAttackMoveToPosition`'s clear, goal and state are refused
        // while the machine is locked; the command's source and the
        // weapon's shot limit are still set.
        ai_mut(list, object, module).last_command_source = source;
        crate::ai::chase::set_max_shot_count(list, object, max_shots);
        return Ok(());
    }
    // Retail's `AI_ATTACK_MOVE_TO` state instance persists on the machine.
    // `AIAttackMoveToState::onEnter` resets only the command source, retry
    // count and sleep frame; `AIMoveToState::onEnter` then keeps
    // `m_pathGoalPosition`, `m_blockedRepathTimestamp` and the state's
    // `m_pathTimestamp` (`reference/ea-AIStates.cpp:3575-3587,2023-2045`),
    // from its last use however long ago ([`remember_attack_move`]).
    remember_attack_move(list, object, module);
    let previous_attack_move = machine(list, object, module).attack_move_instance;
    // AIStateMachine::clear: StateMachine::clear runs the current state's
    // onExit -- an attack move's sub-machine enters its idle, drawing --
    // then internalClear. Retail-compatible `AIStateMachine::clear` keeps
    // the machine's temporary state.
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    // `setGoalPositionClipped`: a player's goal is kept half a partition
    // cell inside the map, and the move starts from the clipped goal.
    let pos = set_goal_position_clipped(list, ctx, object, module, pos, source);
    machine(list, object, module).goal_position = pos;
    ai_mut(list, object, module).last_command_source = source;
    machine(list, object, module).sleep_till = 0;
    if move_on_enter_fails(list, object) {
        // `AIAttackMoveToState::onEnter` puts its attack sub-machine in
        // idle (drawing) before the internal move fails; the failure state
        // is `AI_IDLE` (drawing again).
        crate::ai::enter_attack_idle(
            list,
            ctx,
            object,
            module,
            crate::module::AttackIdleMachine::AttackMove,
        );
        enter_idle(list, ctx, object, module);
        crate::ai::chase::set_max_shot_count(list, object, max_shots);
        return Ok(());
    }
    // `AIAttackMoveToState::onEnter`'s `m_attackMoveMachine->clear();
    // setState(AI_IDLE)` runs before `AIMoveToState::onEnter` adjusts the
    // destination and asks for a path, so its draw comes first.
    crate::ai::enter_attack_idle(
        list,
        ctx,
        object,
        module,
        crate::module::AttackIdleMachine::AttackMove,
    );
    let mut move_to = new_move_to(list, object, module, pos, true);
    if let Some((path_goal_position, blocked_repath_timestamp, path_timestamp)) =
        previous_attack_move
    {
        move_to.path_goal_position = path_goal_position;
        move_to.blocked_repath_timestamp = blocked_repath_timestamp;
        move_to.path_timestamp = path_timestamp;
    }
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    machine(list, object, module).state = AiStateId::AttackMoveTo(AttackMoveToState {
        move_to,
        command_source: source,
        retry_count: ATTACK_RETRY_COUNT,
        frame_to_sleep_until: 0,
        attack: None,
    });
    wake_up_now(list, ctx, object, module);
    // After the state is set, as `AIAttackState::onEnter` resets the limit.
    crate::ai::chase::set_max_shot_count(list, object, max_shots);
    Ok(())
}

/// `AIAttackMoveToState::update`: a jet out of ammunition ends it, to go
/// back to reload. With its attack machine idle, a crate
/// it made would be picked up, but `checkForCrateToPickup` forgets the
/// crate before finding it, so none ever is; its mood target comes next,
/// which it attacks, in its own attack machine, unmoving, until that ends
/// (it then looks again at once, and finds its path anew, with the source
/// of the command it first had). A move sleeping after ending short waits,
/// and then finds a new path. The move
/// updates; arriving within eight cells of the goal its path was found
/// for, or out of retries, it succeeds and goes idle, and otherwise it
/// retries after sleeping three seconds, in which it could still attack.
pub(crate) fn update_attack_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let now = ctx.frame;
    if ai(list, object, module).jet.is_some()
        && crate::ai::jet::is_out_of_special_reload_ammo(list, ctx, object)
    {
        // We need to return to base to reload!
        exit_move_to_idle(list, ctx, object, module);
        return Ok(UPDATE_SLEEP_NONE);
    }
    let mut force_retarget = false;
    let mut should_repath = false;
    let AiStateId::AttackMoveTo(state) = &machine(list, object, module).state else {
        unreachable!("an attack move");
    };
    let (attacking, command_source) = (state.attack.is_some(), state.command_source);
    if attacking {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
        list.objects[object].module_conditions &= !crate::art::condition_bit("MOVING");
        if !crate::ai::attack::update_attack_of_attack_move(list, ctx, object, module)? {
            return Ok(UPDATE_SLEEP_NONE);
        }
        force_retarget = true;
        should_repath = true;
        ai_mut(list, object, module).last_command_source = command_source;
    }
    crate::ai::check_for_crate_to_pickup(list, object, module);
    if let Some(target) =
        crate::ai::mood::next_mood_target(list, ctx, object, module, !force_retarget, false)?
    {
        ending_move(ai_mut(list, object, module));
        crate::ai::attack::enter_attack_of_attack_move(list, ctx, object, module, target)?;
        ai_mut(list, object, module).last_command_source = CommandSource::Ai;
        return Ok(UPDATE_SLEEP_NONE);
    }
    let AiStateId::AttackMoveTo(state) = &machine(list, object, module).state else {
        unreachable!("an attack move");
    };
    if state.frame_to_sleep_until > now {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if state.frame_to_sleep_until == now {
        should_repath = true;
    }
    if should_repath {
        // AIMoveToState::onEnter, and forceRepath.
        let Some(mut move_to) = move_to_on_enter(list, ctx, object, module)? else {
            return Ok(UPDATE_SLEEP_NONE);
        };
        move_to.path_goal_position = [-100.0; 3];
        move_to.path_timestamp = 0u32.wrapping_sub(MIN_REPATH_TIME);
        let AiStateId::AttackMoveTo(state) = &mut machine(list, object, module).state else {
            unreachable!("an attack move");
        };
        state.move_to = move_to;
    }
    if !update_internal_move_to(list, ctx, object, module)? {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let [x, y, _] = list.objects[object].position;
    let AiStateId::AttackMoveTo(state) = &mut machine(list, object, module).state else {
        unreachable!("an attack move");
    };
    let goal = state.move_to.path_goal_position;
    let (dx, dy) = (x - goal[0], y - goal[1]);
    let close = ATTACK_CLOSE_ENOUGH_CELLS as f32 * PATHFIND_CELL_SIZE_F;
    if state.retry_count < 1 || dx * dx + dy * dy < close * close {
        exit_move_to_idle(list, ctx, object, module);
        return Ok(UPDATE_SLEEP_NONE);
    }
    state.retry_count -= 1;
    state.frame_to_sleep_until = now + 3 * LOGICFRAMES_PER_SECOND;
    Ok(UPDATE_SLEEP_NONE)
}
