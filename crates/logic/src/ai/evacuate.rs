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

use super::chinook::{begin_flight, clear_evac_markers, mark_evac, set_flight_state};
use super::deliver::ai_exit_from;
use super::moving::{
    ai_move_to_position, clear_for_command, ending_move, enter_idle, internal_move_status,
    internal_on_enter, machine, new_move_to, wake_up_now, MoveStatus,
};
use super::{ai, ai_mut};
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

/// Second `goal_path` entry of a pending evacuation that leaves. The machine's
/// goal object cannot carry it: a combat drop uses that field for the building
/// its remaining rappellers go into, and an evacuation run in progress uses it
/// for its own state. `goal_path` is otherwise empty during a flight or drop.
const EVAC_EXIT_PATH_MARKER: [f32; 3] = [f32::MAX; 3];

/// `aiMoveToAndEvacuate` or `aiMoveToAndEvacuateAndExit` through
/// `aiDoCommand`, the private call and the state's `onEnter`. A Chinook
/// takes its own state machine sequence; anything else keeps
/// `AIMoveAndEvacuateState`.
pub fn ai_move_to_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    and_exit: bool,
    source: CommandSource,
) -> io::Result<()> {
    // Both `aiDoCommand`s (AIUpdate.cpp:2631, ChinookAIUpdate.cpp:1299)
    // ignore the dead and sleeping first: a dying helicopter in a team
    // told to evacuate stays in its dead state.
    if !super::combat_drop::allowed_to_respond_to_ai_commands(list, ctx, object, module, source) {
        return Ok(());
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let chinook = super::ai(list, object, module).chinook.is_some();
    // `ChinookAIUpdate::aiDoCommand` handles this command itself, before the
    // base private call's `isMobile()` test, so a held combat-dropping Chinook
    // still stores it. Other transports go through `privateMoveToAndEvacuate`,
    // whose `isMobile()` is false while disabled.
    if is_kind_of(thing, "IMMOBILE") || (!chinook && list.objects[object].disabled_mask != 0) {
        return Ok(());
    }
    if chinook {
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
/// and `_AND_EXIT`: taking off, landing or combat dropping, it stores the
/// command pending and leaves the flight alone; landed farther than three
/// units, it takes off first and keeps the command pending; otherwise it
/// enters `MOVE_TO_AND_EVAC` and the machine records the origin
/// `MOVE_TO_AND_EVAC_AND_EXIT_INIT` keeps.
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
    // The original checks the flight status before the command switch, so no
    // `THRESH` test applies: the order waits for the flight leg to finish.
    if matches!(
        status,
        ChinookFlightStatus::TakingOff
            | ChinookFlightStatus::Landing
            | ChinookFlightStatus::DoingCombatDrop
    ) {
        store_pending_evac(list, object, module, destination, and_exit);
        return Ok(());
    }
    if status == ChinookFlightStatus::Landed && dist_sqr(origin, destination) > THRESH_SQR {
        // "gotta take off first!" The pending command is a move to the
        // destination; `chinook_pending` carries it until the take-off ends.
        set_flight_state(list, ctx, object, module, false)?;
        store_pending_evac(list, object, module, destination, and_exit);
        return Ok(());
    }
    start_chinook_move_and_evacuate(list, ctx, object, module, destination, origin, and_exit)
}

/// `AICommandParms::store` of a move-and-evacuate order that must wait. The
/// pending slot has only the command and its source; `goal_path` marks the
/// destination so the idle update knows to enter `MOVE_TO_AND_EVAC` rather
/// than run it as an ordinary move, with a second entry when `and_exit` sets
/// it. The machine's goal object and position are left alone: an in-progress
/// combat drop still needs its target there, and an evacuation run in
/// progress keeps its own marker and origin.
fn store_pending_evac(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    destination: [f32; 3],
    and_exit: bool,
) {
    machine(list, object, module).goal_path = if and_exit {
        vec![destination, EVAC_EXIT_PATH_MARKER]
    } else {
        vec![destination]
    };
    ai_mut(list, object, module).chinook_pending =
        Some((AiCommand::MoveTo(destination), CommandSource::Script));
}

/// The destination and `and_exit` of a pending evacuation order, if the
/// pending command is one: `goal_path` carries both, so the machine's goal
/// object and position stay whatever the state in progress needs.
pub(super) fn pending_evac(
    list: &ObjectList,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> Option<bool> {
    let m = ai(list, object, module).machine.as_ref()?;
    match m.goal_path.as_slice() {
        [goal] if *goal == destination => Some(false),
        [goal, marker] if *goal == destination && *marker == EVAC_EXIT_PATH_MARKER => Some(true),
        _ => None,
    }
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

/// A deferred evacuation order taken by the idle update: the original
/// reconstitutes its pending command and runs `aiDoCommand` again, so it
/// re-checks the flight status and distance and records the origin where the
/// evacuation state actually starts.
pub(super) fn resume_chinook_move_and_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    and_exit: bool,
) -> io::Result<()> {
    chinook_move_to_and_evacuate(list, ctx, object, module, destination, and_exit)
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
            let riders = crate::ai::group::rider_list(list, ctx, object);
            for rider in riders {
                if let Some(module) = crate::pathfind::ai_module(list, rider) {
                    ai_exit_from(list, ctx, rider, module, CommandSource::Ai, None)?;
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
        // still on the map goes on only to be cleared to `AI_DEAD`. Its
        // `onExit()` takes no `StateExitType`, so it does not override
        // `State::onExit` and the clear leaves `RIDER8` set
        // (`ea-ChinookAIUpdate.cpp:185-189`, `ea-StateMachine.h:153`).
        if list.objects[object].effectively_dead {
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

/// `aiEvacuate(FALSE, cmdSource)`'s `aiDoCommand`, up to its
/// `AICMD_EVACUATE` arm: whether the command reaches `privateEvacuate`.
/// The dead, a computer's sleeping units and a module forbidding player
/// commands ignore it (`isAllowedToRespondToAiCommands`). Then the
/// overrides see it first: `AssaultTransportAIUpdate::aiDoCommand`'s
/// default arm resets the transport's orders for a command from outside
/// the AI, so it no longer resumes its attack move
/// (`AssaultTransportAIUpdate.cpp:83-115`); a dozer or worker drops its
/// building condition and, for a player, its task; a Chinook not landed
/// lands first and keeps the command (`ChinookAIUpdate.cpp:1313-1325`); a
/// parked jet keeps it for after its take-off.
pub(crate) fn evacuate_command_passes(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<bool> {
    if !super::combat_drop::allowed_to_respond_to_ai_commands(list, ctx, object, module, source) {
        return Ok(false);
    }
    Ok(!super::jet::intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::Evacuate,
        source,
    )?)
}

/// `aiEvacuate(FALSE, cmdSource)`: through [`evacuate_command_passes`] to
/// `AIUpdateInterface::privateEvacuate` with `exposeStealthUnits` false: a
/// subdued object stays, and its container empties. This is
/// `AIGroup::groupEvacuate`'s non-aircraft branch
/// (`reference/ea-AIUpdate.cpp:3894-3910`).
pub(crate) fn ai_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    if !evacuate_command_passes(list, ctx, object, module, source)? {
        return Ok(());
    }
    if list.objects[object].disabled_mask & super::mood::DISABLED_SUBDUED != 0 {
        return Ok(());
    }
    if crate::contain::has_contain(list, ctx, object) {
        // `AIUpdateInterface::privateEvacuate` passes its command source on.
        crate::contain::order_all_passengers_to_exit_from(list, ctx, object, false, source)?;
    }
    Ok(())
}

/// `AIGroup::groupEvacuate`: an airborne aircraft flies to the highest
/// ground under it and lets its riders out there, any other member with an
/// AI empties its container in place, and a structure without one empties
/// its contain directly (`AIGroup.cpp:2432-2468`).
pub fn group_evacuate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        let module = list.objects[member]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, crate::module::ModuleState::Ai(_)));
        if let Some(module) = module {
            let o = &list.objects[member];
            let thing = &ctx.things.templates[o.template];
            if is_kind_of(thing, "AIRCRAFT") && o.status & super::OBJECT_STATUS_AIRBORNE_TARGET != 0
            {
                let mut pos = o.position;
                let layer = super::highest_layer_for_destination(list, ctx, pos)?;
                pos[2] = super::layer_height(list, ctx, pos[0], pos[1], layer)?;
                ai_move_to_and_evacuate(list, ctx, member, module, pos, false, source)?;
            } else {
                ai_evacuate(list, ctx, member, module, source)?;
            }
        } else if is_kind_of(
            &ctx.things.templates[list.objects[member].template],
            "STRUCTURE",
        ) && crate::contain::has_contain(list, ctx, member)
        {
            crate::contain::order_all_passengers_to_exit_from(list, ctx, member, false, source)?;
        }
    }
    Ok(())
}
