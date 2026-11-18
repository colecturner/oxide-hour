// Based on EA's ChinookAIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ChinookAIUpdate`: a supply truck that flies, landing for those who want to
//! enter or leave it and taking off again for anything else. It brings a
//! reinforcement team to a destination, lands, empties its container, sets the
//! team active and takes off, and with `TransportsExit` it then heads back off
//! the map. It can also register with a repair-depot airfield, land there and
//! heal until full health.

use super::evacuate;
use super::jet::{do_command, set_locomotor_flags, set_max_lift};
use super::locomotion::scrub_velocity_2d;
use super::moving::{
    enter_idle, exit_state_to_clear, internal_on_enter, locomotor_distance_to_goal, machine,
    new_move_to, wake_up_now,
};
use super::{ai, ai_mut, layer_height};
use crate::build_assistant::{find_position_around, ANY_Z_DELTA};
use crate::capture::remove_all_contained;
use crate::contain::relationship;
use crate::flight_deck;
use crate::game_logic::is_kind_of;
use crate::locomotor::{PRECISE_Z_POS, ULTRA_ACCURATE};
use crate::minefield::bounding_circle_radius;
use crate::module::{
    AiCommand, AiStateId, ChinookFlightStatus, CommandSource, LocomotorGoalType, ModuleState,
    LOCOMOTORSET_NORMAL, LOCOMOTORSET_TAXIING,
};
use crate::object::{
    set_layer, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::parking_place;
use crate::partition::is_fogged_for;
use crate::pathfind::destination::adjust_to_landing_destination;
use crate::physics::physics_module;
use crate::player::{PlayerType, Relationship};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::locomotor::BIGNUM;
use iron_dunes_data::module::ModuleData;
use std::io;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// `chooseLocomotorSet`.
fn choose_set(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    set: usize,
) {
    let Some(ModuleData::ChinookAiUpdate(data)) = module_data(list, ctx, object, module) else {
        unreachable!("a Chinook's AI module");
    };
    let [x, y, _] = list.objects[object].position;
    let surfaces = list
        .pathfinder
        .valid_surfaces_at(list.objects[object].layer, x, y);
    let now = ctx.frame;
    let changed = ai_mut(list, object, module).choose_locomotor_set_noting_change(
        &data.supply.ai,
        set,
        ctx.locomotors,
        now,
        ctx.random,
        surfaces,
    );
    if changed == Some(true) {
        list.recompute_group_speed_of(object);
    }
}

/// The state machine goal object that marks an evacuation-and-exit run. It is
/// not an object: `AIMoveAndEvacuateState` only uses the goal position, and the
/// Chinook sequence keeps its original position there. `INVALID_ID` is no run,
/// the Chinook's own ID is a run that stays, and this is a run that leaves.
pub(super) const EVAC_EXIT_MARKER: ObjectId = u32::MAX;

/// Keep the evacuation run's origin and whether it exits in the machine's goal
/// fields while `ChinookFlight` stands for `LAND_AND_EVAC` or `TAKING_OFF`.
pub(super) fn mark_evac(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    origin: [f32; 3],
    and_exit: bool,
) {
    let id = list.objects[object].id;
    let m = machine(list, object, module);
    m.goal_position = origin;
    m.goal_object = if and_exit { EVAC_EXIT_MARKER } else { id };
    m.goal_path.clear();
}

/// Forget an evacuation run, if any. The machine's goal fields are otherwise
/// zero and empty during a flight.
pub(super) fn clear_evac_markers(list: &mut ObjectList, object: usize, module: usize) {
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
}

/// Forget the flight's own evacuation marker but keep a pending evacuation
/// order's destination and `and_exit`, which `goal_path` carries. A flight leg
/// that the original succeeds into `AI_IDLE` may still have such an order.
fn clear_active_evac_markers(list: &mut ObjectList, object: usize, module: usize) {
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
}

/// Whether the current flight belongs to an evacuation run, and whether it
/// leaves afterwards.
pub(super) fn evac_and_exit(list: &ObjectList, object: usize, module: usize) -> Option<bool> {
    let id = list.objects[object].id;
    let m = ai(list, object, module).machine.as_ref()?;
    if m.goal_object == id {
        Some(false)
    } else if m.goal_object == EVAC_EXIT_MARKER {
        Some(true)
    } else {
        None
    }
}

/// A `ParkingPlaceBehaviorInterface`: the airfield's index and its module.
#[derive(Clone, Copy)]
enum HealingPlace {
    FlightDeck(usize, usize),
    Airfield(usize, usize),
}

/// `getPP`: a live `FS_AIRFIELD`'s first parking place behavior. The
/// original does not look at the sold status here.
fn get_pp(list: &ObjectList, ctx: &NewObjectContext<'_>, id: ObjectId) -> Option<HealingPlace> {
    let airfield = list.find(id)?;
    let a = &list.objects[airfield];
    if a.effectively_dead || !is_kind_of(&ctx.things.templates[a.template], "FS_AIRFIELD") {
        return None;
    }
    (0..a.modules.len()).find_map(|m| match module_data(list, ctx, airfield, m) {
        Some(ModuleData::FlightDeckBehavior(_)) => Some(HealingPlace::FlightDeck(airfield, m)),
        Some(ModuleData::ParkingPlaceBehavior(_)) => Some(HealingPlace::Airfield(airfield, m)),
        _ => None,
    })
}

/// `ParkingPlaceBehaviorInterface::setHealee`.
fn set_healee(list: &mut ObjectList, place: HealingPlace, id: ObjectId, add: bool, now: u32) {
    match place {
        HealingPlace::FlightDeck(airfield, module) => {
            let deck = ai_mut(list, airfield, module).flight_deck.as_mut();
            flight_deck::set_healee(deck.expect("a flight deck's state"), id, add, now);
        }
        HealingPlace::Airfield(airfield, module) => {
            parking_place::set_healee(list, airfield, module, id, add, now);
        }
    }
}

/// `setAirfieldForHealing`: de-register with the old airfield, if it is a
/// different one still found, then remember the new one.
pub(super) fn set_airfield_for_healing(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    id: ObjectId,
) {
    let old = ai(list, object, module).airfield_for_healing;
    if old != INVALID_ID && old != id {
        if let Some(place) = get_pp(list, ctx, old) {
            let chinook = list.objects[object].id;
            set_healee(list, place, chinook, false, ctx.frame);
        }
    }
    ai_mut(list, object, module).airfield_for_healing = id;
}

/// `Thing::isAboveTerrain`, on the object's own layer.
fn is_above_terrain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    let o = &list.objects[object];
    let [x, y, z] = o.position;
    Ok(z - layer_height(list, ctx, x, y, o.layer)? > 0.0)
}

