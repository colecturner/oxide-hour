// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `aiMoveToPosition`, `aiMoveToObject` and `AIMoveToState`, with the path
//! requests the move makes (`requestPath`, `requestSafePath`) (AIUpdate.cpp,
//! AIStates.cpp).

use super::*;

/// `AIUpdateInterface::aiMoveToPosition`, through `aiDoCommand`: the
/// dead, and a computer player's units asleep, ignore it. Then
/// `privateMoveToPosition`: an immobile or disabled object stays; an
/// idle unit's machine is cleared (the idle state has no exit), its
/// goal set where it is told (a player's command is clipped inside the
/// map's extent), its blocked state cleared, the command's source kept,
/// and it enters `AI_MOVE_TO`. Each change of state wakes the module.
/// A unit busy with something else would move in a temporary state,
/// which is not ported. A module that overrides `aiDoCommand` (a flight
/// deck on an airfield, whose own command only records the order) handles
/// it before the base move; another AI module's move is not ported.
pub fn ai_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    reset_assault_transport_for_command(list, object, module, source);
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    ai_move_to_position_even_if_sleeping(list, ctx, object, module, pos, source)
}

/// `AIUpdateInterface::aiMoveToPositionEvenIfSleeping`: the same, but the
/// unit's sleeping mood does not stop it (out of the way of construction).
pub fn ai_move_to_position_even_if_sleeping(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    // The even-if-sleeping command is a separate entry point; the wrapper
    // already reset the state when it came through there.
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    let dead = o.effectively_dead;
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let name = thing.behavior_modules[i].name.as_slice();
    let dozer = name == b"DozerAIUpdate" || name == b"WorkerAIUpdate";
    let immobile = kind_of!(thing, "IMMOBILE");
    if dozer {
        // `DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand`
        // clear this before they ask whether the command is allowed.
        list.objects[object].module_conditions &=
            !crate::art::condition_bit("ACTIVELY_CONSTRUCTING");
    }
    if dead {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        // `isAllowedToRespondToAiCommands`: the Spectre gunship and other
        // modules that forbid player commands ignore them before dispatch.
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    // An assault transport's machine is the plain AIStateMachine.
    if !MOVING_AI_MODULES.contains(&name) && name != b"AssaultTransportAIUpdate" {
        // `aiMoveToPosition` dispatches through the virtual `aiDoCommand`,
        // so a behavior that overrides it (a flight deck on an airfield,
        // which records the order and never calls the base) handles the
        // command before the base's private move. Only a module with no
        // such handling still stops.
        if intercept_command(list, ctx, object, module, AiCommand::MoveTo(pos), source)? {
            return Ok(());
        }
        return Err(unsupported(&format!(
            "moving a unit with {}, to a position, is not ported",
            String::from_utf8_lossy(name)
        )));
    }
    if dozer && source == CommandSource::Player {
        cancel_player_dozer_task(list, ctx, object, module)?;
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `clear`, `setGoalPosition` and `setState` are refused while the
        // machine is locked; `privateMoveToPosition` still clears the
        // blocked flags, and keeps a non-AI command's source.
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
        if source != CommandSource::Ai {
            state.last_command_source = source;
        }
        return Ok(());
    }
    // `HackInternetAIUpdate::aiDoCommand` keeps a command pending before
    // `privateMoveToPosition`, whose own disabled check comes later: a
    // contained hacker (`DISABLED_HELD`) still packs and replays it.
    if crate::ai::hack::intercept_pending(
        list,
        ctx,
        object,
        module,
        AiCommand::MoveTo(pos),
        source,
    )? {
        return Ok(());
    }
    if immobile || list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    if intercept_command(list, ctx, object, module, AiCommand::MoveTo(pos), source)? {
        return Ok(());
    }
    if source == CommandSource::Ai && !crate::ai::is_idle_now(list, object, module) {
        // Generated internally, perhaps by the state itself, which may not
        // take kindly to being booted out: it moves for 20 seconds.
        // `setTemporaryState` neither clears nor sets the machine's state,
        // so nothing notifies the module: it wakes when its path arrives.
        machine(list, object, module).goal_position =
            set_goal_position_clipped(list, ctx, object, module, pos, source);
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
        set_temporary_move_to(list, ctx, object, module)?;
        return Ok(());
    }
    // AIStateMachine::clear: StateMachine::clear and internalClear.
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    wake_up_now(list, ctx, object, module);
    // setGoalPositionClipped.
    machine(list, object, module).goal_position =
        set_goal_position_clipped(list, ctx, object, module, pos, source);
    let state = ai_mut(list, object, module);
    state.blocked_frames = 0;
    state.is_blocked = false;
    state.is_blocked_and_stuck = false;
    state.last_command_source = source;
    enter_move_to(list, ctx, object, module)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::aiMoveToObject`, through `aiDoCommand`, then
/// `privateMoveToObject`: the assault transport's default command resets it
/// first, then an immobile or disabled object stays; the machine
/// is cleared, the object its goal (and the object's position its goal
/// position), and it enters `AI_MOVE_TO`.
pub(crate) fn ai_move_to_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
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
    let id = list.objects[goal].id;
    // The hack override keeps a command pending before the base
    // `privateMoveToObject`, whose own disabled check comes later.
    if crate::ai::hack::intercept_pending(
        list,
        ctx,
        object,
        module,
        AiCommand::MoveToObject(id),
        source,
    )? {
        return Ok(());
    }
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateMoveToObject`'s clear, goal object and state are
        // refused while the machine is locked; the blocked flags and the
        // command source are still set.
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
        state.last_command_source = source;
        return Ok(());
    }
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::MoveToObject(id),
        source,
    )? {
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let (id, position) = (list.objects[goal].id, list.objects[goal].position);
    wake_up_now(list, ctx, object, module);
    let m = machine(list, object, module);
    m.goal_object = id;
    m.goal_position = position;
    let state = ai_mut(list, object, module);
    state.blocked_frames = 0;
    state.is_blocked = false;
    state.is_blocked_and_stuck = false;
    state.last_command_source = source;
    enter_move_to(list, ctx, object, module)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::isClearingMines`: attacking with a current weapon
/// that carries the anti-mine bit. The goal object is not part of it.
pub(super) fn is_clearing_mines(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    // `OBJECT_STATUS_IS_ATTACKING`.
    const OBJECT_STATUS_IS_ATTACKING: u128 = 1 << 23;
    if list.objects[object].status & OBJECT_STATUS_IS_ATTACKING == 0 {
        return false;
    }
    let Some(weapon) = crate::ai::attack::current_weapon_template(list, ctx, object) else {
        return false;
    };
    weapon.anti_mask & iron_dunes_data::weapon::WEAPON_ANTI_MINE != 0
}

/// `StateMachine::internalSetState(AI_MOVE_TO)` with
/// `AIMoveToState::onEnter`; see [`move_to_on_enter`].
pub(super) fn enter_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    machine(list, object, module).sleep_till = 0;
    let Some(state) = move_to_on_enter(list, ctx, object, module)? else {
        return Ok(());
    };
    let machine = machine(list, object, module);
    machine.state = AiStateId::MoveTo(state.clone());
    // Retail keeps one `AI_MOVE_TO` state instance in the machine's state
    // map. A normal move that re-enters it while a temporary `AI_MOVE_TO`
    // is running updates that same instance, so the temporary state sees
    // the new goal and path fields (`reference/ea-AIStates.cpp:927-965,
    // 2023-2045`).
    if let Some(temporary) = machine.temporary.as_mut() {
        if temporary.is_move_to && !temporary.busy {
            temporary.move_to = state;
        }
    }
    Ok(())
}

