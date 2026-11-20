// Based on EA's DockUpdate.cpp, SupplyWarehouseDockUpdate.cpp and
// SupplyCenterDockUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DockUpdate` on supply warehouses and centers: the queue of approach
//! positions, one active docker at a time, and what a docker does there.
//! The model conditions are kept for the art's bones; the drawable's own
//! part of the update and the money's floating text are the client's.

use crate::ai::{ai, ai_mut};
use crate::art::{condition_bit, object_transform, pristine_bone_transforms};
use crate::build_assistant::ANY_Z_DELTA;
use crate::destroy::destroy_object;
use crate::minefield::bounding_circle_radius;
use crate::module::ModuleState;
use crate::object::{set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::partition::boundary_distance_2d;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data, template_mask};
use oxide_hour_data::module::{DockUpdateModuleData, ModuleData};
use std::io;

/// `DYNAMIC_APPROACH_VECTOR_FLAG`: as many approach positions as dockers.
const DYNAMIC_APPROACH_VECTOR_FLAG: i32 = -1;
/// `DEFAULT_APPROACH_VECTOR_SIZE`.
const DEFAULT_APPROACH_VECTOR_SIZE: usize = 10;
/// `FindPositionOptions`' default `maxZDelta`.
/// `OBJECT_STATUS_STEALTHED`.
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;

/// `DockUpdate`'s state, with `SupplyWarehouseDockUpdate`'s
/// `m_boxesStored`; a center keeps no boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct Dock {
    pub is_warehouse: bool,
    /// A `RepairDockUpdate`, neither warehouse nor center.
    pub is_repair: bool,
    /// `RepairDockUpdate::m_lastRepair`.
    pub last_repair: ObjectId,
    /// `RepairDockUpdate::m_healthToAddPerFrame`.
    pub health_to_add_per_frame: f32,
    pub boxes_stored: i32,
    /// `m_dockOpen`: nothing closes a dock yet.
    pub dock_open: bool,
    pub positions_loaded: bool,
    pub number_approach_position_bones: i32,
    pub number_approach_positions: i32,
    pub enter_position: [f32; 3],
    pub dock_position: [f32; 3],
    pub exit_position: [f32; 3],
    pub approach_positions: Vec<[f32; 3]>,
    pub approach_position_owners: Vec<ObjectId>,
    pub approach_position_reached: Vec<bool>,
    pub active_docker: ObjectId,
    pub docker_inside: bool,
    /// `m_dockCrippled`: nothing cripples a dock yet.
    pub dock_crippled: bool,
}

impl Dock {
    /// `DockUpdate::DockUpdate`.
    pub(crate) fn new(data: &DockUpdateModuleData, is_warehouse: bool, boxes_stored: i32) -> Self {
        let number = data.number_approach_positions;
        let size = if number != DYNAMIC_APPROACH_VECTOR_FLAG {
            number.max(0) as usize
        } else {
            DEFAULT_APPROACH_VECTOR_SIZE
        };
        Self {
            is_warehouse,
            is_repair: false,
            last_repair: INVALID_ID,
            health_to_add_per_frame: 0.0,
            boxes_stored,
            dock_open: true,
            positions_loaded: false,
            number_approach_position_bones: -1,
            number_approach_positions: number,
            enter_position: [0.0; 3],
            dock_position: [0.0; 3],
            exit_position: [0.0; 3],
            approach_positions: vec![[0.0; 3]; size],
            approach_position_owners: vec![INVALID_ID; size],
            approach_position_reached: vec![false; size],
            active_docker: INVALID_ID,
            docker_inside: false,
            dock_crippled: false,
        }
    }

    /// `isClearToApproach`.
    pub(crate) fn is_clear_to_approach(&self, docker: ObjectId) -> bool {
        self.number_approach_positions == DYNAMIC_APPROACH_VECTOR_FLAG
            || self
                .approach_position_owners
                .iter()
                .any(|&owner| owner == INVALID_ID || owner == docker)
    }

