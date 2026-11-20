// Based on EA's SupplyTruckAIUpdate.cpp, WorkerAIUpdate.cpp,
// ResourceGatheringManager.cpp and ActionManager.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SupplyTruckStateMachine`, the brain of supply trucks and of workers
//! gathering supplies, and the players' `ResourceGatheringManager`, which
//! finds them a dock. Nothing forces a truck busy and no command prefers
//! a dock yet. A dock taken off a player's list on dying
//! (`removeSupplyWarehouse`) could not be chosen anyway, so it goes only
//! when its object is gone, in a search.

use super::docking::ai_dock;
use super::moving::ai_move_to_position;
use super::{ai, ai_mut};
use crate::ai_player::ai_idle;
use crate::build_assistant::{find_position_around, ANY_Z_DELTA};
use crate::contain::relationship;
use crate::dock::{dock, dock_module};
use crate::game_logic::is_kind_of;
use crate::module::{AiStateId, CommandSource, ModuleState, SupplyTruckState};
use crate::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{boundary_distance_2d, center_distance_sqr_2d};
use crate::player::{PlayerType, Relationship};
use crate::upgrade::{controlling_player, module_data};
use oxide_hour_data::module::ModuleData;
use std::io;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `REGROUP_SUCCESS_DISTANCE_SQUARED`.
const REGROUP_SUCCESS_DISTANCE_SQUARED: f32 = 225.0;

/// `StateReturnType`, of those a truck's state returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Continue,
    Success,
    Failure,
}

fn current(list: &ObjectList, object: usize, module: usize) -> SupplyTruckState {
    ai(list, object, module)
        .supply_truck
        .expect("a supply truck machine")
}

fn is_docking(list: &ObjectList, object: usize, module: usize) -> bool {
    matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::Dock(_))
    )
}

/// `SupplyTruckStateMachine::updateStateMachine`: only wanting and
/// regrouping do anything in their updates.
pub(super) fn update_machine(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let status = match current(list, object, module) {
        SupplyTruckState::Wanting => update_wanting(list, ctx, object, module)?,
        SupplyTruckState::Regrouping if crate::ai::is_idle_now(list, object, module) => {
            Status::Success
        }
        _ => Status::Continue,
    };
    check_transitions(list, ctx, object, module, status)
}

/// `friend_checkForTransitions`, with the state table of the
/// `SupplyTruckStateMachine` constructor.
fn check_transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    status: Status,
) -> io::Result<()> {
    use SupplyTruckState::{Busy, Docking, Idle, Regrouping, Wanting};
    let state = current(list, object, module);
    let docking = is_docking(list, object, module);
    let idle = crate::ai::is_idle_now(list, object, module);
    let ai_state = ai(list, object, module);
    let forced = ai_state.force_wanting;
    let player_commanded = ai_state.last_command_source == CommandSource::Player;
    // `ownerAvailableForSupplying`: idle and `isAvailableForSupplying`, so
    // a Chinook still carrying someone stays docking.
    let available = idle && is_available_for_supplying(list, ctx, object, module);
    let next = match status {
        Status::Success => Some(if state == Regrouping { Wanting } else { Busy }),
        Status::Failure => Some(if state == Wanting { Regrouping } else { Busy }),
        Status::Continue => match state {
            Busy if idle => Some(Idle),
            Busy if docking => Some(Docking),
            Busy => None,
            Idle if forced => Some(Wanting),
            Idle if docking => Some(Docking),
            Idle if !idle => Some(Busy),
            Idle => None,
            Wanting if docking => Some(Docking),
            Wanting if !idle => Some(Busy),
            Wanting => None,
            Regrouping if player_commanded => Some(Busy),
            Regrouping => None,
            Docking if available => Some(Wanting),
            Docking if !idle && !docking => Some(Busy),
            Docking => None,
        },
    };
    match next {
        Some(next) => set_state(list, ctx, object, module, next),
        None => Ok(()),
    }
}

/// `internalSetState`: no state does anything as it leaves. Wanting or
/// docking uses up a force, regrouping starts its move, and a worker
/// turning idle tells its worker machine.
fn set_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: SupplyTruckState,
) -> io::Result<()> {
    ai_mut(list, object, module).supply_truck = Some(state);
    let status = match state {
        SupplyTruckState::Busy => Status::Continue,
        SupplyTruckState::Idle => {
            exiting_supply_truck_state(list, ctx, object, module)?;
            Status::Continue
        }
        SupplyTruckState::Wanting | SupplyTruckState::Docking => {
            ai_mut(list, object, module).force_wanting = false;
            Status::Continue
        }
        SupplyTruckState::Regrouping => enter_regrouping(list, ctx, object, module)?,
    };
    check_transitions(list, ctx, object, module, status)
}

