// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Leaving move states: `AIStateMachine::clear`'s `onExit` of the current
//! state, entering `AI_IDLE`, and `friend_endingMove` (AIStates.cpp,
//! AIUpdate.cpp).

use super::*;

/// The move's success takes the machine to its idle state
/// (`internalSetState(AI_IDLE)`): the machine stops sleeping, and
/// `AIInternalMoveToState::onExit` ends the move (`friend_endingMove`:
/// complete, no longer moving). An ultra-accurate unit on the ground
/// within a cell of its goal sets its final position there, which only
/// a saved game keeps (nothing uses it). `AIIdleState::onEnter` resets
/// the next mood check and draws a new initial sleep offset; its first
/// update inits the idle state. Its ambient sound is the client's.
pub(in crate::ai) fn exit_move_to_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    remember_attack_move(list, object, module);
    ending_move(ai_mut(list, object, module));
    enter_idle(list, ctx, object, module);
}

/// Note the fields the machine's `AIAttackMoveToState` object keeps while
/// it is the current state, for its next entry.
pub(crate) fn remember_attack_move(list: &mut ObjectList, object: usize, module: usize) {
    let Some(machine) = ai_mut(list, object, module).machine.as_mut() else {
        return;
    };
    if let AiStateId::AttackMoveTo(state) = &machine.state {
        machine.attack_move_instance = Some((
            state.move_to.path_goal_position,
            state.move_to.blocked_repath_timestamp,
            state.move_to.path_timestamp,
        ));
    }
}