    /// `isClearToAdvance`.
    pub(crate) fn is_clear_to_advance(&self, docker: ObjectId, index: i32) -> bool {
        if index < 0 {
            return false;
        }
        let index = index as usize;
        docker == self.approach_position_owners[index]
            && self.approach_position_reached[index]
            && index > 0
            && self.approach_position_owners[index - 1] == INVALID_ID
    }

    /// `onApproachReached`.
    pub(crate) fn on_approach_reached(&mut self, docker: ObjectId) {
        if let Some(index) = self
            .approach_position_owners
            .iter()
            .position(|&owner| owner == docker)
        {
            self.approach_position_reached[index] = true;
        }
    }
}

/// The module of an object's dock, its `getDockUpdateInterface`, among
/// those ported.
pub(crate) fn dock_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Dock(_)))
}

pub(crate) fn dock(list: &ObjectList, object: usize, module: usize) -> &Dock {
    match &list.objects[object].modules[module].state {
        ModuleState::Dock(state) => state,
        _ => unreachable!("a dock"),
    }
}

pub(crate) fn dock_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut Dock {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Dock(state) => state,
        _ => unreachable!("a dock"),
    }
}

/// `DockUpdateInterface::setDockCrippled`: a crippled dock lets no docker
/// in until the flag is cleared.
pub(crate) fn set_crippled(list: &mut ObjectList, object: usize, crippled: bool) {
    if let Some(module) = dock_module(list, object) {
        dock_mut(list, object, module).dock_crippled = crippled;
    }
}

/// `DockUpdate::update`, every frame: a dock with no active docker, and
/// not crippled, lets in the first docker to have reached its approach
/// position.
pub(crate) fn update(list: &mut ObjectList, object: usize, module: usize) -> u32 {
    let state = dock_mut(list, object, module);
    if state.active_docker == INVALID_ID && !state.dock_crippled {
        if let Some(index) = state.approach_position_reached.iter().position(|&r| r) {
            state.active_docker = state.approach_position_owners[index];
        }
    }
    UPDATE_SLEEP_NONE
}

/// `loadDockPositions`: the art's `DockStart`, `DockAction` and `DockEnd`
/// and its numbered `DockWaiting` bones, unless the object ignores them or
/// its approach positions are dynamic. Every dock here has a drawable;
/// missing art finds no bones.
fn load_dock_positions(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "IGNORE_DOCKING_BONES") {
        let state = dock_mut(list, object, module);
        state.number_approach_position_bones = 0;
        state.positions_loaded = true;
        return Ok(());
    }
    let one = |list: &ObjectList, name: &[u8]| -> io::Result<Option<[f32; 3]>> {
        let bones = pristine_bone_transforms(list, ctx, object, name, 0, 1)?;
        Ok(bones.first().map(|bone| bone.translation()))
    };
    let enter = one(list, b"DockStart")?;
    let at_dock = one(list, b"DockAction")?;
    let exit = one(list, b"DockEnd")?;
    let number = dock(list, object, module).number_approach_positions;
    let waiting = if number != DYNAMIC_APPROACH_VECTOR_FLAG {
        Some(pristine_bone_transforms(
            list,
            ctx,
            object,
            b"DockWaiting",
            1,
            number as usize,
        )?)
    } else {
        None
    };
    let state = dock_mut(list, object, module);
    if let Some(enter) = enter {
        state.enter_position = enter;
    }
    if let Some(at_dock) = at_dock {
        state.dock_position = at_dock;
    }
    if let Some(exit) = exit {
        state.exit_position = exit;
    }
    match waiting {
        Some(bones) => {
            state.number_approach_position_bones = bones.len() as i32;
            for (index, position) in state.approach_positions.iter_mut().enumerate() {
                *position = bones.get(index).map_or([0.0; 3], |b| b.translation());
            }
        }
        None => state.number_approach_position_bones = 0,
    }
    state.positions_loaded = true;
    Ok(())
}