/// `AIMoveToState::onEnter`: the state may adjust its destination, unless
/// its goal object is the obstacle to ignore. It heads for the goal
/// object, a missile at its middle (or higher, if it is not on the
/// ground plane of its height), or else the machine's goal position; then
/// [`internal_on_enter`].
pub(super) fn move_to_on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<MoveToState>> {
    if move_on_enter_fails(list, object) {
        // `AIMoveToState`'s failure state is `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(None);
    }
    // `getMachineGoalObject`: a temporary move keeps the current state's
    // goal object, such as a dock's.
    let goal_object = crate::ai::machine_goal_object(list, object, module);
    let mut goal = machine(list, object, module).goal_position;
    let mut adjusts = true;
    if let Some(g) = list.find(goal_object) {
        adjusts = goal_object != ai(list, object, module).ignore_obstacle;
        let target = &list.objects[g];
        goal = target.position;
        let thing = &ctx.things.templates[list.objects[object].template];
        if kind_of!(thing, "PROJECTILE") {
            let half_height = crate::collide::max_height_above_position(&target.geometry) / 2.0;
            goal[2] += half_height;
            if target.position[2] < goal[2] {
                goal[2] += half_height;
            }
        }
    }
    let mut state = new_move_to(list, object, module, goal, adjusts);
    internal_on_enter(list, ctx, object, module, &mut state)?;
    Ok(Some(state))
}