fn is_computer_controlled(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    ctx.players.players[controlling_player(list, ctx, object)].player_type == PlayerType::Computer
}

/// `ActionManager::canGetRepairedAt`, in the original's order.
pub(crate) fn can_get_repaired_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    repair_depot: usize,
    source: CommandSource,
) -> io::Result<bool> {
    if relationship(list, ctx, object, repair_depot) != Relationship::Allies {
        return Ok(false);
    }
    let (o, depot) = (&list.objects[object], &list.objects[repair_depot]);
    if o.effectively_dead
        || is_kind_of(&ctx.things.templates[o.template], "IMMOBILE")
        || o.disabled_mask != 0
    {
        return Ok(false);
    }
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || depot.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0
    {
        return Ok(false);
    }
    let (thing, depot_thing) = (
        &ctx.things.templates[o.template],
        &ctx.things.templates[depot.template],
    );
    if !is_kind_of(thing, "VEHICLE") {
        return Ok(false);
    }
    if is_kind_of(thing, "AIRCRAFT") {
        if !is_above_terrain(list, ctx, object)? || !is_kind_of(depot_thing, "FS_AIRFIELD") {
            return Ok(false);
        }
    } else if !is_kind_of(depot_thing, "REPAIR_PAD") {
        return Ok(false);
    }
    if crate::body::health(o) == crate::body::max_health(o) {
        return Ok(false);
    }
    if ctx.players.players[controlling_player(list, ctx, object)].player_type == PlayerType::Human
        && source != CommandSource::Script
        && is_fogged_for(list, ctx, object, repair_depot)
    {
        return Ok(false);
    }
    Ok(true)
}