fn load_if_needed(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if !dock(list, object, module).positions_loaded {
        load_dock_positions(list, ctx, object, module)?;
    }
    Ok(())
}

/// The boneless dock bias: half the dock's major radius from its center
/// toward the docker (`reference/ea-DockUpdate.cpp:460-474`). The exact
/// Golden frame-1191 dock is at `[170, 1700, 3.75]`, the Chinook at
/// `[274.75449, 1609.77698, 54.92334]`, and the radius `50`, giving
/// `[187.76474, 1684.69958, 12.428205]`.
pub fn boneless_dock_working_position(
    dock: [f32; 3],
    docker: [f32; 3],
    major_radius: f32,
) -> [f32; 3] {
    let v = [
        docker[0] - dock[0],
        docker[1] - dock[1],
        docker[2] - dock[2],
    ];
    // Vector3::Normalize.
    let len2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let scale = if len2 != 0.0 {
        oxide_hour_core::fast_math::inv_sqrt(len2)
    } else {
        1.0
    };
    let radius = major_radius / 2.0;
    let mut working = dock;
    for axis in 0..3 {
        working[axis] += v[axis] * scale * radius;
    }
    working
}

/// `computeApproachPosition`: the bone in the world (a dock without bones
/// biased toward the docker by half its major radius), then a clean spot
/// the docker can reach around it, else that place itself. An airborne
/// docker may approach over the dock itself.
fn compute_approach_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    index: usize,
    for_whom: usize,
) -> io::Result<[f32; 3]> {
    load_if_needed(list, ctx, object, module)?;
    let state = dock(list, object, module);
    let bone = state.approach_positions[index];
    let boneless = state.number_approach_position_bones == 0;
    let mut working = object_transform(list, object).bone_pos_to_world_retail(bone);
    if boneless {
        working = boneless_dock_working_position(
            list.objects[object].position,
            list.objects[for_whom].position,
            list.objects[object].geometry.major_radius,
        );
    }
    // `if( forWhom->isUsingAirborneLocomotor() ) fpOptions.ignoreObject =
    // getObject();` (reference/ea-DockUpdate.cpp:476-481): a flyer may
    // approach right over the dock instead of being sent around it.
    let ignore =
        crate::ai::mood::is_using_airborne_locomotor(list, ctx, for_whom).then_some(object);
    Ok(
        crate::build_assistant::find_position_around_ignoring_object(
            list,
            ctx,
            working,
            100.0,
            ANY_Z_DELTA,
            Some(for_whom),
            ignore,
        )?
        .unwrap_or(working),
    )
}

/// `reserveApproachPosition`: the docker's own or the first free position,
/// a dynamic dock growing when full. Where to go and its index, or none
/// when the dock is full.
pub(crate) fn reserve_approach_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    docker: usize,
) -> io::Result<Option<([f32; 3], i32)>> {
    load_if_needed(list, ctx, object, module)?;
    let id = list.objects[docker].id;
    let state = dock_mut(list, object, module);
    let found = state
        .approach_position_owners
        .iter()
        .position(|&owner| owner == id || owner == INVALID_ID);
    let index = match found {
        Some(index) => index,
        None if state.number_approach_positions == DYNAMIC_APPROACH_VECTOR_FLAG => {
            state.approach_positions.push([0.0; 3]);
            state.approach_position_owners.push(INVALID_ID);
            state.approach_position_reached.push(false);
            let index = state.approach_position_owners.len() - 1;
            load_dock_positions(list, ctx, object, module)?;
            index
        }
        None => return Ok(None),
    };
    dock_mut(list, object, module).approach_position_owners[index] = id;
    let position = compute_approach_position(list, ctx, object, module, index, docker)?;
    Ok(Some((position, index as i32)))
}

