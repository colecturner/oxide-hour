// Based on EA's AIDock.cpp and AIStates.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AI_DOCK`: `AIDockState` and the `AIDockMachine` it runs. A unit
//! approaches a dock, waits its turn, moves in to the dock, acts there,
//! and leaves by the exit. The sub-machine's lock only stops others
//! setting its state, which nothing does. Neither supply dock wants a
//! rally point, so for them the last state ends at once; a repair dock
//! sends the unit on to its exit's rally point, if it has one.

use super::moving::{
    ending_move, enter_idle, internal_move_status, internal_on_enter, machine, new_move_to,
    wake_up_now, MoveStatus, LOGICFRAMES_PER_SECOND,
};
use super::{ai, ai_mut};
use crate::dock::{
    action, action_delay, advance_approach_position, cancel_dock, dock, dock_module, dock_mut,
    inner_position, on_dock_reached, on_enter_reached, on_exit_reached, reserve_approach_position,
};
use crate::game_logic::is_kind_of;
use crate::module::AiCommand;
use crate::module::{AiStateId, CommandSource, DockStage, DockState};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};

use std::io;

/// `StateReturnType`, of those a dock's state returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Continue,
    Success,
    Failure,
}

/// Where a state goes on success or failure, or which way the machine
/// exits.
#[derive(Clone, Copy)]
enum Next {
    Stage(DockStage),
    Exit(Status),
}

fn on_success(stage: DockStage) -> Next {
    Next::Stage(match stage {
        DockStage::Approach | DockStage::AdvancePosition => DockStage::WaitForClearance,
        DockStage::WaitForClearance => DockStage::MoveToEntry,
        DockStage::MoveToEntry => DockStage::MoveToDock,
        DockStage::MoveToDock => DockStage::ProcessDock,
        DockStage::ProcessDock => DockStage::MoveToExit,
        DockStage::MoveToExit => DockStage::MoveToRally,
        DockStage::MoveToRally => return Next::Exit(Status::Success),
    })
}