/// `WorkerAIUpdate::newTask`'s end and `exitingSupplyTruckState`, as
/// `WorkerAIUpdate::construct` calls it: a worker acting as a supply truck
/// is given a dozer's order the truck machine does not see as busy, so it
/// is told to idle and set to act as a dozer
/// (`WorkerAIUpdate.cpp:464-480,675-688`). `setState(AS_DOZER)` checks
/// `ActAsDozerState`'s transitions at once, so a worker still forced into
/// wanting supplies (a new one, say) is a supply truck again straight
/// away, and is told to idle again by the next of these calls. Neither
/// state's `onExit()` overrides `State::onExit(StateExitType)`, so the
/// machine never calls them and the truck machine keeps its state.
pub(crate) fn worker_new_task_acts_as_dozer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if !ai(list, object, module).worker_as_supply_truck {
        return Ok(());
    }
    ai_idle(list, ctx, object)?;
    let wants = worker_wants_supply_truck(list, object, module);
    ai_mut(list, object, module).worker_as_supply_truck = wants;
    Ok(())
}

/// `WorkerAIUpdate::exitingSupplyTruckState`: a worker acting as a truck
/// is told to idle and acts as a dozer, unless at once it wants supplies
/// again.
fn exiting_supply_truck_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = ai(list, object, module);
    if state.dozer.is_none() || !state.worker_as_supply_truck {
        return Ok(());
    }
    ai_idle(list, ctx, object)?;
    let wants = worker_wants_supply_truck(list, object, module);
    ai_mut(list, object, module).worker_as_supply_truck = wants;
    Ok(())
}

/// `WorkerStateMachine::supplyTruckSubMachineWantsToEnter`.
pub(super) fn worker_wants_supply_truck(list: &ObjectList, object: usize, module: usize) -> bool {
    ai(list, object, module).force_wanting || is_docking(list, object, module)
}