/// `advanceApproachPosition`: the docker moves up a free place.
pub(crate) fn advance_approach_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    docker: usize,
    index: i32,
) -> io::Result<Option<([f32; 3], i32)>> {
    load_if_needed(list, ctx, object, module)?;
    if index <= 0 {
        return Ok(None);
    }
    let his = index as usize;
    let previous = his - 1;
    let id = list.objects[docker].id;
    let state = dock_mut(list, object, module);
    if state.approach_position_owners[previous] != INVALID_ID {
        return Ok(None);
    }
    state.approach_position_owners[previous] = id;
    state.approach_position_reached[previous] = false;
    state.approach_position_owners[his] = INVALID_ID;
    state.approach_position_reached[his] = false;
    let position = compute_approach_position(list, ctx, object, module, previous, docker)?;
    Ok(Some((position, previous as i32)))
}

/// `getEnterPosition`, `getDockPosition` and `getExitPosition`: without a
/// `DockStart` bone the docker is fine where it is, except that
/// `getEnterPosition` recenters a flying one on the dock; otherwise the
/// bone in the world.
pub(crate) fn inner_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    docker: usize,
    pick: fn(&Dock) -> [f32; 3],
) -> io::Result<[f32; 3]> {
    load_if_needed(list, ctx, object, module)?;
    let state = dock(list, object, module);
    if state.enter_position == [0.0; 3] {
        // `getEnterPosition` is the only one of the three that recenters a
        // flyer, and the cleared, active docker is the one moving in: not
        // yet inside, and not on its way out after `cancelDock`.
        let id = list.objects[docker].id;
        let moving_in = !state.docker_inside && state.active_docker == id;
        let airborne = crate::ai::mood::is_using_airborne_locomotor(list, ctx, docker);
        if moving_in && airborne {
            return Ok(list.objects[object].position);
        }
        return Ok(list.objects[docker].position);
    }
    let bone = pick(state);
    Ok(object_transform(list, object).bone_pos_to_world_retail(bone))
}

fn clear_and_set_conditions(list: &mut ObjectList, object: usize, clear: u128, set: u128) {
    let conditions = &mut list.objects[object].module_conditions;
    *conditions = (*conditions & !clear) | set;
}

fn both_conditions(list: &mut ObjectList, dock: usize, docker: usize, clear: u128, set: u128) {
    clear_and_set_conditions(list, dock, clear, set);
    clear_and_set_conditions(list, docker, clear, set);
}

/// `onEnterReached`: the docker is inside and gives up its queue place.
pub(crate) fn on_enter_reached(list: &mut ObjectList, object: usize, module: usize, docker: usize) {
    both_conditions(
        list,
        object,
        docker,
        condition_bit("DOCKING_ENDING"),
        condition_bit("DOCKING_BEGINNING") | condition_bit("DOCKING"),
    );
    let id = list.objects[docker].id;
    let state = dock_mut(list, object, module);
    state.docker_inside = true;
    if let Some(index) = state
        .approach_position_owners
        .iter()
        .position(|&owner| owner == id)
    {
        state.approach_position_owners[index] = INVALID_ID;
        state.approach_position_reached[index] = false;
    }
}

/// `onDockReached`.
pub(crate) fn on_dock_reached(list: &mut ObjectList, object: usize, docker: usize) {
    both_conditions(
        list,
        object,
        docker,
        condition_bit("DOCKING_BEGINNING"),
        condition_bit("DOCKING_ACTIVE"),
    );
}

/// `onExitReached`.
pub(crate) fn on_exit_reached(list: &mut ObjectList, object: usize, module: usize, docker: usize) {
    both_conditions(
        list,
        object,
        docker,
        condition_bit("DOCKING_ACTIVE") | condition_bit("DOCKING"),
        condition_bit("DOCKING_ENDING"),
    );
    let id = list.objects[docker].id;
    let state = dock_mut(list, object, module);
    state.docker_inside = false;
    if state.active_docker == id {
        state.active_docker = INVALID_ID;
    }
}