fn on_failure(stage: DockStage) -> Next {
    match stage {
        DockStage::MoveToEntry | DockStage::MoveToDock | DockStage::ProcessDock => {
            Next::Stage(DockStage::MoveToExit)
        }
        _ => Next::Exit(Status::Failure),
    }
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut DockState {
    match &mut machine(list, object, module).state {
        AiStateId::Dock(state) => state,
        _ => unreachable!("a dock state"),
    }
}

fn state(list: &ObjectList, object: usize, module: usize) -> &DockState {
    match &ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine")
        .state
    {
        AiStateId::Dock(state) => state,
        _ => unreachable!("a dock state"),
    }
}

/// `getMachineGoalObject` and its `getDockUpdateInterface`.
fn goal_dock(list: &ObjectList, object: usize, module: usize) -> Option<(usize, usize)> {
    let goal = list.find(state(list, object, module).goal)?;
    Some((goal, dock_module(list, goal)?))
}

/// `AIUpdateInterface::aiDock`, through `aiDoCommand` and `privateDock`:
/// the dead, a computer's sleeping units and a module forbidding player
/// commands do not listen, the subclasses' `aiDoCommand` overrides see the
/// command next, an immobile or disabled object stays, and a unit busy with
/// something else leaves it. Once a jet's command reaches the base class
/// (a parked jet takes off first), it docks as any mobile unit does;
/// `JetAIUpdate::aiDoCommand` has no dock special case.
/// `AIDockState::onEnter` ignores the dock as an obstacle, and starts the
/// sub-machine with the approach.
pub fn ai_dock(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    if !super::combat_drop::allowed_to_respond_to_ai_commands(list, ctx, object, module, source) {
        return Ok(());
    }
    // The overrides see `AICMD_DOCK` first: a Chinook on the ground takes
    // off before it docks (`ChinookAIUpdate.cpp:1328-1340`), a parked jet
    // keeps it for after its take-off, a player's dock cancels a worker's
    // task, and one from outside the AI resets an assault transport.
    let goal_id = list.objects[goal].id;
    if super::jet::intercept_command(list, ctx, object, module, AiCommand::Dock(goal_id), source)? {
        return Ok(());
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let mobile = !(is_kind_of(thing, "IMMOBILE") || o.disabled_mask != 0);
    // SupplyTruckAIUpdate::privateDock and WorkerAIUpdate::privateDock call
    // the base class first, which returns for an immobile or disabled
    // object, and then remember a player's dock anyway.
    if source == CommandSource::Player && ai(list, object, module).supply_truck.is_some() {
        ai_mut(list, object, module).preferred_dock = goal_id;
    }
    if !mobile {
        return Ok(());
    }
    if !crate::ai::is_idle_now(list, object, module) {
        super::moving::exit_state_to_clear(list, ctx, object, module)?;
    }
    let goal_position = list.objects[goal].position;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    // setGoalObject: the machine's goal position follows it.
    m.goal_position = goal_position;
    let ai_state = ai_mut(list, object, module);
    ai_state.last_command_source = source;
    ai_state.ignore_obstacle = goal_id;
    let move_to = new_move_to(list, object, module, goal_position, true);
    machine(list, object, module).state = AiStateId::Dock(Box::new(DockState {
        stage: DockStage::Approach,
        goal: goal_id,
        approach_position: -1,
        move_to,
        enter_frame: 0,
        next_dock_action_frame: 0,
        drone: INVALID_ID,
    }));
    let status = set_stage(list, ctx, object, module, DockStage::Approach)?;
    if status != Status::Continue {
        exit_dock_state(list, ctx, object, module);
    }
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIDockState::update`: the unit may path through units while it docks,
/// and the sub-machine runs, its ending taking the unit to idle.
pub(crate) fn update_dock(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    ai_mut(list, object, module).set_can_path_through_units(true);
    let status = update_stage(list, ctx, object, module)?;
    if check_transitions(list, ctx, object, module, status)? != Status::Continue {
        exit_dock_state(list, ctx, object, module);
    }
    Ok(())
}

/// The machine going to `AI_IDLE`, with `AIDockState::onExit`: the dock
/// machine's halt says goodbye to the dock (no state's exit runs), and the
/// unit no longer paths through units or ignores an obstacle.
pub(super) fn exit_dock_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    exit_dock_on_exit(list, object, module);
    enter_idle(list, ctx, object, module);
}

/// `AIDockState::onExit` alone, as `StateMachine::clear` calls it: the dock
/// is released and the flags cleared, but the idle state is not entered and
/// draws no sleep offset. `clear` leaves the machine stateless until the
/// command that cleared it sets its new state.
pub(super) fn exit_dock_on_exit(list: &mut ObjectList, object: usize, module: usize) {
    if let Some((goal, dock_at)) = goal_dock(list, object, module) {
        cancel_dock(list, goal, dock_at, object);
    }
    let ai_state = ai_mut(list, object, module);
    ai_state.can_path_through_units = false;
    ai_state.ignore_obstacle = INVALID_ID;
}

/// `~AIDockState`, as a docking unit is deleted: `~AIUpdateInterface`
/// halts the AI machine, so no state's `onExit` runs, but deleting the
/// dock state halts its dock machine, and `AIDockMachine::halt` says
/// goodbye to the dock (`reference/ea-AIUpdate.cpp:640-661`,
/// `AIStates.cpp:6030-6036` and `AIDock.cpp:70-86` in the EA checkout).
/// Without it a unit removed before its AI saw its death would keep its
/// queue place, and as the dock's active docker hold it shut.
pub(crate) fn on_delete_instance(list: &mut ObjectList, object: usize) {
    let Some(module) = crate::pathfind::ai_module(list, object) else {
        return;
    };
    let docking = ai(list, object, module)
        .machine
        .as_ref()
        .is_some_and(|m| matches!(m.state, AiStateId::Dock(_)));
    if !docking {
        return;
    }
    if let Some((goal, dock_at)) = goal_dock(list, object, module) {
        cancel_dock(list, goal, dock_at, object);
    }
}

/// `StateMachine::internalSetState` with `friend_checkForTransitions`.
fn set_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    stage: DockStage,
) -> io::Result<Status> {
    state_mut(list, object, module).stage = stage;
    let status = enter_stage(list, ctx, object, module, stage)?;
    check_transitions(list, ctx, object, module, status)
}

/// `friend_checkForTransitions`: a success or failure goes where the state
/// says, leaving it first; waiting, a unit that can move up in the queue
/// does.
fn check_transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    status: Status,
) -> io::Result<Status> {
    let stage = state(list, object, module).stage;
    let next = match status {
        Status::Success => on_success(stage),
        Status::Failure => on_failure(stage),
        Status::Continue => {
            if stage != DockStage::WaitForClearance || !able_to_advance(list, object, module) {
                return Ok(Status::Continue);
            }
            Next::Stage(DockStage::AdvancePosition)
        }
    };
    exit_stage(list, object, module, stage);
    match next {
        Next::Stage(stage) => set_stage(list, ctx, object, module, stage),
        Next::Exit(status) => Ok(status),
    }
}

/// `AIDockMachine::ableToAdvance`.
fn able_to_advance(list: &ObjectList, object: usize, module: usize) -> bool {
    let Some((goal, dock_at)) = goal_dock(list, object, module) else {
        return false;
    };
    let index = state(list, object, module).approach_position;
    dock(list, goal, dock_at).is_clear_to_advance(list.objects[object].id, index)
}

/// `AIInternalMoveToState::onEnter`, on the state's goal.
fn start_move(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: [f32; 3],
    adjusts: bool,
) -> io::Result<Status> {
    let mut move_to = new_move_to(list, object, module, goal, adjusts);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    state_mut(list, object, module).move_to = move_to;
    Ok(Status::Continue)
}

/// Each state's `onEnter`. A closed dock (none closes yet) cancels and
/// fails where the original says.
fn enter_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    stage: DockStage,
) -> io::Result<Status> {
    let Some((goal, dock_at)) = goal_dock(list, object, module) else {
        if stage == DockStage::WaitForClearance {
            state_mut(list, object, module).enter_frame = ctx.frame;
            return Ok(Status::Continue);
        }
        return Ok(Status::Failure);
    };
    let open = dock(list, goal, dock_at).dock_open;
    let closes = matches!(
        stage,
        DockStage::Approach
            | DockStage::AdvancePosition
            | DockStage::MoveToEntry
            | DockStage::MoveToDock
    );
    if closes && !open {
        cancel_dock(list, goal, dock_at, object);
        return Ok(Status::Failure);
    }
    let passthrough = passthrough(list, ctx, goal, dock_at);
    let goal_id = list.objects[goal].id;
    match stage {
        DockStage::Approach | DockStage::AdvancePosition => {
            let reserved = if stage == DockStage::Approach {
                reserve_approach_position(list, ctx, goal, dock_at, object)?
            } else {
                let index = state(list, object, module).approach_position;
                advance_approach_position(list, ctx, goal, dock_at, object, index)?
            };
            let Some((position, index)) = reserved else {
                return Ok(Status::Failure);
            };
            state_mut(list, object, module).approach_position = index;
            ai_mut(list, object, module).ignore_obstacle = INVALID_ID;
            start_move(list, ctx, object, module, position, true)
        }
        DockStage::WaitForClearance => {
            state_mut(list, object, module).enter_frame = ctx.frame;
            Ok(Status::Continue)
        }
        DockStage::MoveToEntry => {
            if passthrough {
                ai_mut(list, object, module).ignore_obstacle = goal_id;
            }
            let position = inner_position(list, ctx, goal, dock_at, object, |d| d.enter_position)?;
            state_mut(list, object, module).approach_position = -1;
            start_move(list, ctx, object, module, position, true)
        }
        DockStage::MoveToDock => {
            let position = inner_position(list, ctx, goal, dock_at, object, |d| d.dock_position)?;
            if passthrough {
                ai_mut(list, object, module).ignore_obstacle = goal_id;
            }
            start_move(list, ctx, object, module, position, !passthrough)
        }
        DockStage::ProcessDock => {
            set_next_dock_action_frame(list, ctx, object, module, goal, dock_at);
            Ok(Status::Continue)
        }
        DockStage::MoveToExit => {
            let position = inner_position(list, ctx, goal, dock_at, object, |d| d.exit_position)?;
            if passthrough {
                ai_mut(list, object, module).ignore_obstacle = goal_id;
            }
            start_move(list, ctx, object, module, position, !passthrough)
        }
        // AIDock.cpp:773-799: isRallyPointAfterDockType is false for a
        // supply dock and true for a repair dock, which sends the unit on
        // to its exit's rally point, when it has one.
        DockStage::MoveToRally => {
            if !dock(list, goal, dock_at).is_repair {
                return Ok(Status::Success);
            }
            match crate::parking_place::get_rally_point(list, ctx, goal) {
                Some(rally) => start_move(list, ctx, object, module, rally, true),
                None => Ok(Status::Success),
            }
        }
    }
}

/// `isAllowPassthroughType`.
fn passthrough(list: &ObjectList, ctx: &NewObjectContext<'_>, goal: usize, dock_at: usize) -> bool {
    use iron_dunes_data::module::ModuleData;
    match crate::upgrade::module_data(list, ctx, goal, dock_at) {
        Some(ModuleData::SupplyWarehouseDockUpdate(d)) => d.dock.is_allow_passthrough,
        Some(ModuleData::SupplyCenterDockUpdate(d)) => d.dock.is_allow_passthrough,
        Some(ModuleData::RepairDockUpdate(d)) => d.dock.is_allow_passthrough,
        _ => unreachable!("a ported dock"),
    }
}

/// `AIDockProcessDockState::setNextDockActionFrame`: a supply truck's
/// delay for the dock (`SupplyTruckAIUpdate::getActionDelayForDock`, none
/// at a dock neither warehouse nor center), else none.
fn set_next_dock_action_frame(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    dock_at: usize,
) {
    let state = dock(list, goal, dock_at);
    let delay = if state.is_repair {
        0
    } else {
        action_delay(list, ctx, object, module, state.is_warehouse)
    };
    state_mut(list, object, module).next_dock_action_frame = ctx.frame + delay;
}

/// Each state's `update`. The moves fail with no goal left, or (moving to
/// the dock) with a closed dock, and otherwise update
/// (`AIInternalMoveToState::update`).
fn update_stage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Status> {
    let stage = state(list, object, module).stage;
    // AIDock.cpp:803-809: the rally move is fine with the loss of its goal.
    if stage == DockStage::MoveToRally {
        return Ok(match internal_move_status(list, ctx, object, module)? {
            MoveStatus::Continue => Status::Continue,
            MoveStatus::Arrived => Status::Success,
            MoveStatus::Failed => Status::Failure,
        });
    }
    let found = goal_dock(list, object, module);
    let Some((goal, dock_at)) = found else {
        return Ok(Status::Failure);
    };
    match stage {
        DockStage::WaitForClearance => {
            let dock_state = dock(list, goal, dock_at);
            if !dock_state.dock_open {
                cancel_dock(list, goal, dock_at, object);
                return Ok(Status::Failure);
            }
            if dock_state.active_docker == list.objects[object].id {
                return Ok(Status::Success);
            }
            let enter_frame = state(list, object, module).enter_frame;
            if enter_frame + 30 * LOGICFRAMES_PER_SECOND < ctx.frame {
                return Ok(Status::Failure);
            }
            Ok(Status::Continue)
        }
        DockStage::ProcessDock => {
            if ctx.frame < state(list, object, module).next_dock_action_frame {
                return Ok(Status::Continue);
            }
            set_next_dock_action_frame(list, ctx, object, module, goal, dock_at);
            let drone = find_my_drone(list, ctx, object, module);
            if !dock(list, goal, dock_at).dock_open
                || !action(list, ctx, goal, dock_at, object, module, drone)?
            {
                return Ok(Status::Success);
            }
            Ok(Status::Continue)
        }
        DockStage::MoveToRally => unreachable!("updated above"),
        _ => {
            if stage == DockStage::MoveToDock && !dock(list, goal, dock_at).dock_open {
                return Ok(Status::Failure);
            }
            Ok(match internal_move_status(list, ctx, object, module)? {
                MoveStatus::Continue => Status::Continue,
                MoveStatus::Arrived => Status::Success,
                MoveStatus::Failed => Status::Failure,
            })
        }
    }
}

/// `AIDockProcessDockState::findMyDrone` (`AIDock.cpp:662-691`): the
/// cached drone while it lives, else the first of the controlling
/// player's drones this unit produced, cached.
fn find_my_drone(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<usize> {
    if let Some(drone) = list.find(state(list, object, module).drone) {
        return Some(drone);
    }
    let me = list.objects[object].id;
    let player = crate::upgrade::controlling_player(list, ctx, object);
    let drone = crate::script_conditions::player_objects(ctx, player)
        .into_iter()
        .find(|&o| {
            list.objects[o].producer == me
                && is_kind_of(&ctx.things.templates[list.objects[o].template], "DRONE")
        })?;
    state_mut(list, object, module).drone = list.objects[drone].id;
    Some(drone)
}

/// Each state's `onExit` in the normal way, with
/// `AIInternalMoveToState::onExit` (`friend_endingMove`) after a move's:
/// the dock hears of a move's end, or a closed dock of the unit's going.
fn exit_stage(list: &mut ObjectList, object: usize, module: usize, stage: DockStage) {
    let found = goal_dock(list, object, module);
    if let Some((goal, dock_at)) = found {
        let open = dock(list, goal, dock_at).dock_open;
        let id = list.objects[object].id;
        match stage {
            DockStage::Approach | DockStage::AdvancePosition => {
                if open {
                    dock_mut(list, goal, dock_at).on_approach_reached(id);
                } else {
                    cancel_dock(list, goal, dock_at, object);
                }
            }
            DockStage::WaitForClearance if !open => cancel_dock(list, goal, dock_at, object),
            DockStage::MoveToEntry => {
                if open {
                    on_enter_reached(list, goal, dock_at, object);
                } else {
                    cancel_dock(list, goal, dock_at, object);
                }
            }
            DockStage::MoveToDock => {
                if open {
                    on_dock_reached(list, goal, object);
                } else {
                    cancel_dock(list, goal, dock_at, object);
                }
            }
            DockStage::MoveToExit => on_exit_reached(list, goal, dock_at, object),
            _ => {}
        }
    }
    // AIDockMoveToRallyState::onExit is the move's, even when its onEnter
    // found no rally point; ending a move twice changes nothing.
    if !matches!(stage, DockStage::WaitForClearance | DockStage::ProcessDock) {
        ending_move(ai_mut(list, object, module));
    }
}