/// `SupplyTruckWantsToPickUpOrDeliverBoxesState::update`: with boxes the
/// best center, otherwise the best warehouse. Docking there succeeds; with
/// none it fails, and the truck goes to wait somewhere safe.
fn update_wanting(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Status> {
    let best = if ai(list, object, module).number_boxes > 0 {
        find_best_supply_center(list, ctx, object, module)?
    } else {
        find_best_supply_warehouse(list, ctx, object, module)?
    };
    let Some(best) = best else {
        return Ok(Status::Failure);
    };
    ai_dock(list, ctx, object, module, best, CommandSource::Ai)?;
    Ok(Status::Success)
}

/// `RegroupingState::onEnter`: the closest cash generator, else command
/// center, else structure of the player. Close to it already, the truck
/// stays; otherwise it moves to a clean spot around it, and fails with
/// nothing to go to or no spot.
fn enter_regrouping(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Status> {
    ai_mut(list, object, module).ignore_obstacle = INVALID_ID;
    let found = ["CASH_GENERATOR", "COMMANDCENTER", "STRUCTURE"]
        .iter()
        .find_map(|kind| find_closest_by_kind_of(list, ctx, object, kind));
    let Some(destination) = found else {
        return Ok(Status::Failure);
    };
    let (close, _) =
        boundary_distance_2d(list, object, destination, REGROUP_SUCCESS_DISTANCE_SQUARED);
    if close {
        return Ok(Status::Continue);
    }
    let center = list.objects[destination].position;
    let Some(spot) = find_position_around(list, ctx, center, 100.0, ANY_Z_DELTA, None)? else {
        return Ok(Status::Failure);
    };
    ai_move_to_position(list, ctx, object, module, spot, CommandSource::Ai)?;
    Ok(Status::Continue)
}

/// `Player::findClosestByKindOf`, measured `FROM_CENTER_2D`, strictly
/// closer. The original goes by the player's teams, which only tells
/// objects exactly as far apart; this goes by the object list.
fn find_closest_by_kind_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    source: usize,
    kind: &str,
) -> Option<usize> {
    let player = controlling_player(list, ctx, source);
    let mut closest: Option<(usize, f32)> = None;
    let slots: Vec<usize> = list.slots().collect();
    for object in slots.into_iter().rev() {
        if !list.is_live(object)
            || controlling_player(list, ctx, object) != player
            || !is_kind_of(&ctx.things.templates[list.objects[object].template], kind)
        {
            continue;
        }
        let distance = center_distance_sqr_2d(list, source, object);
        if closest.is_none_or(|(_, best)| distance < best) {
            closest = Some((object, distance));
        }
    }
    closest.map(|(object, _)| object)
}

/// `ActionManager::canTransferSuppliesAt`, for a supply dock's object:
/// not the dead, under construction or sold; a warehouse with boxes, and
/// not an enemy's; a center of the same player, for a truck with boxes.
/// A human player's truck also shuns what is shrouded.
///
/// `available` holds the truck's [`is_available_for_supplying`] once a
/// call has asked it: a search over many docks asks it of the same truck
/// in the same unchanged world each time, and a Chinook's answer scans
/// every object.
fn can_transfer_supplies_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    dest: usize,
    available: &mut Option<bool>,
) -> io::Result<bool> {
    let (o, d) = (&list.objects[object], &list.objects[dest]);
    if d.effectively_dead
        || (o.status | d.status) & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || d.status & OBJECT_STATUS_SOLD != 0
    {
        return Ok(false);
    }
    let Some(dock_at) = dock_module(list, dest) else {
        return Ok(false);
    };
    let state = dock(list, dest, dock_at);
    // ActionManager.cpp:241-258: neither a warehouse nor a center.
    if state.is_repair {
        return Ok(false);
    }
    if state.is_warehouse {
        if state.boxes_stored == 0 || relationship(list, ctx, dest, object) == Relationship::Enemies
        {
            return Ok(false);
        }
    } else if ai(list, object, module).number_boxes == 0
        || controlling_player(list, ctx, dest) != controlling_player(list, ctx, object)
    {
        return Ok(false);
    }
    if !*available.get_or_insert_with(|| is_available_for_supplying(list, ctx, object, module)) {
        return Ok(false);
    }
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type == PlayerType::Human
        && crate::partition::is_shrouded_for(list, ctx, object, dest)?
    {
        return Ok(false);
    }
    Ok(true)
}

/// `isAvailableForSupplying`: a Chinook only with a container, nobody
/// wanting to enter or leave it as of now, empty, and not overlord-style
/// (`ChinookAIUpdate::isAvailableForSupplying`).
pub(crate) fn is_available_for_supplying(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    if ai(list, object, module).chinook.is_none() {
        return true;
    }
    let Some(contain) = crate::contain::contain_module_data(list, ctx, object) else {
        return false;
    };
    if super::chinook::has_objects_wanting_to_enter_or_exit(list, object) {
        return false;
    }
    if list.objects[object].modules.iter().any(|m| match &m.state {
        ModuleState::Transport(t) => !t.contained.is_empty(),
        _ => false,
    }) {
        return false;
    }
    !matches!(
        contain,
        ModuleData::OverlordContain(_) | ModuleData::HelixContain(_)
    )
}

/// `computeRelativeCost`: the squared distance `FROM_CENTER_3D`, for a
/// dock it may use with an approach position to spare.
fn relative_cost(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    dest: usize,
    available: &mut Option<bool>,
) -> io::Result<Option<f32>> {
    if !can_transfer_supplies_at(list, ctx, object, module, dest, available)? {
        return Ok(None);
    }
    let dock_at = dock_module(list, dest).expect("a dock");
    if !dock(list, dest, dock_at).is_clear_to_approach(list.objects[object].id) {
        return Ok(None);
    }
    let (a, b) = (list.objects[object].position, list.objects[dest].position);
    Ok(Some(crate::partition::center_distance_sqr_3d_between(a, b)))
}