/// `AIMoveToState::update`'s lead distance, `(0.5*delta.length()) *
/// goalSpeed / mySpeed`. The source's arithmetic is double, but the game
/// runs the x87 at 24-bit precision, so each step rounds to `Real`.
pub(super) fn missile_lead(length: f32, goal_speed: f32, my_speed: f32) -> f32 {
    0.5 * length * goal_speed / my_speed
}

/// `AIMoveToState::update`, before the internal move's: a goal object may
/// have moved, so the state heads for where it is. A missile aims at its
/// middle, as far again above that as that is above the missile (so as to
/// clear hills), and ahead of it if it moves and both have physics. A
/// missile with no goal object does likewise with the goal position.
pub(in crate::ai) fn update_move_to_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let thing = &ctx.things.templates[list.objects[object].template];
    let is_missile = kind_of!(thing, "PROJECTILE");
    let pos = list.objects[object].position;
    let goal_object = crate::ai::machine_goal_object(list, object, module);
    let goal = if let Some(g) = list.find(goal_object) {
        let target = &list.objects[g];
        let mut goal = target.position;
        if is_missile {
            goal[2] += crate::collide::max_height_above_position(&target.geometry) / 2.0;
            let z_delta = goal[2] - pos[2];
            if z_delta > 0.0 {
                goal[2] += z_delta;
            }
            let target_thing = &ctx.things.templates[target.template];
            let physics = crate::physics::physics_module(list, ctx, object);
            let target_physics = crate::physics::physics_module(list, ctx, g);
            if let (Some(p), Some(q), false) =
                (physics, target_physics, kind_of!(target_thing, "IMMOBILE"))
            {
                let delta = [0, 1, 2].map(|i| goal[i] - pos[i]);
                // `delta.length()` inlined (0x5ce91d-0x5ce940) adds y² and
                // z² before x².
                let length =
                    (delta[1] * delta[1] + delta[2] * delta[2] + delta[0] * delta[0]).sqrt();
                let my_speed =
                    crate::ai::locomotion::velocity_magnitude_of(list, object, p).max(5.0);
                let goal_speed = crate::ai::locomotion::velocity_magnitude_of(list, g, q);
                let lead = missile_lead(length, goal_speed, my_speed);
                let dir = crate::projectile::normalize(crate::physics::x_vector(&list.objects[g]));
                for (axis, d) in goal.iter_mut().zip(dir) {
                    *axis += d * lead;
                }
            }
        }
        goal
    } else if is_missile {
        let mut goal = machine(list, object, module).goal_position;
        let z_delta = goal[2] - pos[2];
        if z_delta > 0.0 {
            goal[2] += z_delta;
        }
        goal
    } else {
        return;
    };
    internal(list, object, module).goal_position = goal;
}

/// `AIMoveAndTightenState::update`: once its approach path is in, the
/// destination adjusts; then it moves as `AIInternalMoveToState` does,
/// going idle when the move ends.
pub(crate) fn update_move_and_tighten(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = ai(list, object, module);
    let arrived = state.path.is_some() && !state.waiting_for_path;
    if let AiStateId::MoveAndTighten(tighten) = &mut machine(list, object, module).state {
        if tighten.check_for_path && arrived {
            tighten.move_to.adjusts_destination = true;
            tighten.check_for_path = false;
        }
    }
    if internal_move_status(list, ctx, object, module)? != MoveStatus::Continue {
        exit_move_to_idle(list, ctx, object, module);
    }
    Ok(())
}