/// The current state's `onExit` as `AIStateMachine::clear` calls it: a
/// move ends. A dead unit's machine is not ported. A temporary move, or
/// move out of the way, stays, as it does in the retail game, updating in
/// place of the state that follows until it ends.
pub(crate) fn exit_state_to_clear(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    remember_attack_move(list, object, module);
    let state = ai_mut(list, object, module);
    let machine = state.machine.as_ref().expect("a machine");
    if machine.temporary.as_ref().is_some_and(|t| t.busy) {
        state.machine.as_mut().expect("a machine").temporary = None;
    }
    let machine = state.machine.as_ref().expect("a machine");
    match machine.state {
        AiStateId::Idle | AiStateId::Busy | AiStateId::Stateless => Ok(()),
        // `StateMachine::clear` calls the current state's `onExit`; the
        // hacker states then leave the machine in its idle state.
        AiStateId::HackInternetUnpacking { .. } => {
            crate::ai::hack::exit_unpacking(list, object);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::HackInternet { .. } => {
            crate::ai::hack::exit_hack(list, object);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::HackInternetPacking { .. } => {
            crate::ai::hack::exit_packing(list, object);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::ChinookMoveToBuilding(_) => {
            crate::ai::combat_drop::exit_move_to_building(list, object, module);
            Ok(())
        }
        AiStateId::ChinookCombatDrop(_) => {
            crate::ai::combat_drop::exit_combat_drop(list, ctx, object, module)
        }
        AiStateId::Rappel(_) => {
            crate::ai::combat_drop::exit_rappel(list, object, module);
            Ok(())
        }
        AiStateId::Exit { .. } | AiStateId::Face { .. } => {
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::FollowPath(_) => {
            exit_follow_path(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Attack(_) => {
            crate::ai::attack::exit_attack(list, ctx, object, module)?;
            let state = ai_mut(list, object, module);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        // `AIMoveAndTightenState` has no `onExit` of its own.
        AiStateId::MoveTo(_) | AiStateId::MoveAndTighten(_) => {
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Hunt(_) => {
            crate::ai::hunt::on_exit(list, ctx, object, module)?;
            let state = ai_mut(list, object, module);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Guard(_) => {
            crate::ai::guard::on_exit(list, ctx, object, module)?;
            let state = ai_mut(list, object, module);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::AttackMoveTo(ref attack_move) => {
            // `AIAttackMoveToState::onExit`: the attack sub-machine goes to
            // its idle state, drawing its offset (an attack already ending
            // drew when it did).
            if attack_move.attack.is_some() {
                crate::ai::attack::exit_attack_of_attack_move(list, ctx, object, module)?;
            } else {
                crate::ai::enter_attack_idle(
                    list,
                    ctx,
                    object,
                    module,
                    crate::module::AttackIdleMachine::AttackMove,
                );
            }
            let state = ai_mut(list, object, module);
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::ReturningForLanding(_)
        | AiStateId::ReturnToDeadAirfield(_)
        | AiStateId::CirclingDeadAirfield { .. }
        | AiStateId::AwaitingRunway { .. }
        | AiStateId::JetFlight(_)
        | AiStateId::HeliFlight(_)
        | AiStateId::Taxi(_)
        | AiStateId::PauseBeforeTakeoff(_)
        | AiStateId::ParkOrient
        | AiStateId::ReloadAmmo { .. } => {
            crate::ai::jet::on_exit(list, ctx, object, module)?;
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::FollowWaypointPath(ref follow) => {
            // `AIAttackFollowWaypointPathState::onExit` puts its attack
            // sub-machine in idle whenever the path state had one. Its
            // attack state already drew if it was attacking.
            if follow.attack.is_some() {
                crate::ai::attack::exit_attack_of_attack_move(list, ctx, object, module)?;
            } else if follow.attack_follow {
                let which = if follow.as_group {
                    crate::module::AttackIdleMachine::FollowTeam
                } else {
                    crate::module::AttackIdleMachine::FollowIndividuals
                };
                crate::ai::enter_attack_idle(list, ctx, object, module, which);
            }
            // `StateMachine::clear` calls the state's `onExit` only; it does
            // not enter the main AI_IDLE (that draw belongs to a real
            // transition). Keep the port's Idle placeholder without
            // `enter_idle`'s mood check and idle-offset draw.
            end_follow_waypoint_path(list, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Wander(_) => {
            end_follow_waypoint_path(list, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::ChinookFlight { .. } => {
            crate::ai::chinook::exit_flight(list, ctx, object, module)?;
            enter_idle(list, ctx, object, module);
            Ok(())
        }
        // `AIMoveAndEvacuateState` and `AIMoveAndDeleteState` lock the
        // machine for their run, so `StateMachine::clear` refuses and
        // neither state's `onExit` runs. A command checks the lock before
        // it clears the machine (see [`locked_into_reinforcement_run`]).
        AiStateId::MoveAndEvacuate(_) | AiStateId::MoveAndDelete(_) => Ok(()),
        // `StateMachine::clear` runs only `onExit`: `AIInternalMoveToState::
        // onExit` ends the move (and the repulsor flight's clears
        // `MODELCONDITION_PANICKING`, which the port derives from the
        // state); the machine does not enter AI_IDLE, so no idle sleep
        // offset is drawn (`reference/ea-AIStates.cpp:2336-2344`,
        // `:4334-4345`, `:4738-4741`, `ea-StateMachine.cpp:351-370`). A
        // panicking civilian killed on GC_DemolitionGeneral's frame 207 drew
        // one.
        AiStateId::WanderInPlace(_) | AiStateId::MoveAwayFromRepulsors(_) => {
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::FollowWaypointExact(_) => {
            crate::ai::wander::exit_follow_exact(list, ctx, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Enter(_) => {
            // `StateMachine::clear` runs `AIEnterState::onExit` only: the
            // enter ends, but the machine does not enter its idle state
            // (which would draw an idle sleep offset before, say, a
            // hacker's unpack variation).
            clear_enter(state);
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Dock(_) => {
            // `StateMachine::clear` runs `AIDockState::onExit` only; it does
            // not enter the idle state, which would draw an idle sleep
            // offset (`reference/ea-AIStates.cpp:6133-6152`). The command
            // that cleared the machine sets the next state.
            crate::ai::docking::exit_dock_on_exit(list, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        // `AIDeadState::onExit` only clears `MODELCONDITION_DYING`
        // (`reference/ea-AIStates.cpp:1542-1546`).
        AiStateId::Dead => {
            list.objects[object].module_conditions &= !crate::art::condition_bit("DYING");
            Ok(())
        }
    }
}

/// `AIUpdateInterface::friend_endingMove`.
pub(in crate::ai) fn ending_move(ai: &mut crate::module::AiState) {
    ai.movement_complete = true;
    ai.is_moving = false;
}

/// `internalSetState(AI_IDLE)` with `AIIdleState::onEnter`; see
/// [`exit_move_to_idle`].
pub(in crate::ai) fn enter_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let now = ctx.frame;
    let offset = ctx.random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
    crate::trace_obj!(now, list.objects[object].id, "enter idle offset {offset}");
    let force_idle_frames = ctx.force_idle_frames;
    let ai = ai_mut(list, object, module);
    ai.reset_next_mood_check_time(now, force_idle_frames);
    let machine = ai.machine.as_mut().expect("a machine");
    machine.sleep_till = 0;
    machine.state = AiStateId::Idle;
    machine.idle_inited = true;
    machine.idle_initial_sleep_offset = offset as u16;
}

/// Whether a move would become an attack move
/// (`getMoodMatrixActionAdjustment(MM_Action_Move)`'s
/// `MAA_Action_To_AttackMove`): a computer player's alert or aggressive
/// unit, but a mob member.
pub(super) fn move_becomes_attack_move(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    let mob_member = kind_of!(thing, "INFANTRY") && kind_of!(thing, "IGNORED_IN_GUI");
    let attitude = ai(list, object, module).attitude;
    !mob_member
        && is_computer_controlled(list, ctx, object)
        && (attitude == AI_ALERT || attitude == AI_AGGRESSIVE)
}