/// `getWarehouseScanDistance`: twice as far for a computer player.
fn warehouse_scan_distance(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> f32 {
    let distance = match module_data(list, ctx, object, module) {
        Some(ModuleData::SupplyTruckAiUpdate(d)) => d.warehouse_scan_distance,
        Some(ModuleData::WorkerAiUpdate(d)) => d.warehouse_scan_distance,
        Some(ModuleData::ChinookAiUpdate(d)) => d.supply.warehouse_scan_distance,
        _ => unreachable!("a supply truck's AI"),
    };
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type == PlayerType::Computer {
        2.0 * distance
    } else {
        distance
    }
}

/// `findBestSupplyWarehouse`: the cheapest within the scan distance, in
/// the list's order, dropping the objects that are gone.
fn find_best_supply_warehouse(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<usize>> {
    let is_warehouse = |d: &ModuleData| matches!(d, ModuleData::SupplyWarehouseDockUpdate(_));
    if let Some(dock) = preferred_dock(list, ctx, object, module, is_warehouse)? {
        return Ok(Some(dock));
    }
    let scan = warehouse_scan_distance(list, ctx, object, module);
    let max_distance = scan * scan;
    let player = controlling_player(list, ctx, object);
    let ids = live_ids(list, &mut ctx.players.players[player].supply_warehouses);
    best_of(list, ctx, object, module, &ids, Some(max_distance))
}

/// `gainOneBox`'s announcement that the warehouse just emptied: whether
/// `findBestSupplyWarehouse` finds none, or one farther than a quarter of
/// the scan distance. Only a voice hangs on it, so the gone objects stay
/// in the player's list here (the next real search drops them).
pub(crate) fn supplies_depleted_far(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let is_warehouse = |d: &ModuleData| matches!(d, ModuleData::SupplyWarehouseDockUpdate(_));
    let best = match preferred_dock(list, ctx, object, module, is_warehouse)? {
        Some(dock) => Some(dock),
        None => {
            let scan = warehouse_scan_distance(list, ctx, object, module);
            let player = controlling_player(list, ctx, object);
            let ids: Vec<ObjectId> = ctx.players.players[player]
                .supply_warehouses
                .iter()
                .copied()
                .filter(|&id| list.find(id).is_some())
                .collect();
            best_of(list, ctx, object, module, &ids, Some(scan * scan))?
        }
    };
    let Some(best) = best else {
        return Ok(true);
    };
    let (a, b) = (list.objects[object].position, list.objects[best].position);
    let delta = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
    Ok(length > warehouse_scan_distance(list, ctx, object, module) / 4.0)
}

/// The dock override of `findBestSupplyWarehouse` and `findBestSupplyCenter`:
/// the dock a player chose, if it has the right module and can be reached.
fn preferred_dock(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    is_kind: impl Fn(&ModuleData) -> bool,
) -> io::Result<Option<usize>> {
    let Some(dock) = list.find(ai(list, object, module).preferred_dock) else {
        return Ok(None);
    };
    let has_module = (0..list.objects[dock].modules.len())
        .any(|m| module_data(list, ctx, dock, m).is_some_and(&is_kind));
    if has_module && relative_cost(list, ctx, object, module, dock, &mut None)?.is_some() {
        return Ok(Some(dock));
    }
    Ok(None)
}

/// `findBestSupplyCenter`: the cheapest in the list's order, however far.
fn find_best_supply_center(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<usize>> {
    let is_center = |d: &ModuleData| matches!(d, ModuleData::SupplyCenterDockUpdate(_));
    if let Some(dock) = preferred_dock(list, ctx, object, module, is_center)? {
        return Ok(Some(dock));
    }
    let player = controlling_player(list, ctx, object);
    let ids = live_ids(list, &mut ctx.players.players[player].supply_centers);
    best_of(list, ctx, object, module, &ids, None)
}

fn live_ids(list: &ObjectList, ids: &mut Vec<ObjectId>) -> Vec<ObjectId> {
    ids.retain(|&id| list.find(id).is_some());
    ids.clone()
}

fn best_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    ids: &[ObjectId],
    max_distance: Option<f32>,
) -> io::Result<Option<usize>> {
    let mut best: Option<(usize, f32)> = None;
    // Nothing changes during the search, so the truck's availability is
    // asked once.
    let mut available = None;
    for &id in ids {
        let dest = list.find(id).expect("a live id");
        let Some(cost) = relative_cost(list, ctx, object, module, dest, &mut available)? else {
            continue;
        };
        if best.is_none_or(|(_, b)| cost < b) && max_distance.is_none_or(|max| cost < max) {
            best = Some((dest, cost));
        }
    }
    Ok(best.map(|(dest, _)| dest))
}

/// `isCurrentlyFerryingSupplies`.
pub(crate) fn is_currently_ferrying_supplies(state: Option<SupplyTruckState>) -> bool {
    matches!(
        state,
        Some(SupplyTruckState::Wanting | SupplyTruckState::Docking)
    )
}