/// `cancelDock`: the docker gives up its queue places, and if active its
/// docking.
pub(crate) fn cancel_dock(list: &mut ObjectList, object: usize, module: usize, docker: usize) {
    let id = list.objects[docker].id;
    let state = dock_mut(list, object, module);
    for index in 0..state.approach_position_owners.len() {
        if state.approach_position_owners[index] == id {
            state.approach_position_owners[index] = INVALID_ID;
            state.approach_position_reached[index] = false;
        }
    }
    if state.active_docker == id {
        state.active_docker = INVALID_ID;
        state.docker_inside = false;
        let clear = condition_bit("DOCKING_ENDING")
            | condition_bit("DOCKING_BEGINNING")
            | condition_bit("DOCKING_ACTIVE")
            | condition_bit("DOCKING");
        both_conditions(list, object, docker, clear, 0);
    }
}

/// `SupplyTruckAIInterface::getActionDelayForDock`.
pub(crate) fn action_delay(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    docker: usize,
    docker_ai: usize,
    is_warehouse: bool,
) -> u32 {
    let (center, warehouse) = match module_data(list, ctx, docker, docker_ai) {
        Some(ModuleData::SupplyTruckAiUpdate(d)) => (d.center_delay, d.warehouse_delay),
        Some(ModuleData::WorkerAiUpdate(d)) => (d.center_delay, d.warehouse_delay),
        Some(ModuleData::ChinookAiUpdate(d)) => (d.supply.center_delay, d.supply.warehouse_delay),
        _ => (0, 0),
    };
    if is_warehouse {
        warehouse
    } else {
        center
    }
}

/// `gainOneBox`, unless full. Taking a source's last box announces it
/// (`SuppliesDepletedVoice`) when no warehouse is near; that search only
/// decides the voice.
fn gain_one_box(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    docker: usize,
    docker_ai: usize,
    remaining_stock: i32,
) -> io::Result<bool> {
    let (max, voice) = match module_data(list, ctx, docker, docker_ai) {
        Some(ModuleData::SupplyTruckAiUpdate(d)) => (d.max_boxes, &d.supplies_depleted_voice),
        Some(ModuleData::WorkerAiUpdate(d)) => (d.max_boxes, &d.supplies_depleted_voice),
        Some(ModuleData::ChinookAiUpdate(d)) => {
            (d.supply.max_boxes, &d.supply.supplies_depleted_voice)
        }
        _ => return Ok(false),
    };
    let voice = voice.clone();
    let state = ai_mut(list, docker, docker_ai);
    if state.number_boxes >= max {
        return Ok(false);
    }
    state.number_boxes += 1;
    if remaining_stock == 0
        && !voice.is_empty()
        && crate::ai::supply::supplies_depleted_far(list, ctx, docker, docker_ai)?
    {
        let id = list.objects[docker].id;
        list.fx_events.push(crate::fx_events::FxEvent::Sound {
            event: voice,
            object: Some(id),
            position: None,
            player: None,
        });
    }
    Ok(true)
}

/// `SupplyWarehouseDockUpdate::action`'s failure twitch:
/// `GameLogicRandomValue(-range, range)` with `range` a `Real` passed to
/// the integer overload, so the offsets are whole `0.4 * PATHFIND_CELL_SIZE_F`
/// cells in `-4..=4`.
fn warehouse_twitch(random: &mut oxide_hour_core::random::Random) -> (f32, f32) {
    let range = (0.4 * PATHFIND_CELL_SIZE_F) as i32;
    (
        random.inclusive_i32(-range, range) as f32,
        random.inclusive_i32(-range, range) as f32,
    )
}