/// `AIUpdateInterface::setGoalPositionClipped`: a player's position stays
/// half a partition cell inside the map; an aircraft significantly above
/// the terrain also keeps its preferred height from the edge.
fn goal_position_clipped(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> [f32; 3] {
    let mut pos = pos;
    if source == CommandSource::Player {
        let mut fudge = list.partition.cell_size * 0.5;
        if is_kind_of(
            &ctx.things.templates[list.objects[object].template],
            "AIRCRAFT",
        ) && super::chase::is_significantly_above_terrain(list, ctx, object)
        {
            if let Some(current) = ai(list, object, module).current_locomotor {
                let preferred =
                    ai(list, object, module).locomotor_set.locomotors[current].preferred_height;
                fudge = fudge.max(preferred);
            }
        }
        let [hi_x, hi_y] =
            crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
        pos[0] = pos[0].max(fudge).min(hi_x - fudge);
        pos[1] = pos[1].max(fudge).min(hi_y - fudge);
    }
    pos
}

/// `ChinookAIUpdate::privateGetRepaired`: while not already landing or
/// landed, and only where it may get repaired, register with the depot,
/// pick a clear position around it and enter `MOVE_TO_AND_LAND`.
fn private_get_repaired(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    repair_depot: usize,
    source: CommandSource,
) -> io::Result<()> {
    let status = ai(list, object, module).chinook.expect("a Chinook");
    if matches!(
        status,
        ChinookFlightStatus::Landing | ChinookFlightStatus::Landed
    ) {
        return Ok(());
    }
    if !can_get_repaired_at(list, ctx, object, repair_depot, source)? {
        return Ok(());
    }
    let depot_id = list.objects[repair_depot].id;
    set_airfield_for_healing(list, ctx, object, module, depot_id);
    let mut pos = list.objects[repair_depot].position;
    let radius = bounding_circle_radius(&list.objects[repair_depot].geometry) * 100.0;
    if let Some(found) = find_position_around(list, ctx, pos, radius, ANY_Z_DELTA, None)? {
        pos = found;
    }
    // setMyState(MOVE_TO_AND_LAND, NULL, &pos, cmdSource): `clear` ends a
    // Chinook evacuation or head-off leg first, then the machine.
    evacuate::end_chinook_leg_for_command(list, object, module);
    exit_state_to_clear(list, ctx, object, module)?;
    let pos = goal_position_clipped(list, ctx, object, module, pos, source);
    let m = machine(list, object, module);
    m.goal_object = INVALID_ID;
    m.goal_position = pos;
    m.sleep_till = 0;
    ai_mut(list, object, module).last_command_source = source;
    ai_mut(list, object, module).chinook_to_land = true;
    let mut move_to = new_move_to(list, object, module, pos, true);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    machine(list, object, module).state = AiStateId::MoveTo(move_to);
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::aiGetRepaired` (`AICMD_GET_REPAIRED` through
/// `aiDoCommand`). A Chinook's `ChinookAIUpdate::aiDoCommand` de-registers
/// first, as every command does, then either starts the repair or keeps the
/// order while taking off, landing or combat dropping. Any other unit goes
/// through its own `aiDoCommand` to the base `privateGetRepaired`.
pub fn ai_get_repaired(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    repair_depot: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    if ai(list, object, module).chinook.is_none() {
        return ai_get_repaired_base(list, ctx, object, module, repair_depot, source);
    }
    set_airfield_for_healing(list, ctx, object, module, INVALID_ID);
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object)
        && ai(list, object, module).attitude == super::AI_SLEEP
    {
        return Ok(());
    }
    if source == CommandSource::Player {
        if let Some(ModuleData::ChinookAiUpdate(data)) = module_data(list, ctx, object, module) {
            if data.supply.ai.forbid_player_commands {
                return Ok(());
            }
        }
    }
    let Some(status) = ai(list, object, module).chinook else {
        return Ok(());
    };
    if matches!(
        status,
        ChinookFlightStatus::TakingOff
            | ChinookFlightStatus::Landing
            | ChinookFlightStatus::DoingCombatDrop
    ) {
        ai_mut(list, object, module).chinook_pending = None;
        ai_mut(list, object, module).chinook_pending_repair = Some((repair_depot, source));
        return Ok(());
    }
    if status != ChinookFlightStatus::Flying {
        ai_mut(list, object, module).chinook_pending = None;
        ai_mut(list, object, module).chinook_pending_repair = Some((repair_depot, source));
        set_flight_state(list, ctx, object, module, false)?;
        return Ok(());
    }
    let Some(depot) = list.find(repair_depot) else {
        return Ok(());
    };
    ai_mut(list, object, module).chinook_pending = None;
    ai_mut(list, object, module).chinook_pending_repair = None;
    private_get_repaired(list, ctx, object, module, depot, source)
}

/// `aiGetRepaired` for a unit that is not a Chinook: the
/// `isAllowedToRespondToAiCommands` gate (the dead, a computer's sleeping
/// units and a player's command to a unit that forbids them do not listen),
/// the subclass `aiDoCommand` (a dozer's default arm cancels a player's
/// current task), then `AIUpdateInterface::privateGetRepaired`.
fn ai_get_repaired_base(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    repair_depot: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object)
        && ai(list, object, module).attitude == super::AI_SLEEP
    {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        return Ok(());
    }
    if super::jet::intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::GetRepaired(repair_depot),
        source,
    )? {
        return Ok(());
    }
    private_get_repaired_base(list, ctx, object, module, repair_depot, source)
}

/// `AIUpdateInterface::privateGetRepaired` (`ea-AIUpdate.cpp:2744-2745,
/// 3751-3760`): where `canGetRepairedAt` allows it, the unit docks with the
/// depot (`aiDock`). `JetAIUpdate::privateGetRepaired`
/// (`JetAIUpdate.cpp:2368-2380`) instead lands a jet there, unless it is
/// already landing (`doLandingCommand`, as its `privateEnter` does; the
/// check has no side effect, so it may come first).
pub(super) fn private_get_repaired_base(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    repair_depot: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    let Some(depot) = list.find(repair_depot) else {
        return Ok(());
    };
    if !can_get_repaired_at(list, ctx, object, depot, source)? {
        return Ok(());
    }
    if ai(list, object, module).jet.is_some() {
        return super::moving::private_enter_jet(list, ctx, object, module, depot, source);
    }
    super::docking::ai_dock(list, ctx, object, module, depot, source)
}

/// Whether the `MOVE_TO_AND_LAND` move has reached its goal, as
/// `AIInternalMoveToState`'s arrival check would find.
fn move_to_land_arrived(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let (on_path, has_path, close) = {
        let state = ai(list, object, module);
        let close = state
            .current_locomotor
            .map_or(0.0, |l| state.locomotor_set.locomotors[l].close_enough_dist);
        (
            state.locomotor_goal == LocomotorGoalType::PositionOnPath,
            state.path.is_some(),
            close,
        )
    };
    if !on_path || !has_path {
        return Ok(false);
    }
    Ok(locomotor_distance_to_goal(list, ctx, object, module)? < close)
}

/// `aiDoCommand` before the supply truck's: whether the Chinook took the
/// command to itself. Every command first forgets the airfield for healing,
/// as the original does. Taking off, landing or dropping it waits. To idle
/// or leave a factory it passes through; anything else, on the ground, waits
/// for it to take off. The caller has asked `isAllowedToRespondToAiCommands`.
pub(super) fn intercept_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<bool> {
    let status = ai(list, object, module).chinook.expect("a Chinook");
    // `setAirfieldForHealing(INVALID_ID)` first: every command resets it.
    set_airfield_for_healing(list, ctx, object, module, INVALID_ID);
    let store = |list: &mut ObjectList, command| {
        // A command replaces any pending command, as `m_pendingCommand` is
        // overwritten, and the pending evacuation marker goes with it. A
        // state in progress keeps its own goal marker.
        machine(list, object, module).goal_path.clear();
        ai_mut(list, object, module).chinook_pending = Some((command, source));
        ai_mut(list, object, module).chinook_pending_repair = None;
    };
    if matches!(
        status,
        ChinookFlightStatus::TakingOff
            | ChinookFlightStatus::Landing
            | ChinookFlightStatus::DoingCombatDrop
    ) {
        store(list, command);
        return Ok(true);
    }
    if command == AiCommand::Evacuate {
        // `AICMD_EVACUATE` (and `AICMD_EXIT`, which does not come this way):
        // not landed, it lands first and keeps the command.
        if status != ChinookFlightStatus::Landed {
            store(list, command);
            set_flight_state(list, ctx, object, module, true)?;
            return Ok(true);
        }
        // Passed through: `m_hasPendingCommand` clears, and
        // `privateEvacuate` leaves the machine as it is.
        ai_mut(list, object, module).chinook_pending = None;
        ai_mut(list, object, module).chinook_pending_repair = None;
        return Ok(false);
    }
    let passes = matches!(
        command,
        AiCommand::Idle
            | AiCommand::FollowPath {
                exit_production: true,
                ..
            }
    );
    if !passes && status != ChinookFlightStatus::Flying {
        store(list, command);
        set_flight_state(list, ctx, object, module, false)?;
        return Ok(true);
    }
    // `aiDoCommand` passes the command to the base update, which clears the
    // machine. A Chinook's `MOVE_TO_AND_EVAC` and `HEAD_OFF_MAP` do not lock
    // it, unlike the other transports' states of the same ported kinds.
    evacuate::end_chinook_leg_for_command(list, object, module);
    ai_mut(list, object, module).chinook_pending = None;
    ai_mut(list, object, module).chinook_pending_repair = None;
    ai_mut(list, object, module).chinook_to_land = false;
    Ok(false)
}

/// `setMyState` to `TAKING_OFF` or `LANDING`, from the AI: the machine is
/// cleared and the flight state entered. A Chinook's evacuation legs clear
/// first as their own unlocked states do, not as the locked transport ones.
pub(super) fn set_flight_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<()> {
    evacuate::end_chinook_leg_for_command(list, object, module);
    exit_state_to_clear(list, ctx, object, module)?;
    begin_flight(list, ctx, object, module, landing)
}

/// `ChinookTakeoffOrLandingState::onEnter`: on transport duty it loses its
/// supplies, and it stops drifting. It lands at the nearest clear place below
/// and takes off to its locomotor's height. `MOVE_TO_AND_EVAC` enters it
/// without clearing the state machine first.
pub(super) fn begin_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    landing: bool,
) -> io::Result<()> {
    ai_mut(list, object, module).chinook_to_land = false;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    m.sleep_till = 0;
    wake_up_now(list, ctx, object, module);
    let state = ai_mut(list, object, module);
    state.last_command_source = CommandSource::Ai;
    state.chinook = Some(if landing {
        ChinookFlightStatus::Landing
    } else {
        ChinookFlightStatus::TakingOff
    });
    if landing {
        state.number_boxes = 0;
    }
    if let Some(p) = physics_module(list, ctx, object) {
        if let ModuleState::Physics(physics) = &mut list.objects[object].modules[p].state {
            scrub_velocity_2d(physics, 0.0);
        }
    }
    choose_set(list, ctx, object, module, LOCOMOTORSET_NORMAL);
    set_locomotor_flags(list, object, module, PRECISE_Z_POS | ULTRA_ACCURATE, 0);
    let pos = list.objects[object].position;
    let mut dest = pos;
    let layer = super::highest_layer_for_destination(list, ctx, dest)?;
    dest[2] = layer_height(list, ctx, dest[0], dest[1], layer)?;
    if landing {
        let radius = bounding_circle_radius(&list.objects[object].geometry) * 100.0;
        if let Some(found) = find_position_around(list, ctx, dest, radius, ANY_Z_DELTA, None)? {
            dest = found;
            adjust_to_landing_destination(list, ctx, object, &mut dest)?;
        }
        // Recalculated, as a place found is on the ground proper even if a
        // bridge is above it.
        let layer = super::highest_layer_for_destination(list, ctx, [dest[0], dest[1], pos[2]])?;
        dest[2] = layer_height(list, ctx, dest[0], dest[1], layer)?;
        set_layer(list, ctx, object, layer)?;
    } else {
        let state = ai(list, object, module);
        if let Some(current) = state.current_locomotor {
            dest[2] += state.locomotor_set.locomotors[current].preferred_height;
        }
        set_layer(list, ctx, object, LAYER_GROUND)?;
    }
    machine(list, object, module).state = AiStateId::ChinookFlight { dest, landing };
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `ChinookTakeoffOrLandingState::update`: within three units of its place, or
/// dead, it goes on. A landing of `LAND_AND_EVAC(_AND_EXIT)` empties the
/// container and sets the team active (`EVAC_AND_TAKEOFF`/`EVAC_AND_EXIT`),
/// then `TAKING_OFF`/`TAKEOFF_AND_EXIT` starts; a take-off of `TAKING_OFF`
/// goes idle, of `TAKEOFF_AND_EXIT` heads off the map. `AI_IDLE` is the only
/// state that takes a pending command, so one given during an evacuation leg
/// waits for the take-off that follows rather than short-circuiting it.
pub(super) fn update_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::ChinookFlight { dest, landing } = machine(list, object, module).state else {
        unreachable!("a Chinook's flight");
    };
    let mut done = list.objects[object].effectively_dead;
    if !done {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionExplicit(dest);
        let pos = list.objects[object].position;
        let d = [0, 1, 2].map(|i| pos[i] - dest[i]);
        done = d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= 3.0 * 3.0;
    }
    if !done {
        return Ok(());
    }
    exit_flight(list, ctx, object, module)?;
    let dead = list.objects[object].effectively_dead;
    if dead {
        clear_evac_markers(list, object, module);
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let Some(and_exit) = evac_and_exit(list, object, module) else {
        // A plain `TAKING_OFF` or `LANDING` succeeds into `AI_IDLE`, where a
        // move-and-evacuate order given during the flight is reconstituted
        // and checks the status and distance again.
        clear_active_evac_markers(list, object, module);
        enter_idle(list, ctx, object, module);
        return Ok(());
    };
    let origin = ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine")
        .goal_position;
    if landing {
        // `LAND_AND_EVAC`/`LAND_AND_EVAC_AND_EXIT` succeed into
        // `EVAC_AND_TAKEOFF`/`EVAC_AND_EXIT`, which empty the container and
        // set the team active, then `TAKING_OFF`; a pending command waits for
        // that take-off rather than skipping the evacuation. `begin_flight`
        // clears the flight's goal path; keep the pending evacuation marker
        // that `goal_path` carries, as `m_pendingCommand` survives the state
        // change in the original.
        let pending = machine(list, object, module).goal_path.clone();
        remove_all_contained(list, ctx, object, false)?;
        let team = list.objects[object].team;
        ctx.teams.teams[team].set_active();
        begin_flight(list, ctx, object, module, false)?;
        mark_evac(list, object, module, origin, and_exit);
        machine(list, object, module).goal_path = pending;
        return Ok(());
    }
    if and_exit {
        // `TAKEOFF_AND_EXIT` succeeds into `HEAD_OFF_MAP`, so a pending
        // command is never reconstituted: the Chinook leaves the map.
        clear_evac_markers(list, object, module);
        return evacuate::enter_chinook_head_off_map(list, ctx, object, module, origin);
    }
    // `EVAC_AND_TAKEOFF` succeeds into `TAKING_OFF`, then `AI_IDLE`: a pending
    // command is taken by the next idle update.
    clear_active_evac_markers(list, object, module);
    enter_idle(list, ctx, object, module);
    Ok(())
}

/// `ChinookTakeoffOrLandingState::onExit`.
pub(super) fn exit_flight(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::ChinookFlight { landing, .. } = machine(list, object, module).state else {
        unreachable!("a Chinook's flight");
    };
    ai_mut(list, object, module).chinook = Some(if landing {
        ChinookFlightStatus::Landed
    } else {
        ChinookFlightStatus::Flying
    });
    set_locomotor_flags(list, object, module, 0, PRECISE_Z_POS | ULTRA_ACCURATE);
    // A dead one's lift may fight with its slow death.
    if !list.objects[object].effectively_dead {
        set_max_lift(list, object, module, BIGNUM);
    }
    if landing {
        choose_set(list, ctx, object, module, LOCOMOTORSET_TAXIING);
    } else {
        set_layer(list, ctx, object, LAYER_GROUND)?;
    }
    Ok(())
}

/// Whether `wanter` is in the state of entering or leaving the object `id`:
/// `AIEnterState` and `AIExitState` add it to the goal's
/// `m_objectEnterExitInfo` on entry and take it out on exit.
fn wants_to_enter_or_exit(wanter: &crate::object::Object, id: ObjectId) -> bool {
    enter_exit_goals(wanter).any(|goal| goal == id)
}

/// The containers whose enter or exit state the object is in.
fn enter_exit_goals(wanter: &crate::object::Object) -> impl Iterator<Item = ObjectId> + '_ {
    let goal = |m: &crate::module::Module| match &m.state {
        ModuleState::Ai(ai) => ai
            .machine
            .as_ref()
            .and_then(|machine| match &machine.state {
                AiStateId::Enter(enter) => Some(enter.goal),
                AiStateId::Exit { goal } => Some(*goal),
                _ => None,
            }),
        _ => None,
    };
    let modules: &[crate::module::Module] = match wanter.ai_modules {
        crate::object::AiModules::None => &[],
        crate::object::AiModules::One(m) => std::slice::from_ref(&wanter.modules[m]),
        crate::object::AiModules::Several => &wanter.modules,
    };
    modules.iter().filter_map(goal)
}

/// `~AIUpdateInterface` as an object is deleted: `halt()` drops its state
/// without `onExit`, so a Chinook it wanted to enter or leave keeps its
/// `m_objectEnterExitInfo` entry until that container's next
/// `pruneDeadWanters`. One a prune already erased has none to keep.
pub(crate) fn keep_deleted_wanter(list: &mut ObjectList, object: usize) {
    let wanter = &list.objects[object];
    if wanter.enter_exit_pruned {
        return;
    }
    let id = wanter.id;
    let goals: Vec<ObjectId> = enter_exit_goals(wanter).collect();
    for goal in goals {
        let Some(container) = list.find(goal) else {
            continue;
        };
        let chinook = crate::pathfind::ai_module(list, container).is_some_and(|m| {
            matches!(&list.objects[container].modules[m].state, ModuleState::Ai(state) if state.chinook.is_some())
        });
        if chinook && !list.objects[container].stale_wanters.contains(&id) {
            list.objects[container].stale_wanters.push(id);
        }
    }
}

/// `OpenContain::hasObjectsWantingToEnterOrExit`: anyone in the state of
/// entering it or leaving it that its `pruneDeadWanters` has not dropped.
pub fn has_objects_wanting_to_enter_or_exit(list: &ObjectList, object: usize) -> bool {
    if !list.objects[object].stale_wanters.is_empty() {
        return true;
    }
    let id = list.objects[object].id;
    // A deleted slot has no modules, so only registered objects can match.
    list.registered.iter().any(|&o| {
        let wanter = &list.objects[o];
        !wanter.enter_exit_pruned && wants_to_enter_or_exit(wanter, id)
    })
}

/// `OpenContain::pruneDeadWanters`, from `OpenContain::update`: a wanter
/// that is effectively dead leaves the map, even while its enter or exit
/// state lasts until its own AI update.
pub fn prune_dead_wanters(list: &mut ObjectList, object: usize) {
    // A deleted wanter has no object to find.
    list.objects[object].stale_wanters.clear();
    let id = list.objects[object].id;
    for i in 0..list.registered.len() {
        let o = list.registered[i];
        let wanter = &list.objects[o];
        if wanter.effectively_dead
            && !wanter.enter_exit_pruned
            && wants_to_enter_or_exit(wanter, id)
        {
            list.objects[o].enter_exit_pruned = true;
        }
    }
}

/// The passenger attack of `ChinookAIUpdate::update`: a Chinook with a victim
/// gives it to each rider with no victim of its own, if the container lets
/// passengers fire. `aiAttackObject(victim, 999, CMD_FROM_AI)` is a shot
/// limit, not the commented-out `privateAttackObject(victim, 9999, ...)`.
fn attack_passengers(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let Some(victim) = list.find(ai(list, object, module).current_victim) else {
        return Ok(());
    };
    if !crate::contain::is_passenger_allowed_to_fire(list, ctx, object, None)? {
        return Ok(());
    }
    // `getContainedItemsList`'s order, held while each rider's AI changes.
    let riders = crate::ai::group::rider_list(list, ctx, object);
    for rider in riders {
        let Some(rider_module) = crate::pathfind::ai_module(list, rider) else {
            continue;
        };
        // `getCurrentVictim()` is null both for no victim and for one no
        // longer in the lookup table.
        if list
            .find(ai(list, rider, rider_module).current_victim)
            .is_some()
        {
            continue;
        }
        crate::ai::attack::ai_attack_object_with_max_shots(
            list,
            ctx,
            rider,
            rider_module,
            victim,
            999,
            CommandSource::Ai,
        )?;
    }
    Ok(())
}

/// `ChinookAIUpdate::update`. A registered repair depot first: while not
/// landed it is not healed, while landed it is, and at full health, with no
/// command waiting, it de-registers and takes off. A depot gone or no longer
/// an airfield clears the registration. Then, with a container, when idle: a
/// pending command goes ahead, it lands for those wanting to enter or leave,
/// and with none (and no airfield for healing) it takes off again. A
/// `MOVE_TO_AND_LAND` that has arrived becomes `LANDING`. On every tenth
/// frame, a rider with no victim joins its own attack, if the container lets
/// passengers fire. Its rotor wash (a client effect, drawing from the client
/// random stream) is only near the ground. Then the supply truck update.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let now = ctx.frame;
    let mut airfield = ai(list, object, module).airfield_for_healing;
    // An EVAC or head-off command replaces whatever was in progress. Those
    // setters are elsewhere; make sure a stale repair registration or
    // `MOVE_TO_AND_LAND` marker cannot survive them.
    if matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::MoveAndEvacuate(_) | AiStateId::MoveAndDelete(_))
    ) && airfield != INVALID_ID
    {
        set_airfield_for_healing(list, ctx, object, module, INVALID_ID);
        ai_mut(list, object, module).chinook_pending_repair = None;
        ai_mut(list, object, module).chinook_to_land = false;
        airfield = INVALID_ID;
    }
    if let Some(place) = get_pp(list, ctx, airfield) {
        let status = ai(list, object, module).chinook.expect("a Chinook");
        let pending = ai(list, object, module).chinook_pending.is_some()
            || ai(list, object, module).chinook_pending_repair.is_some();
        let id = list.objects[object].id;
        if status == ChinookFlightStatus::Landed
            && !pending
            && crate::body::health(&list.objects[object])
                == crate::body::max_health(&list.objects[object])
        {
            // We are completely healed, so take off again.
            set_healee(list, place, id, false, now);
            set_flight_state(list, ctx, object, module, false)?;
        } else {
            set_healee(list, place, id, status == ChinookFlightStatus::Landed, now);
        }
    } else {
        set_airfield_for_healing(list, ctx, object, module, INVALID_ID);
    }
    let moving_to_land = matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::MoveTo(_))
    );
    if ai(list, object, module).chinook_to_land
        && ai(list, object, module).chinook == Some(ChinookFlightStatus::Flying)
        && moving_to_land
        && move_to_land_arrived(list, ctx, object, module)?
    {
        set_flight_state(list, ctx, object, module, true)?;
    }
    if crate::contain::contain_module_data(list, ctx, object).is_some() {
        let waiting = has_objects_wanting_to_enter_or_exit(list, object);
        let idle = {
            let state = ai_mut(list, object, module);
            state.chinook_waiting = waiting;
            state.is_idle_base()
        };
        if idle {
            let status = ai(list, object, module).chinook.expect("a Chinook");
            let pending = ai_mut(list, object, module).chinook_pending.take();
            if let Some((command, source)) = pending {
                // A later command replaces the one pending slot, including a
                // pending repair order.
                ai_mut(list, object, module).chinook_pending_repair = None;
                // The reconstituted order goes through `aiDoCommand`, which
                // resets the airfield before it dispatches.
                set_airfield_for_healing(list, ctx, object, module, INVALID_ID);
                // A move-and-evacuate order that waited for a flight leg, or
                // for the take-off a far landing needed, is reconstituted
                // here; the original's `aiDoCommand` would run it now. Its
                // pending marker is in `goal_path`, not the machine's goal
                // object, which a combat drop or evacuation run keeps using.
                let resume = match &command {
                    AiCommand::MoveTo(destination) => {
                        evacuate::pending_evac(list, object, module, *destination)
                            .map(|and_exit| (*destination, and_exit))
                    }
                    _ => None,
                };
                if let Some((destination, and_exit)) = resume {
                    evacuate::resume_chinook_move_and_evacuate(
                        list,
                        ctx,
                        object,
                        module,
                        destination,
                        and_exit,
                    )?;
                } else if super::face::allowed_to_respond(list, ctx, object, module, source)
                    && !super::jet::intercept_command(
                        list,
                        ctx,
                        object,
                        module,
                        command.clone(),
                        source,
                    )?
                {
                    // The reconstituted command goes back through
                    // `ChinookAIUpdate::aiDoCommand`; on the ground it pends
                    // again and takes off rather than running the base order.
                    do_command(list, ctx, object, module, command, source)?;
                }
            } else if let Some((depot, source)) =
                ai_mut(list, object, module).chinook_pending_repair.take()
            {
                ai_get_repaired(list, ctx, object, module, depot, source)?;
            } else if waiting && status != ChinookFlightStatus::Landed {
                set_flight_state(list, ctx, object, module, true)?;
            } else if !waiting
                && status == ChinookFlightStatus::Landed
                && ai(list, object, module).airfield_for_healing == INVALID_ID
            {
                set_flight_state(list, ctx, object, module, false)?;
            }
        }
        if ctx.frame % 10 == 1 {
            attack_passengers(list, ctx, object, module)?;
        }
    }
    super::update_supply_truck(list, ctx, object, module)
}
