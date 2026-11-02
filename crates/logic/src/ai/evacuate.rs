// Based on EA's AIStates.cpp and AIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIMoveAndEvacuateState` and `AIMoveAndDeleteState`: a transport bringing a
//! reinforcement team, which it lets out where it arrives, the team becoming
//! active; then, if it was to leave, going back where it came from to vanish.
//! Both lock the machine, and an order given meanwhile stops the map by name.

use super::ai_mut;
use super::deliver::ai_exit;
use super::moving::{
    clear_for_command, ending_move, enter_idle, internal_move_status, internal_on_enter, machine,
    new_move_to, wake_up_now, MoveStatus,
};
use crate::contain::contained_items;
use crate::game_logic::is_kind_of;
use crate::locomotor::ALLOW_INVALID_POSITION;
use crate::module::{AiStateId, CommandSource, MoveAndDeleteState, MoveAndEvacuateState};
use crate::object::{NewObjectContext, ObjectList, LAYER_GROUND};
use crate::terrain::ground_height;
use std::io;

/// `aiMoveToAndEvacuate` or `aiMoveToAndEvacuateAndExit` as a script gives it,
/// the private call and the state's `onEnter`.
pub(crate) fn ai_move_to_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    and_exit: bool,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if is_kind_of(thing, "IMMOBILE") || list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    if super::ai(list, object, module).chinook.is_some() {
        return Err(super::unsupported(
            "a Chinook moving to land and evacuate is not ported",
        ));
    }
    clear_for_command(list, ctx, object, module, CommandSource::Script)?;
    let origin = list.objects[object].position;
    machine(list, object, module).goal_position = destination;
    let mut move_to = new_move_to(list, object, module, destination, true);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::MoveAndEvacuate(Box::new(MoveAndEvacuateState {
        move_to,
        origin,
        and_exit,
    }));
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIMoveAndEvacuateState::update`: on arrival, or failing to, its riders are
/// told to leave and its team becomes active.
pub(super) fn update_move_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let dead = list.objects[object].effectively_dead;
    if !dead && internal_move_status(list, ctx, object, module)? == MoveStatus::Continue {
        return Ok(());
    }
    let dead = dead || list.objects[object].effectively_dead;
    if !dead {
        if list.objects[object].disabled_mask & super::mood::DISABLED_SUBDUED == 0 {
            let riders = contained_items(list, object).map_or(Vec::new(), <[usize]>::to_vec);
            for rider in riders {
                if let Some(module) = crate::pathfind::ai_module(list, rider) {
                    ai_exit(list, ctx, rider, module)?;
                }
            }
        }
        let team = list.objects[object].team;
        ctx.teams.teams[team].set_active();
    }
    let AiStateId::MoveAndEvacuate(state) = &machine(list, object, module).state else {
        unreachable!("a move and evacuate state");
    };
    let (origin, and_exit) = (state.origin, state.and_exit);
    machine(list, object, module).goal_position = origin;
    ending_move(ai_mut(list, object, module));
    enter_idle(list, ctx, object, module);
    if and_exit {
        enter_move_and_delete(list, ctx, object, module, origin)?;
    }
    Ok(())
}

/// `AIMoveAndDeleteState::onEnter`.
fn enter_move_and_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: [f32; 3],
) -> io::Result<()> {
    let mut move_to = new_move_to(list, object, module, goal, false);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::MoveAndDelete(Box::new(MoveAndDeleteState {
        move_to,
        append_goal_position: true,
    }));
    Ok(())
}

/// `AIMoveAndDeleteState::update`: it may leave the map, the goal is added to
/// the path once it has one, and it ends by destroying the unit.
pub(super) fn update_move_and_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if list.objects[object].effectively_dead {
        exit_move_and_delete(list, ctx, object, module);
        return Ok(());
    }
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= ALLOW_INVALID_POSITION;
    }
    let AiStateId::MoveAndDelete(delete) = &machine(list, object, module).state else {
        unreachable!("a move and delete state");
    };
    if delete.append_goal_position {
        let mut goal = delete.move_to.goal_position;
        let state = ai_mut(list, object, module);
        if !state.waiting_for_path {
            if let Some(path) = &mut state.path {
                goal[2] = ground_height(ctx.terrain, goal[0], goal[1]);
                path.append_at_tail(goal, LAYER_GROUND);
                let AiStateId::MoveAndDelete(delete) = &mut machine(list, object, module).state
                else {
                    unreachable!("a move and delete state");
                };
                delete.append_goal_position = false;
            }
        }
    }
    if internal_move_status(list, ctx, object, module)? != MoveStatus::Continue {
        exit_move_and_delete(list, ctx, object, module);
        crate::destroy::destroy_object(list, ctx, object)?;
    }
    Ok(())
}

/// `AIMoveAndDeleteState::onExit`.
fn exit_move_and_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !ALLOW_INVALID_POSITION;
    }
    ending_move(state);
    enter_idle(list, ctx, object, module);
}