/// `AIUpdateInterface::requestSafePath`: away from this repulsor and the one
/// before it, if another. One asking again within three frames of its last
/// path waits two seconds to be queued.
pub(in crate::ai) fn request_safe_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    repulsor: crate::object::ObjectId,
) {
    let state = ai_mut(list, object, module);
    if repulsor != state.repulsors[0] {
        state.repulsors[1] = state.repulsors[0];
    }
    state.repulsors[0] = repulsor;
    state.is_final_goal = false;
    state.is_attack_path = false;
    state.requested_victim = INVALID_ID;
    state.is_approach_path = false;
    state.is_safe_path = true;
    state.waiting_for_path = true;
    if state.path_timestamp > ctx.frame.wrapping_sub(3) {
        state.queue_for_path_frame = ctx.frame + 2 * LOGICFRAMES_PER_SECOND;
        return;
    }
    let id = list.objects[object].id;
    queue_for_path(list, id);
}

/// `AIUpdateInterface::requestPath`: the destination is kept. A unit
/// flying through the air takes its path at once ([`compute_quick_path`]);
/// any other waits while the pathfinder queues it, and one asking again
/// within three frames of its last path would wait a second, which is
/// not ported.
pub(in crate::ai) fn request_path(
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
    state.is_attack_path = false;
    state.is_approach_path = false;
    state.is_safe_path = false;
    state.requested_victim = INVALID_ID;
    if can_compute_quick_path(list, ctx, object, module)? {
        return compute_quick_path(list, ctx, object, module, destination);
    }
    let state = ai_mut(list, object, module);
    state.waiting_for_path = true;
    if state.path_timestamp > ctx.frame.wrapping_sub(3) {
        // Asking very quickly can spin: it waits a second, and a stuck
        // unit with a path ignores collisions for two.
        state.queue_for_path_frame = ctx.frame + LOGICFRAMES_PER_SECOND;
        if state.path.is_some() && state.is_blocked_and_stuck {
            state.ignore_collisions_until = ctx.frame + 2 * LOGICFRAMES_PER_SECOND;
            state.blocked_frames = 0;
            state.is_blocked = false;
            state.is_blocked_and_stuck = false;
        }
        return Ok(());
    }
    let id = list.objects[object].id;
    queue_for_path(list, id);
    Ok(())
}

/// `AIUpdateInterface::canComputeQuickPath`: a unit that can fly and is not
/// moving on the ground.
pub(super) fn can_compute_quick_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let air = surface!("AIR");
    let state = ai(list, object, module);
    Ok(state.locomotor_set.valid_surfaces & air != 0
        && !is_doing_ground_movement(list, ctx, object, state)?)
}

/// `AIMoveToState::update`: a computer player's alert or aggressive
/// unit turns the move into an attack move ([`ai_attack_move_to_position`]),
/// and the old state, whose result the machine ignores for the state that
/// changed, updates on once more. It heads for its goal object or, a
/// missile, its goal ([`update_move_to_goal`]). Then
/// `AIInternalMoveToState::update`:
/// waiting, the state notes the frame and continues while the AI waits.
/// A wait that ended without a path fails; with
/// one, the state stops waiting, keeps the goal the path is for, claims
/// the path's end (or, not adjusting its destination, gives up its
/// claim), and gives up its one more repath unless the path is only the
/// closest. Then the locomotor heads along the path. A unit with no
/// path, blocked and stuck, or blocked for two seconds, or whose goal
/// has moved (by more than a tenth of its distance from the unit, ten
/// frames after its last path), would find a new path, which is not
/// ported. A unit within its locomotor's close-enough distance of the
/// path's end (and, on the ground, within four cells of it) has arrived:
/// a state that adjusts its destination drops the locomotor's goal, and
/// the move succeeds ([`exit_move_to_idle`]); others continue. The moving, climbing
/// and rappelling model conditions are the drawable's and are not kept.
pub(crate) fn update_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if move_becomes_attack_move(list, ctx, object, module) {
        let goal = internal(list, object, module).clone();
        let source = CommandSource::Ai;
        ai_attack_move_to_position(list, ctx, object, module, goal.goal_position, source)?;
        if !matches!(machine(list, object, module).state, AiStateId::MoveTo(_)) {
            let entered = std::mem::replace(
                &mut machine(list, object, module).state,
                AiStateId::MoveTo(goal),
            );
            let result = update_internal_move_to(list, ctx, object, module);
            machine(list, object, module).state = entered;
            result?;
            return Ok(UPDATE_SLEEP_NONE);
        }
    }
    update_move_to_goal(list, ctx, object, module);
    if update_internal_move_to(list, ctx, object, module)? {
        exit_move_to_idle(list, ctx, object, module);
    }
    Ok(UPDATE_SLEEP_NONE)
}
