// Based on EA's AIStates.cpp and AIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIMoveAndEvacuateState` and `AIMoveAndDeleteState`: a transport bringing a
//! reinforcement team, which it lets out where it arrives, the team becoming
//! active; then, if it was to leave, going back where it came from to vanish.
//! Other transports' states lock the machine, and an order given meanwhile
//! stops the map by name. A Chinook instead runs its own `MOVE_TO_AND_EVAC`,
//! `LAND_AND_EVAC`, `EVAC_AND_TAKEOFF` sequence and, to leave,
//! `TAKEOFF_AND_EXIT` then `HEAD_OFF_MAP`; those are ordinary unlocked states,
//! so a command ends them (`end_chinook_leg_for_command`).

use super::ai_mut;
use super::chinook::{
    begin_flight, clear_evac_markers, mark_evac, set_flight_state, EVAC_EXIT_MARKER,
};
use super::deliver::ai_exit;
use super::moving::{
    ai_move_to_position, clear_for_command, ending_move, enter_idle, internal_move_status,
    internal_on_enter, machine, new_move_to, wake_up_now, MoveStatus,
};
use crate::contain::contained_items;
use crate::game_logic::is_kind_of;
use crate::locomotor::ALLOW_INVALID_POSITION;
use crate::module::{
    AiCommand, AiStateId, ChinookFlightStatus, CommandSource, MoveAndDeleteState,
    MoveAndEvacuateState,
};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID, LAYER_GROUND};
use crate::terrain::ground_height;
use iron_dunes_map::map_object::MAP_XY_FACTOR;
use std::io;

/// `OBJECT_STATUS_RIDER8`, which `ChinookHeadOffMapState` sets so the move
/// does not adjust its destination.
const OBJECT_STATUS_RIDER8: u128 = 1 << 37;

/// `ChinookAIUpdate.cpp`'s `THRESH` and `THRESH_SQR`.
const THRESH_SQR: f32 = 3.0 * 3.0;

/// `calcDistSqr`.
fn dist_sqr(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [0, 1, 2].map(|i| a[i] - b[i]);
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

/// `aiMoveToAndEvacuate` or `aiMoveToAndEvacuateAndExit` as a script gives it,
/// the private call and the state's `onEnter`. A Chinook takes its own state
/// machine sequence; anything else keeps `AIMoveAndEvacuateState`.
pub fn ai_move_to_and_evacuate(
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
        return chinook_move_to_and_evacuate(list, ctx, object, module, destination, and_exit);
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

/// `ChinookAIUpdate::aiDoCommand` for `AICMD_MOVE_TO_POSITION_AND_EVACUATE`
/// and `_AND_EXIT`: landed farther than three units, it takes off first and
/// keeps the command pending; otherwise it enters `MOVE_TO_AND_EVAC` and the
/// machine records the origin `MOVE_TO_AND_EVAC_AND_EXIT_INIT` keeps.
fn chinook_move_to_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    and_exit: bool,
) -> io::Result<()> {
    let origin = list.objects[object].position;
    let status = super::ai(list, object, module).chinook.expect("a Chinook");
    // `aiDoCommand` keeps the command pending through an in-progress take-off,
    // landing or rappel; that deferred evacuation order is not ported.
    if matches!(
        status,
        ChinookFlightStatus::TakingOff
            | ChinookFlightStatus::Landing
            | ChinookFlightStatus::DoingCombatDrop
    ) {
        return Err(super::unsupported(
            "a Chinook ordered to move to and evacuate while taking off, landing or dropping is not ported",
        ));
    }
    if status == ChinookFlightStatus::Landed && dist_sqr(origin, destination) > THRESH_SQR {
        // "gotta take off first!" The pending command is a move to the
        // destination; `chinook_pending` carries it until the take-off ends.
        set_flight_state(list, ctx, object, module, false)?;
        let id = list.objects[object].id;
        let m = machine(list, object, module);
        m.goal_position = origin;
        m.goal_object = if and_exit { EVAC_EXIT_MARKER } else { id };
        m.goal_path = vec![destination];
        ai_mut(list, object, module).chinook_pending =
            Some((AiCommand::MoveTo(destination), CommandSource::Script));
        return Ok(());
    }
    start_chinook_move_and_evacuate(list, ctx, object, module, destination, origin, and_exit)
}

/// `MOVE_TO_AND_EVAC`'s `onEnter`: `AIMoveToState` moving to the destination.
/// `setMyState` used `CMD_FROM_AI`, and the move adjusts its destination.
fn start_chinook_move_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    origin: [f32; 3],
    and_exit: bool,
) -> io::Result<()> {
    // A second evacuation order replaces the run under way, as `setMyState`
    // clears a machine that is not locked.
    end_chinook_leg_for_command(list, object, module);
    clear_for_command(list, ctx, object, module, CommandSource::Ai)?;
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

/// A take-off-first evacuation run, now airborne: the pending command's
/// destination and the origin kept in the machine's goal fields.
pub(super) fn resume_chinook_move_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    origin: [f32; 3],
    and_exit: bool,
) -> io::Result<()> {
    start_chinook_move_and_evacuate(list, ctx, object, module, destination, origin, and_exit)
}

/// `AIMoveAndEvacuateState::update`: on arrival, or failing to, its riders are
/// told to leave and its team becomes active. A Chinook instead lands, lets
/// everyone out at once and takes off.
pub(super) fn update_move_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if super::ai(list, object, module).chinook.is_some() {
        return update_chinook_move_and_evacuate(list, ctx, object, module);
    }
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