/// `SupplyWarehouseDockUpdate::action`: a docker further than one of its
/// bounding diameters twitches and is done. Otherwise it takes a box,
/// and goes on while it can; the last box of a warehouse deleted when
/// empty destroys it.
fn warehouse_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    docker: usize,
    docker_ai: usize,
    delete_when_empty: bool,
) -> io::Result<bool> {
    if dock(list, object, module).boxes_stored == 0 {
        return Ok(false);
    }
    let diameter = bounding_circle_radius(&list.objects[docker].geometry) * 2.0;
    let close_enough = diameter * diameter;
    let (_, distance) = boundary_distance_2d(list, docker, object, 0.0);
    if distance > close_enough {
        let mut pos = list.objects[docker].position;
        let (twitch_x, twitch_y) = warehouse_twitch(ctx.random);
        pos[0] += twitch_x;
        pos[1] += twitch_y;
        set_position(list, ctx, docker, pos)?;
        return Ok(false);
    }
    dock_mut(list, object, module).boxes_stored -= 1;
    let remaining = dock(list, object, module).boxes_stored;
    if gain_one_box(list, ctx, docker, docker_ai, remaining)? {
        if dock(list, object, module).boxes_stored == 0 && delete_when_empty {
            destroy_object(list, ctx, object)?;
            return Ok(false);
        }
        return Ok(true);
    }
    dock_mut(list, object, module).boxes_stored += 1;
    Ok(false)
}

/// `getUpgradedSupplyBoost`: a worker's with its player's
/// `Upgrade_GLAWorkerShoes`, a Chinook's with `Upgrade_AmericaSupplyLines`,
/// others none.
fn upgraded_supply_boost(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    docker: usize,
    docker_ai: usize,
) -> i32 {
    let (boost, upgrade): (_, &[u8]) = match module_data(list, ctx, docker, docker_ai) {
        Some(ModuleData::WorkerAiUpdate(d)) => (d.upgraded_supply_boost, b"Upgrade_GLAWorkerShoes"),
        Some(ModuleData::ChinookAiUpdate(d)) => {
            (d.upgraded_supply_boost, b"Upgrade_AmericaSupplyLines")
        }
        _ => return 0,
    };
    let player = controlling_player(list, ctx, docker);
    let shoes = ctx.upgrades.find(upgrade, ctx.name_keys).map(template_mask);
    if shoes.is_some_and(|m| ctx.players.players[player].upgrades_completed & m != 0) {
        boost
    } else {
        0
    }
}

/// The `displayMoney` test of the deposits' floating text: a stealthed
/// object not detected shows it only to the local player controlling it.
pub(crate) fn hidden_cash(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
    let status = list.objects[object].status;
    (status & OBJECT_STATUS_STEALTHED != 0 && status & OBJECT_STATUS_DETECTED == 0)
        .then(|| controlling_player(list, ctx, object))
}

/// `SupplyCenterDockUpdate::action`: the docker's boxes and any boost
/// become the center's player's money, at once. Stealth a stealthed
/// center would grant is not ported.
fn center_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    docker: usize,
    docker_ai: usize,
    grant_stealth_frames: u32,
) -> io::Result<bool> {
    let mut value = upgraded_supply_boost(list, ctx, docker, docker_ai);
    let owner = controlling_player(list, ctx, object);
    let state = ai_mut(list, docker, docker_ai);
    value += state.number_boxes * ctx.base_value_per_supply_box;
    state.number_boxes = 0;
    if value > 0 {
        let player = &mut ctx.players.players[owner];
        player.money = player.money.wrapping_add(value as u32);
        player.money_earned = player.money_earned.wrapping_add(value);
        if grant_stealth_frames > 0 && list.objects[object].status & OBJECT_STATUS_STEALTHED != 0 {
            crate::stealth::grant_temporary_stealth(list, ctx, docker, grant_stealth_frames)?;
        }
        // The money floating at the docker's foot, in the center's
        // player's colour (`GameMakeColor( 0, 0, 0, 230 )` adds nothing
        // to an opaque colour).
        let [x, y, _] = list.objects[docker].position;
        list.fx_events
            .push(crate::fx_events::FxEvent::FloatingCash {
                amount: value,
                position: [x, y, crate::terrain::ground_height(ctx.terrain, x, y)],
                color: ctx.players.players[owner].color | 0xe600_0000,
                only_for: hidden_cash(list, ctx, object),
                jitter: [0.0; 2],
            });
    }
    Ok(false)
}

/// `RepairDockUpdate::action` (`RepairDockUpdate.cpp:113-158`): the
/// first action of a repair fixes the rate at which the missing health
/// returns over the dock's full-heal time; a docker at full health is
/// done, and otherwise heals by that rate from the dock, and its drone,
/// if any, by its whole maximum. `m_lastRepair` only ever compares with
/// zero (`INVALID_ID`), as the original does, so the rate is fixed once
/// per repair.
fn repair_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    docker: usize,
    drone: Option<usize>,
    frames_for_full_heal: f32,
) -> io::Result<bool> {
    let health = |list: &ObjectList, at: usize| match list.objects[at]
        .body
        .map(|m| &list.objects[at].modules[m].state)
    {
        Some(ModuleState::ActiveBody(body)) => Some((body.current_health, body.max_health)),
        _ => None,
    };
    let Some((current, max)) = health(list, docker) else {
        return Ok(false);
    };
    let docker_id = list.objects[docker].id;
    let state = dock_mut(list, object, module);
    if state.last_repair == INVALID_ID {
        state.last_repair = docker_id;
        state.health_to_add_per_frame = (max - current) / frames_for_full_heal;
    }
    if current >= max {
        state.last_repair = INVALID_ID;
        return Ok(false);
    }
    let amount = state.health_to_add_per_frame;
    crate::body::attempt_healing(list, ctx, docker, amount, Some(object))?;
    if let Some(drone) = drone {
        if let Some((_, drone_max)) = health(list, drone) {
            crate::body::attempt_healing(list, ctx, drone, drone_max, Some(object))?;
        }
    }
    Ok(true)
}

/// `DockUpdateInterface::action`: whether the docker stays for more.
pub(crate) fn action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    docker: usize,
    docker_ai: usize,
    drone: Option<usize>,
) -> io::Result<bool> {
    if let Some(ModuleData::RepairDockUpdate(d)) = module_data(list, ctx, object, module) {
        let frames = d.frames_for_full_heal;
        return repair_action(list, ctx, object, module, docker, drone, frames);
    }
    debug_assert!(ai(list, docker, docker_ai).supply_truck.is_some());
    match module_data(list, ctx, object, module) {
        Some(ModuleData::SupplyWarehouseDockUpdate(d)) => {
            let delete_when_empty = d.delete_when_empty;
            warehouse_action(
                list,
                ctx,
                object,
                module,
                docker,
                docker_ai,
                delete_when_empty,
            )
        }
        Some(ModuleData::SupplyCenterDockUpdate(d)) => {
            let frames = d.grant_temporary_stealth_frames;
            center_action(list, ctx, object, docker, docker_ai, frames)
        }
        _ => unreachable!("a supply dock"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_core::random::Random;

    /// `SupplyWarehouseDockUpdate.cpp:102-103`: the two failure-twitch
    /// draws are the integer overload, not `GameLogicRandomValueReal`.
    #[test]
    fn a_failing_warehouse_dock_twitches_by_integer_cell_offsets() {
        let range = (0.4 * PATHFIND_CELL_SIZE_F) as i32;
        let mut random = Random::new(0x5EED);
        let mut expected = Random::new(0x5EED);
        for _ in 0..64 {
            assert_eq!(
                warehouse_twitch(&mut random),
                (
                    expected.inclusive_i32(-range, range) as f32,
                    expected.inclusive_i32(-range, range) as f32
                )
            );
        }
    }
}