/// `MOVE_TO_AND_EVAC`'s `AIMoveToState::update` ending: a failure goes idle,
/// an arrival enters `LAND_AND_EVAC`, which begins the landing flight.
fn update_chinook_move_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let dead = list.objects[object].effectively_dead;
    if !dead {
        match internal_move_status(list, ctx, object, module)? {
            MoveStatus::Continue => return Ok(()),
            MoveStatus::Arrived => {}
            MoveStatus::Failed => {
                ending_move(ai_mut(list, object, module));
                clear_evac_markers(list, object, module);
                enter_idle(list, ctx, object, module);
                return Ok(());
            }
        }
    }
    let dead = dead || list.objects[object].effectively_dead;
    let AiStateId::MoveAndEvacuate(state) = &machine(list, object, module).state else {
        unreachable!("a move and evacuate state");
    };
    let (origin, and_exit) = (state.origin, state.and_exit);
    ending_move(ai_mut(list, object, module));
    if dead {
        clear_evac_markers(list, object, module);
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    // `LAND_AND_EVAC`: `ChinookTakeoffOrLandingState` with landing set. Its
    // goal position keeps the origin `HEAD_OFF_MAP` returns to.
    begin_flight(list, ctx, object, module, true)?;
    mark_evac(list, object, module, origin, and_exit);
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

/// `ChinookHeadOffMapState::onEnter`: back to the recorded creation position,
/// allowed off the map. The move is a temporary one, as `aiMoveToPosition`
/// gives a unit that is not idle; it runs in place of the state's update,
/// which only checks the off-map extent.
pub(super) fn enter_chinook_head_off_map(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    origin: [f32; 3],
) -> io::Result<()> {
    // The move-to is the temporary state's; this one only holds the machine.
    let move_to = new_move_to(list, object, module, origin, false);
    let m = machine(list, object, module);
    m.goal_position = origin;
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    m.sleep_till = 0;
    // `setStatus(OBJECT_STATUS_RIDER8)` before the move, then
    // `setAllowInvalidPosition(true)` after it, as the original does.
    list.objects[object].status |= OBJECT_STATUS_RIDER8;
    // The flight state is still current here, so `aiMoveToPosition` sets a
    // temporary move instead of clearing the machine; `HEAD_OFF_MAP` itself
    // has no move update to drive it.
    ai_move_to_position(list, ctx, object, module, origin, CommandSource::Ai)?;
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.state = AiStateId::MoveAndDelete(Box::new(MoveAndDeleteState {
        move_to,
        append_goal_position: false,
    }));
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= ALLOW_INVALID_POSITION;
    }
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIStateMachine::clear` of a Chinook's evacuation legs when a command
/// passes through: EA's `MOVE_TO_AND_EVAC` is an `AIMoveToState` and
/// `HEAD_OFF_MAP` is a `ChinookHeadOffMapState`, neither of which locks the
/// machine. The locking `AIMoveAndEvacuateState`/`AIMoveAndDeleteState` are
/// other transports' and are not touched.
pub(super) fn end_chinook_leg_for_command(list: &mut ObjectList, object: usize, module: usize) {
    enum Leg {
        Evac,
        HeadOff,
    }
    let leg = match super::ai(list, object, module)
        .machine
        .as_ref()
        .map(|m| &m.state)
    {
        Some(AiStateId::MoveAndEvacuate(_)) => Some(Leg::Evac),
        Some(AiStateId::MoveAndDelete(_)) => Some(Leg::HeadOff),
        _ => None,
    };
    let Some(leg) = leg else {
        return;
    };
    if matches!(leg, Leg::HeadOff) {
        list.objects[object].status &= !OBJECT_STATUS_RIDER8;
    }
    let state = ai_mut(list, object, module);
    if matches!(leg, Leg::HeadOff) {
        if let Some(current) = state.current_locomotor {
            state.locomotor_set.locomotors[current].flags &= !ALLOW_INVALID_POSITION;
        }
    }
    // `AIInternalMoveToState::onExit` ends either leg's move.
    ending_move(state);
    let m = state.machine.as_mut().expect("a machine");
    m.state = AiStateId::Idle;
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
}

/// `AIMoveAndDeleteState::update`: it may leave the map, the goal is added to
/// the path once it has one, and it ends by destroying the unit. A Chinook's
/// is `HEAD_OFF_MAP`: a temporary move back to its creation position, and
/// destruction once outside the map's extent including its border.
pub(super) fn update_move_and_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if super::ai(list, object, module).chinook.is_some() {
        if is_off_map(list, ctx, object) {
            list.objects[object].status &= !OBJECT_STATUS_RIDER8;
            // Its success state is `AI_IDLE`, as with any other state, before
            // the object leaves the destroy list.
            exit_move_and_delete(list, ctx, object, module);
            return crate::destroy::destroy_object(list, ctx, object);
        }
        // `ChinookHeadOffMapState::update` has no death check; a killed one
        // still on the map goes on only to be cleared to `AI_DEAD`.
        if list.objects[object].effectively_dead {
            list.objects[object].status &= !OBJECT_STATUS_RIDER8;
            exit_move_and_delete(list, ctx, object, module);
        }
        return Ok(());
    }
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

/// `W3DTerrainLogic::getExtentIncludingBorder` and `isOffMap`: outside the
/// height map's extent with its border.
fn is_off_map(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let [x, y, _] = list.objects[object].position;
    let Some(map) = ctx.terrain.map(|t| &t.height_map) else {
        return false;
    };
    let border = map.border_size as f32 * MAP_XY_FACTOR;
    let lo = [-border, -border];
    let hi = [
        map.width as f32 * MAP_XY_FACTOR - border,
        map.height as f32 * MAP_XY_FACTOR - border,
    ];
    !(lo[0] < x && x < hi[0] && lo[1] < y && y < hi[1])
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
