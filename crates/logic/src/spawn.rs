// Based on EA's SpawnBehavior.cpp and .h, QueueProductionExitUpdate.cpp and
// MobMemberSlavedUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpawnBehavior`, an object that makes and replaces its slaves: a
//! Stinger site's soldiers, a mob's members; `SpawnPointProductionExitUpdate`,
//! the exit that puts them at the art's spawn points; and `SlavedUpdate`,
//! a slave's side.

use crate::ai::ai;
use crate::ai::moving::{ai_follow_path, ai_move_to_position, locomotor_distance_to_goal};
use crate::art::{condition_bit, object_transform, pristine_bone_transforms, Matrix3D};
use crate::body;
use crate::contain::relationship;
use crate::module::{
    CommandSource, ModuleState, LOCOMOTORSET_NORMAL, LOCOMOTORSET_PANIC, LOCOMOTORSET_WANDER,
};
use crate::object::{
    new_object, set_orientation, set_position, set_veterancy_level, NewObjectContext, ObjectId,
    ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::pathfind::{add_object_to_pathfind_map, ai_module, goal_position, PATHFIND_CELL_SIZE_F};
use crate::physics::DISABLED_UNMANNED;
use crate::player::Relationship;
use crate::properties::{clear_disabled, set_disabled, DISABLED_HELD};
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{
    ModuleData, SlavedUpdateModuleData, SpawnBehaviorModuleData,
    SpawnPointProductionExitUpdateModuleData, SupplyCenterProductionExitUpdateModuleData,
};
use std::f32::consts::PI;
use std::io;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

/// `OBJECT_STATUS_UNSELECTABLE` and `OBJECT_STATUS_STEALTHED`.
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;

/// `OBJECT_STATUS_MASKED`.
const OBJECT_STATUS_MASKED: u128 = 1 << 22;

/// `MAX_SPAWN_POINTS`.
const MAX_SPAWN_POINTS: usize = 10;

/// `OBJECT_STATUS_SOLD` and `OBJECT_STATUS_RECONSTRUCTING`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_RECONSTRUCTING: u128 = 1 << 21;

/// `SPAWN_UPDATE_RATE`: half a second between spawning checks.
const SPAWN_UPDATE_RATE: i32 = 15;

/// `NONE_SPAWNED_YET`.
pub const NONE_SPAWNED_YET: u32 = 0xffff_ffff;

/// A `SpawnBehavior`'s state. It has no slaves yet, nor a template to
/// make next (the first of its names until it makes one).
#[derive(Debug, Clone, PartialEq)]
pub struct Spawn {
    pub frames_to_wait: i32,
    pub one_shot_countdown: i32,
    pub active: bool,
    /// `m_replacementTimes`: the frames after which each slave is made.
    pub replacement_times: Vec<i32>,
    pub initial_burst_countdown: i32,
    pub initial_burst_times_inited: bool,
    pub spawn_count: u32,
    /// `m_templateNameIterator`: the index of the name to make next.
    pub template_index: usize,
    /// `m_spawnIDs`: the slaves made, in order.
    pub spawn_ids: Vec<ObjectId>,
    /// `m_selfTaskingSpawnCount`, counted by the aggregate states.
    pub self_tasking_spawn_count: u32,
}

impl Spawn {
    /// The constructor's state.
    pub(crate) fn new(data: &SpawnBehaviorModuleData) -> Self {
        Self {
            frames_to_wait: 0,
            one_shot_countdown: if data.is_one_shot {
                data.spawn_number
            } else {
                -1
            },
            active: true,
            replacement_times: Vec::new(),
            initial_burst_countdown: data.initial_burst,
            initial_burst_times_inited: false,
            spawn_count: NONE_SPAWNED_YET,
            template_index: 0,
            spawn_ids: Vec::new(),
            self_tasking_spawn_count: 0,
        }
    }
}

fn spawn(list: &mut ObjectList, object: usize, module: usize) -> &mut Spawn {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Spawn(spawn) => spawn,
        _ => unreachable!("a SpawnBehavior module"),
    }
}

/// `SpawnBehavior::update`, every frame. A mob first takes its members'
/// aggregate states ([`compute_aggregate_states`]). The first update sets each slave's replacement time: with an
/// initial burst, whether the spawner was produced (a map object was
/// not, so 0), as the original pushes that rather than the birth frame
/// it computes; otherwise the slave's index. Then every half second, if
/// it should spawn, each slave whose time has passed is made, its time
/// dropped if it was. A spawner that is turned off, under construction,
/// sold or the neutral player's does not spawn, and a one-shot spawner
/// being reconstructed turns itself off.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> io::Result<u32> {
    if data.aggregate_health {
        compute_aggregate_states(list, ctx, object, module, data)?;
    }
    // `getProducerID() != INVALID_ID`: made by a production module
    // rather than placed by a script or the world builder. The original
    // pushes this boolean, not the birth frame it computes.
    let runtime_produced = list.objects[object].producer != INVALID_ID;
    let s = spawn(list, object, module);
    if !s.initial_burst_times_inited {
        s.initial_burst_times_inited = true;
        let runtime_produced = i32::from(runtime_produced);
        for index in 0..data.spawn_number {
            s.replacement_times.push(if data.initial_burst > 0 {
                runtime_produced
            } else {
                index
            });
        }
    }
    s.frames_to_wait -= 1;
    if s.frames_to_wait > 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    s.frames_to_wait = SPAWN_UPDATE_RATE;
    if should_try_to_spawn(list, ctx, object, module, data) {
        let mut index = 0;
        while index < spawn(list, object, module).replacement_times.len() {
            let time = spawn(list, object, module).replacement_times[index];
            if ctx.frame as i64 > time as i64 && create_spawn(list, ctx, object, module, data)? {
                spawn(list, object, module).replacement_times.remove(index);
            } else {
                index += 1;
            }
        }
        let s = spawn(list, object, module);
        if data.is_one_shot && s.one_shot_countdown <= 0 {
            s.active = false;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `SpawnBehavior::computeAggregateStates`: of its slaves still there,
/// the self-tasking mob members are counted; whichever of a slave and the
/// spawner has the lower veterancy level (the spawner's as it starts)
/// takes the other's; and the spawner's health becomes the slaves'
/// share of what as many as it spawns would have at their average
/// maximum health (`setInitialHealth`'s whole percent), none without
/// slaves, as on its first update, before it makes them (a stock mob's
/// immortal body keeps a hit point). It is masked,
/// so no enemy shoots at it. The selection the mob shares (no drawable
/// is selected as a game starts) and the health box offset, the slaves'
/// average position, are the client's.
fn compute_aggregate_states(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> io::Result<()> {
    let level = list.objects[object].veterancy_level;
    let (mut count, mut self_tasking) = (0, 0);
    let (mut health, mut max_health) = (0.0f32, 0.0f32);
    for id in spawn(list, object, module).spawn_ids.clone() {
        let Some(slave) = list.find(id) else {
            continue;
        };
        let tasking = list.objects[slave]
            .modules
            .iter()
            .find_map(|m| match m.state {
                ModuleState::MobMemberSlaved {
                    is_self_tasking, ..
                } => Some(is_self_tasking),
                ModuleState::Slaved { .. } => Some(false),
                _ => None,
            });
        self_tasking += u32::from(tasking == Some(true));
        let slave_level = list.objects[slave].veterancy_level;
        if slave_level > level {
            set_veterancy_level(list, object, slave_level, ctx)?;
        } else if slave_level < level {
            set_veterancy_level(list, slave, level, ctx)?;
        }
        health += body::health(&list.objects[slave]);
        max_health += body::max_health(&list.objects[slave]);
        count += 1;
    }
    spawn(list, object, module).self_tasking_spawn_count = self_tasking;
    let percent = if count > 0 {
        let perfect_total_health = max_health / count as f32 * data.spawn_number as f32;
        (100.0 * (health / perfect_total_health)) as i32
    } else {
        0
    };
    let thing = &ctx.things.templates[list.objects[object].template];
    let o = &mut list.objects[object];
    body::set_initial_health(o, thing, &ctx.body, percent);
    o.status |= OBJECT_STATUS_MASKED;
    Ok(())
}

/// `SpawnBehavior::createSpawn`: through the spawner's exit, if it has a
/// door free, the next template in its list is made on the spawner's
/// team, its producer the spawner, enslaved to it and put out the door.
/// Only the spawn-point exit (a Stinger site's), the supply center's and
/// a tunnel's doors are ported (a tunnel's exit makes its slaves
/// selectable again), and leaving by budding ([`exit_by_budding`], a
/// mob's); reclaiming orphans is not.
/// `Player::onUnitCreated`'s score is not kept (nor read by the logic).
fn create_spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> io::Result<bool> {
    let exit = object_exit(list, ctx, object)?;
    if !reserve_via(list, ctx, object, exit)? {
        return Ok(false);
    }
    if data.can_reclaim_orphans && !data.is_one_shot {
        return Err(unsupported("reclaiming a spawner's orphans is not ported"));
    }
    let names = &data.spawn_template_names;
    let s = spawn(list, object, module);
    let name = names
        .get(s.template_index)
        .ok_or_else(|| unsupported("a spawner without a template is not ported"))?;
    let template = ctx
        .things
        .find_index(name)
        .ok_or_else(|| unsupported("a spawner's missing template is not ported"))?;
    let team = list.objects[object].team;
    let made = new_object(list, ctx, template, Some(team), 0)?;
    let player = controlling_player(list, ctx, made);
    crate::ai_team::on_unit_produced(list, ctx, player, object, made)?;
    let s = spawn(list, object, module);
    s.template_index += 1;
    if s.template_index == names.len() {
        s.template_index = 0;
    }
    let producer = list.objects[object].id;
    list.objects[made].producer = producer;
    enslave(list, ctx, made, object)?;
    let id = list.objects[made].id;
    spawn(list, object, module).spawn_ids.push(id);
    if data.exit_by_budding {
        exit_by_budding(list, ctx, object, module, exit, made)?;
    } else {
        exit_via(list, ctx, object, exit, made)?;
    }
    let s = spawn(list, object, module);
    if data.is_one_shot {
        s.one_shot_countdown -= 1;
    }
    s.spawn_count = if s.spawn_count == NONE_SPAWNED_YET {
        1
    } else {
        s.spawn_count + 1
    };
    Ok(true)
}

/// The exit's `reserveDoorForExit`.
fn reserve_via(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    exit: Exit,
) -> io::Result<bool> {
    match exit {
        Exit::SpawnPoint(exit) => reserve_door(list, ctx, object, exit),
        Exit::Queue(exit) => Ok(is_free_to_exit(list, object, exit)),
        // "Uses the same door for all production."
        Exit::FlightDeck(_) | Exit::Default(_) | Exit::SupplyCenter(_) | Exit::Tunnel(_) => {
            Ok(true)
        }
    }
}

/// `reserveDoorForExit` on the object's exit, for its production.
pub(crate) fn reserve_door_for_exit(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    let exit = object_exit(list, ctx, object)?;
    reserve_via(list, ctx, object, exit)
}

/// `exitObjectViaDoor` on the object's exit, for its production.
pub(crate) fn exit_object_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    made: usize,
) -> io::Result<()> {
    let exit = object_exit(list, ctx, object)?;
    exit_via(list, ctx, object, exit, made)
}

/// The exit's `exitObjectViaDoor`.
fn exit_via(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    exit: Exit,
    made: usize,
) -> io::Result<()> {
    match exit {
        Exit::SpawnPoint(exit) => exit_via_door(list, ctx, object, exit, made),
        Exit::SupplyCenter(exit) => exit_supply_center(list, ctx, object, exit, made),
        Exit::Tunnel(exit) => crate::contain::exit_tunnel(list, ctx, object, exit, made),
        Exit::Queue(exit) => exit_queue(list, ctx, object, exit, made),
        Exit::Default(exit) => exit_default(list, ctx, object, exit, made),
        Exit::FlightDeck(exit) => {
            crate::flight_deck::exit_object_via_door(list, ctx, object, exit, made)
        }
    }
}

/// `createSpawn` leaving by budding. While its initial burst lasts, a
/// spawner a structure produced puts the slave out of that structure's
/// exit (the exit's door is reserved but the result ignored, as in the
/// original) and counts the burst down; a map object has no producer,
/// and a producer that is no structure or has no exit falls through.
/// Otherwise the slave buds from the other slave closest to
/// the spawner (by their centers across the ground, closer than
/// 999,999.9), or from none: only a queue exit does anything
/// ([`exit_queue_by_budding`]); the others' `exitObjectByBudding` is
/// empty.
fn exit_by_budding(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    exit: Exit,
    made: usize,
) -> io::Result<()> {
    if spawn(list, object, module).initial_burst_countdown > 0 {
        if let Some(barracks) = list.find(list.objects[object].producer) {
            if crate::game_logic::is_kind_of(
                &ctx.things.templates[list.objects[barracks].template],
                "STRUCTURE",
            ) {
                if let Some(producer_exit) = producer_exit(list, ctx, barracks)? {
                    // The original reserves the producer's door but does not
                    // test whether one was free; the exit itself is asked to
                    // put the slave out and the burst counts down regardless.
                    let _free = reserve_via(list, ctx, barracks, producer_exit)?;
                    exit_via(list, ctx, barracks, producer_exit, made)?;
                    // Let the parent's producer exit him, but he thinks it
                    // was the spawner.
                    let producer = list.objects[object].id;
                    list.objects[made].producer = producer;
                    spawn(list, object, module).initial_burst_countdown -= 1;
                    return Ok(());
                }
            }
        }
    }
    let mut host = None;
    let mut closest = 999_999.9f32;
    for id in spawn(list, object, module).spawn_ids.clone() {
        let Some(slave) = list.find(id) else {
            continue;
        };
        if slave == made {
            continue;
        }
        let distance = crate::partition::center_distance_sqr_2d(list, slave, object);
        if distance < closest {
            closest = distance;
            host = Some(slave);
        }
    }
    if let Exit::Queue(exit) = exit {
        exit_queue_by_budding(list, ctx, object, exit, made, host)?;
    }
    Ok(())
}

/// `QueueProductionExitUpdate::isFreeToExit`: while it bursts, or once
/// its delay is over.
fn is_free_to_exit(list: &ObjectList, object: usize, module: usize) -> bool {
    let ModuleState::QueueExit {
        current_delay,
        current_burst_count,
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a QueueProductionExitUpdate");
    };
    current_burst_count > 0 || current_delay == 0
}

/// `QueueProductionExitUpdate::update`, every frame: free to exit, its
/// delay is over; otherwise it counts down.
pub(crate) fn update_queue_exit(list: &mut ObjectList, object: usize, module: usize) -> u32 {
    let free = is_free_to_exit(list, object, module);
    let ModuleState::QueueExit { current_delay, .. } =
        &mut list.objects[object].modules[module].state
    else {
        unreachable!("a QueueProductionExitUpdate");
    };
    if free {
        *current_delay = 0;
    } else {
        *current_delay -= 1;
    }
    UPDATE_SLEEP_NONE
}

/// `QueueProductionExitUpdate::exitObjectByBudding`: the new object
/// takes the host's position, orientation and layer, or without one the
/// exit's own position and orientation; its AI moves to where it stands
/// (so it moves off anyone there). The exit's delay starts, and one
/// fewer unit is left to burst.
fn exit_queue_by_budding(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
    host: Option<usize>,
) -> io::Result<()> {
    let from = host.unwrap_or(object);
    let (pos, angle) = (list.objects[from].position, list.objects[from].orientation);
    set_position(list, ctx, made, pos)?;
    set_orientation(list, ctx, made, angle)?;
    if let Some(host) = host {
        list.objects[made].layer = list.objects[host].layer;
    }
    if let Some(ai) = ai_module(list, made) {
        let pos = list.objects[made].position;
        crate::ai::moving::ai_move_to_position(list, ctx, made, ai, pos, CommandSource::Ai)?;
    }
    let Some(ModuleData::QueueProductionExitUpdate(d)) = module_data(list, ctx, object, module)
    else {
        unreachable!("a QueueProductionExitUpdate module");
    };
    let exit_delay = d.exit_delay;
    let ModuleState::QueueExit {
        current_delay,
        current_burst_count,
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a QueueProductionExitUpdate");
    };
    *current_delay = exit_delay;
    *current_burst_count = current_burst_count.saturating_sub(1);
    Ok(())
}

/// An object's exit: the module that puts its new objects out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    SpawnPoint(usize),
    SupplyCenter(usize),
    Default(usize),
    /// A `TunnelContain`'s, which always has a door free.
    Tunnel(usize),
    Queue(usize),
    FlightDeck(usize),
}

/// `Object::getObjectExitInterface`'s first behavior with an update exit.
fn behavior_exit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<Option<Exit>> {
    for module in 0..list.objects[object].modules.len() {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::SpawnPointProductionExitUpdate(_)) => {
                return Ok(Some(Exit::SpawnPoint(module)))
            }
            Some(ModuleData::SupplyCenterProductionExitUpdate(_)) => {
                return Ok(Some(Exit::SupplyCenter(module)))
            }
            Some(ModuleData::DefaultProductionExitUpdate(_)) => {
                return Ok(Some(Exit::Default(module)))
            }
            Some(ModuleData::FlightDeckBehavior(_)) => return Ok(Some(Exit::FlightDeck(module))),
            Some(ModuleData::ParkingPlaceBehavior(_)) => {
                return Err(unsupported("leaving by a parking place is not ported"))
            }
            Some(ModuleData::QueueProductionExitUpdate(_)) => return Ok(Some(Exit::Queue(module))),
            _ => {}
        }
    }
    Ok(None)
}

/// The contain exit, of a tunnel alone.
fn tunnel_exit(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<Exit> {
    for module in 0..list.objects[object].modules.len() {
        if let Some(ModuleData::TunnelContain(_)) = module_data(list, ctx, object, module) {
            return Some(Exit::Tunnel(module));
        }
    }
    None
}

/// `Object::getObjectExitInterface`: the first behavior with an update
/// exit, else the contain's. A flight deck's and parking place's exits and
/// other contains' are not ported.
fn object_exit(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> io::Result<Exit> {
    if let Some(exit) = behavior_exit(list, ctx, object)? {
        return Ok(exit);
    }
    tunnel_exit(list, ctx, object)
        .ok_or_else(|| unsupported("a spawner leaving through its contain is not ported"))
}

/// The exit a spawner's producer would put its slave out, if it has one.
fn producer_exit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<Option<Exit>> {
    Ok(behavior_exit(list, ctx, object)?.or_else(|| tunnel_exit(list, ctx, object)))
}

/// `getNaturalRallyPoint`, with its offset: two pathfinding cells further
/// out along the point, through the object's transform.
fn natural_rally_point(
    list: &ObjectList,
    object: usize,
    point: iron_dunes_data::fields::Coord3D,
) -> [f32; 3] {
    let p = [point.x, point.y, point.z];
    let len2 = p[0] * p[0] + p[1] * p[1] + p[2] * p[2];
    let mut offset = p;
    if len2 != 0.0 {
        let oolen = iron_dunes_core::fast_math::inv_sqrt(len2);
        offset = offset.map(|c| c * oolen);
    }
    let mut rally = p;
    for (r, o) in rally.iter_mut().zip(offset) {
        *r += o * (2.0 * PATHFIND_CELL_SIZE_F);
    }
    object_transform(list, object).transform_vector(rally)
}

/// `DefaultProductionExitUpdate::exitObjectViaDoor`: the new object stands
/// at the create point on the layer's ground, the factory's way and on its
/// layer, and is added to the pathfinder's map. Its AI follows the exit
/// production path to the natural rally point, ignoring the factory. No
/// rally point is set yet.
fn exit_default(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
) -> io::Result<()> {
    let Some(ModuleData::DefaultProductionExitUpdate(d)) = module_data(list, ctx, object, module)
    else {
        unreachable!("a DefaultProductionExitUpdate module");
    };
    let create = [
        d.unit_create_point.x,
        d.unit_create_point.y,
        d.unit_create_point.z,
    ];
    let (angle, layer) = (list.objects[object].orientation, list.objects[object].layer);
    let [x, y, _] = object_transform(list, object).transform_vector(create);
    let pos = [x, y, crate::ai::layer_height(list, ctx, x, y, layer)?];
    set_position(list, ctx, made, pos)?;
    set_orientation(list, ctx, made, angle)?;
    crate::object::set_layer(list, ctx, made, layer)?;
    add_object_to_pathfind_map(list, ctx, made);
    let rally = natural_rally_point(list, object, d.natural_rally_point);
    if let Some(ai) = ai_module(list, made) {
        let id = list.objects[object].id;
        ai_follow_path(
            list,
            ctx,
            made,
            ai,
            vec![rally],
            id,
            CommandSource::Ai,
            true,
        )?;
    }
    Ok(())
}

/// `QueueProductionExitUpdate::exitObjectViaDoor`: the new object stands
/// at the create point, on the ground unless the exit allows being made
/// in the air, and the factory's way. Made in the air, it takes the speed
/// of a producer with physics. It is added to the pathfinder's map, and its
/// AI follows the exit production path to the natural rally point, snapped
/// to its cell and doubled to keep units from stacking. The exit's delay
/// starts, and one fewer unit is left to burst. No rally point is set yet.
fn exit_queue(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
) -> io::Result<()> {
    /// `STARTING_PITCH_COEFF`.
    const STARTING_PITCH_COEFF: f32 = 0.04;
    let Some(ModuleData::QueueProductionExitUpdate(d)) = module_data(list, ctx, object, module)
    else {
        unreachable!("a QueueProductionExitUpdate module");
    };
    let create = [
        d.unit_create_point.x,
        d.unit_create_point.y,
        d.unit_create_point.z,
    ];
    let angle = list.objects[object].orientation;
    let [x, y, mut z] = object_transform(list, object).transform_vector(create);
    let ground = ground_height(ctx.terrain, x, y);
    let in_air = z != ground;
    if in_air && !d.allow_airborne_creation {
        z = ground;
    }
    set_position(list, ctx, made, [x, y, z])?;
    set_orientation(list, ctx, made, angle)?;
    if in_air {
        crate::contain::take_velocity_of(list, ctx, object, made, STARTING_PITCH_COEFF);
    }
    add_object_to_pathfind_map(list, ctx, made);
    let rally = natural_rally_point(list, object, d.natural_rally_point);
    let rally = crate::pathfind::destination::snap_position(list, ctx, made, rally)?;
    if let Some(ai) = ai_module(list, made) {
        let id = list.objects[object].id;
        let path = vec![rally, rally];
        ai_follow_path(list, ctx, made, ai, path, id, CommandSource::Ai, true)?;
    }
    let exit_delay = d.exit_delay;
    let ModuleState::QueueExit {
        current_delay,
        current_burst_count,
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a QueueProductionExitUpdate");
    };
    *current_delay = exit_delay;
    *current_burst_count = current_burst_count.saturating_sub(1);
    Ok(())
}

/// `SupplyCenterProductionExitUpdate::exitObjectViaDoor` (its one door
/// is always free): the new object stands at the create point, through
/// the spawner's transform and on the ground, facing the spawner's way,
/// and is added to the pathfinder's map. Its AI follows the exit
/// production path (`aiFollowExitProductionPath`) to the natural rally
/// point through the transform (no rally point is set as a game
/// starts), ignoring the spawner; a supply truck's forced wanting state
/// is not ported.
fn exit_supply_center(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
) -> io::Result<()> {
    let Some(ModuleData::SupplyCenterProductionExitUpdate(d)) =
        module_data(list, ctx, object, module)
    else {
        unreachable!("a SupplyCenterProductionExitUpdate module");
    };
    let d: &SupplyCenterProductionExitUpdateModuleData = d;
    let create = [
        d.unit_create_point.x,
        d.unit_create_point.y,
        d.unit_create_point.z,
    ];
    let angle = list.objects[object].orientation;
    let rally = [
        d.natural_rally_point.x,
        d.natural_rally_point.y,
        d.natural_rally_point.z,
    ];
    let transform = object_transform(list, object);
    let [x, y, _] = transform.transform_vector(create);
    let pos = [x, y, ground_height(ctx.terrain, x, y)];
    set_position(list, ctx, made, pos)?;
    set_orientation(list, ctx, made, angle)?;
    add_object_to_pathfind_map(list, ctx, made);
    let Some(ai) = ai_module(list, made) else {
        return Ok(());
    };
    let path = vec![transform.transform_vector(rally)];
    let id = list.objects[object].id;
    ai_follow_path(list, ctx, made, ai, path, id, CommandSource::Ai, true)?;
    // setForceWantingState, on a supply truck or worker.
    if let ModuleState::Ai(state) = &mut list.objects[made].modules[ai].state {
        if state.supply_truck.is_some() {
            state.force_wanting = true;
        }
    }
    Ok(())
}

/// `SpawnPointProductionExitUpdate`'s state: the art's spawn points in
/// the world, found when first asked, and who stands on each.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpawnPointExit {
    pub bones_initialized: bool,
    /// `m_worldCoordSpawnPoints` (x and y; z is set as a slave leaves).
    pub points: Vec<[f32; 2]>,
    pub angles: Vec<f32>,
    pub occupiers: [ObjectId; MAX_SPAWN_POINTS],
}

fn spawn_point_exit(list: &mut ObjectList, object: usize, module: usize) -> &mut SpawnPointExit {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SpawnPointExit(exit) => exit,
        _ => unreachable!("a SpawnPointProductionExitUpdate module"),
    }
}

/// `SpawnPointProductionExitUpdate::initializeBonePositions`: the bones
/// `<SpawnPointBone>01` onward, at most ten, through the object's
/// transform. The drawable is taken to exist.
fn initialize_bone_positions(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let Some(ModuleData::SpawnPointProductionExitUpdate(d)) =
        module_data(list, ctx, object, module)
    else {
        unreachable!("a SpawnPointProductionExitUpdate module");
    };
    let d: &SpawnPointProductionExitUpdateModuleData = d;
    let bones = pristine_bone_transforms(
        list,
        ctx,
        object,
        &d.spawn_point_bone_name,
        1,
        MAX_SPAWN_POINTS,
    )?;
    let transform = object_transform(list, object);
    let exit = spawn_point_exit(list, object, module);
    for bone in &bones {
        let world = Matrix3D::multiply(&transform, bone);
        let [x, y, _] = world.translation();
        exit.points.push([x, y]);
        exit.angles.push(world.z_rotation());
    }
    exit.bones_initialized = true;
    Ok(())
}

/// `SpawnPointProductionExitUpdate::reserveDoorForExit`: whether a spot
/// is free once those whose occupier is gone are freed.
fn reserve_door(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    if !spawn_point_exit(list, object, module).bones_initialized {
        initialize_bone_positions(list, ctx, object, module)?;
    }
    let mut occupiers = spawn_point_exit(list, object, module).occupiers;
    let count = spawn_point_exit(list, object, module).points.len();
    for occupier in &mut occupiers[..count] {
        if *occupier != 0 && list.find(*occupier).is_none() {
            *occupier = 0;
        }
    }
    spawn_point_exit(list, object, module).occupiers = occupiers;
    Ok(occupiers[..count].contains(&0))
}

/// `SpawnPointProductionExitUpdate::exitObjectViaDoor`: the slave takes
/// the first free spot, on the spawner's layer there, facing the bone's
/// way; it is added to the pathfinder's map and held
/// in place.
fn exit_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
) -> io::Result<()> {
    let layer = list.objects[object].layer;
    let id = list.objects[made].id;
    let exit = spawn_point_exit(list, object, module);
    let count = exit.points.len();
    let Some(spot) = exit.occupiers[..count].iter().position(|&o| o == 0) else {
        return Ok(());
    };
    let [x, y] = exit.points[spot];
    let angle = exit.angles[spot];
    exit.occupiers[spot] = id;
    let pos = [x, y, crate::ai::layer_height(list, ctx, x, y, layer)?];
    set_position(list, ctx, made, pos)?;
    set_orientation(list, ctx, made, angle)?;
    list.objects[made].layer = layer;
    add_object_to_pathfind_map(list, ctx, made);
    set_disabled(list, made, DISABLED_HELD, ctx);
    Ok(())
}

/// The first slaved update's `onEnslave`: `SlavedUpdate` takes the
/// slaver, a guard point a random whole number of radians around it, and
/// makes the slave unselectable (a stealthed slaver's grant of stealth
/// is not ported); `MobMemberSlavedUpdate` takes the slaver.
/// The slaves still in the list, as `findObjectByID` finds them.
fn living_spawns(list: &ObjectList, object: usize, module: usize) -> Vec<usize> {
    let ModuleState::Spawn(spawn) = &list.objects[object].modules[module].state else {
        unreachable!("a SpawnBehavior module");
    };
    let ids = spawn.spawn_ids.clone();
    ids.into_iter().filter_map(|id| list.find(id)).collect()
}

/// `stopSlavedEffects` of a slave's first `SlavedUpdateInterface`, if it
/// has one, as `onSlaverDie` calls it.
fn on_slaver_die(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, slave: usize) {
    for module in 0..list.objects[slave].modules.len() {
        match &mut list.objects[slave].modules[module].state {
            ModuleState::Slaved {
                slaver,
                guard_point_offset,
                ..
            } => {
                *slaver = INVALID_ID;
                *guard_point_offset = [0.0; 3];
            }
            ModuleState::MobMemberSlaved { slaver, .. } => *slaver = INVALID_ID,
            _ => continue,
        }
        list.objects[slave].status &= !OBJECT_STATUS_UNSELECTABLE;
        clear_disabled(list, slave, DISABLED_HELD, ctx);
        return;
    }
}

/// `SlavedUpdate::onSlaverDie` of the slave's SlavedUpdate alone, as
/// `findUpdateModule` finds it by name: a held slave set free.
pub(crate) fn slaved_update_on_slaver_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    slave: usize,
) {
    let found = list.objects[slave]
        .modules
        .iter()
        .any(|m| matches!(m.state, ModuleState::Slaved { .. }));
    if found {
        on_slaver_die(list, ctx, slave);
    }
}

/// `SpawnBehavior::onDie`: the slaves hear, and forget their producer;
/// those that need their spawner die.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> io::Result<()> {
    let slaves = living_spawns(list, object, module);
    for &slave in &slaves {
        on_slaver_die(list, ctx, slave);
        list.objects[slave].producer = INVALID_ID;
    }
    if data.spawned_require_spawner {
        for slave in slaves {
            if !list.objects[slave].effectively_dead {
                crate::death::kill(list, ctx, slave)?;
            }
        }
    }
    Ok(())
}

/// `SpawnBehavior::onDelete`: destroyed itself, it destroys the living
/// slaves that need it.
pub(crate) fn on_delete(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> io::Result<()> {
    if data.spawned_require_spawner {
        for slave in living_spawns(list, object, module) {
            if !list.objects[slave].effectively_dead {
                crate::destroy::destroy_object(list, ctx, slave)?;
            }
        }
    }
    Ok(())
}

/// `SpawnBehavior::onDamage` and `onSlaverDamage`: only a slave with a
/// `ProneUpdate` cares, as `aiGoProne` does nothing else, and none is
/// ported.
pub(crate) fn on_damage(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    for slave in living_spawns(list, object, module) {
        let o = &list.objects[slave];
        let thing = &ctx.things.templates[o.template];
        let prone = thing
            .behavior_modules
            .iter()
            .any(|m| m.name == b"ProneUpdate");
        if prone {
            return Err(unsupported("a slave going prone is not ported"));
        }
    }
    Ok(())
}

/// `SpawnBehavior::onSpawnDeath`: its replacement is due after the delay,
/// and one that lives by its slaves' health is gone with the last of them,
/// destroyed rather than killed, the kill scored.
pub(crate) fn on_spawn_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
    dead: ObjectId,
    source: Option<usize>,
) -> io::Result<()> {
    let frame = ctx.frame;
    let state = spawn(list, object, module);
    let Some(at) = state.spawn_ids.iter().position(|&id| id == dead) else {
        return Ok(());
    };
    state
        .replacement_times
        .push(data.spawn_replace_delay as i32 + frame as i32);
    state.spawn_ids.remove(at);
    state.spawn_count = state.spawn_count.wrapping_sub(1);
    if state.spawn_count == 0 && data.aggregate_health {
        if let Some(killer) = source {
            crate::death::score_the_kill(list, ctx, killer, object)?;
        }
        crate::destroy::destroy_object(list, ctx, object)?;
    }
    Ok(())
}

pub(crate) fn enslave(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    slave: usize,
    slaver: usize,
) -> io::Result<()> {
    let slaver_id = list.objects[slaver].id;
    let slaver_stealthed = list.objects[slaver].status & OBJECT_STATUS_STEALTHED != 0;
    for module in 0..list.objects[slave].modules.len() {
        match module_data(list, ctx, slave, module) {
            Some(ModuleData::SlavedUpdate(d)) => {
                let range = d.guard_max_range as f32;
                // GameLogicRandomValue is the integer one.
                let direction = ctx.random.inclusive_i32(0, (2.0 * PI) as i32) as f32;
                let o = &mut list.objects[slave];
                let ModuleState::Slaved {
                    slaver,
                    guard_point_offset,
                    ..
                } = &mut o.modules[module].state
                else {
                    unreachable!("a SlavedUpdate module");
                };
                *slaver = slaver_id;
                *guard_point_offset = [0.0; 3];
                guard_point_offset[0] += range * direction.cos();
                guard_point_offset[1] += range * direction.sin();
                o.status |= OBJECT_STATUS_UNSELECTABLE;
                if slaver_stealthed {
                    return Err(unsupported(
                        "a stealthed slaver's grant of stealth is not ported",
                    ));
                }
                return Ok(());
            }
            Some(ModuleData::MobMemberSlavedUpdate(_)) => {
                let ModuleState::MobMemberSlaved { slaver, .. } =
                    &mut list.objects[slave].modules[module].state
                else {
                    unreachable!("a MobMemberSlavedUpdate module");
                };
                *slaver = slaver_id;
                return Ok(());
            }
            _ => {}
        }
    }
    Ok(())
}

/// `SpawnBehavior::shouldTryToSpawn`.
fn should_try_to_spawn(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> bool {
    if !spawn(list, object, module).active {
        return false;
    }
    let status = list.objects[object].status;
    if status & OBJECT_STATUS_RECONSTRUCTING != 0 && data.is_one_shot {
        spawn(list, object, module).active = false;
        return false;
    }
    if status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) != 0 {
        return false;
    }
    // isNeutralControlled: the neutral player is the first.
    controlling_player(list, ctx, object) != 0
}

/// `SLAVED_UPDATE_RATE`.
const SLAVED_UPDATE_RATE: i32 = 7;

/// `WEAPONBONUSCONDITION_DRONE_SPOTTING`.
const WEAPONBONUSCONDITION_DRONE_SPOTTING: u32 = 1 << 6;

/// `SlavedUpdate::update`, every frame, though it acts only every
/// seventh while not repairing. An enslaved slave that can move checks
/// its master: one gone, dead or unmanned frees it, and one no longer
/// allied takes it over, neither of which is ported. It then takes its
/// guard point's height. Repairing, attacking, scouting and guarding,
/// for a slave with those ranges, are not ported, nor clearing a drone's
/// spotting bonus from its master.
pub(crate) fn update_slaved(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SlavedUpdateModuleData,
) -> io::Result<u32> {
    let ModuleState::Slaved {
        slaver,
        frames_to_wait,
        repair_state,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a SlavedUpdate module");
    };
    if *frames_to_wait > 0 {
        *frames_to_wait -= 1;
    }
    if *repair_state == 0 {
        if *frames_to_wait > 0 {
            return Ok(UPDATE_SLEEP_NONE);
        }
        *frames_to_wait = SLAVED_UPDATE_RATE;
    }
    let slaver = *slaver;
    if slaver == 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let Some(ai) = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(ai) => Some(ai.as_ref()),
            _ => None,
        })
    else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    if !ai.current_locomotor_known {
        return Err(unsupported("a slave's unknown locomotor is not ported"));
    }
    if ai.current_locomotor.is_none() {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let master = list.find(slaver);
    let Some(master) = master.filter(|&m| {
        let o = &list.objects[m];
        !o.effectively_dead && o.disabled_mask & DISABLED_UNMANNED == 0
    }) else {
        return Err(unsupported("a slave whose master is gone is not ported"));
    };
    if relationship(list, ctx, master, object) != Relationship::Allies {
        return Err(unsupported(
            "a slave defecting to its master's team is not ported",
        ));
    }
    if data.stay_on_same_layer_as_master {
        list.objects[object].layer = list.objects[master].layer;
    }
    if list.objects[master].weapon_bonus_condition & WEAPONBONUSCONDITION_DRONE_SPOTTING != 0 {
        return Err(unsupported(
            "clearing a drone's spotting bonus is not ported",
        ));
    }
    if data.repair_rate_per_second > 0.0 || data.attack_range != 0 || data.scout_range != 0 {
        return Err(unsupported(
            "a slave's repairing, attacking and scouting are not ported",
        ));
    }
    if 100 <= data.repair_when_health_below_percentage {
        return Err(unsupported("a slave's repairing is not ported"));
    }
    let master_position = list.objects[master].position;
    let ModuleState::Slaved {
        guard_point_offset, ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a SlavedUpdate module");
    };
    let pinned = [
        master_position[0] + guard_point_offset[0],
        master_position[1] + guard_point_offset[1],
    ];
    guard_point_offset[2] = ground_height(ctx.terrain, pinned[0], pinned[1]);
    if data.guard_max_range != 0 {
        return Err(unsupported("a slave's guarding is not ported"));
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `MobMemberSlavedUpdate::update`, every frame: a member whose mob is
/// gone is killed (its slaved effects are the client's).
/// With both AIs (and drawables, which every member has), a member with
/// the player upgrade weapon set drops its weapon A model conditions;
/// then it waits 16 frames between its tasks, needing a locomotor. Too
/// far from the nexus it catches up, on its panic locomotors or its
/// wander ones if ahead, heading for the nexus's goal unless near it
/// already, or the nexus itself when that stands still or its goal is
/// near the map's origin; critically far, it may give up and die, and
/// first heads straight for the nexus. Moving with the mob, it may change
/// its locomotors. Standing, it stops when the nexus idles. No one has a
/// victim yet, as an attack is not ported, nor a member a mood target of
/// its own, when told to do something by other than the AI.
pub(crate) fn update_mob_member(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let ModuleState::MobMemberSlaved { slaver, .. } = list.objects[object].modules[module].state
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    let Some(master) = list.find(slaver) else {
        crate::death::kill(list, ctx, object)?;
        return Ok(UPDATE_SLEEP_NONE);
    };
    if ai_module(list, object).is_none() || ai_module(list, master).is_none() {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let o = &mut list.objects[object];
    if o.module_conditions & condition_bit("WEAPONSET_PLAYER_UPGRADE") != 0 {
        o.module_conditions &= ![
            "RELOADING_A",
            "BETWEEN_FIRING_SHOTS_A",
            "PREATTACK_A",
            "FIRING_A",
            "USING_WEAPON_A",
        ]
        .into_iter()
        .fold(0, |mask, name| mask | condition_bit(name));
    }
    let ModuleState::MobMemberSlaved { frames_to_wait, .. } = &mut o.modules[module].state else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    *frames_to_wait += 1;
    if *frames_to_wait < 16 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    *frames_to_wait = 0;
    let Some(my_ai) = ai_module(list, object) else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    let Some(master_ai) = ai_module(list, master) else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    if ai(list, object, my_ai).current_locomotor.is_none() {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let Some(ModuleData::MobMemberSlavedUpdate(data)) = module_data(list, ctx, object, module)
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    let (must_catch_up_radius, squirrelliness, bail_time) = (
        data.must_catch_up_radius as f32,
        data.squirrelliness_ratio,
        data.catch_up_crisis_bail_time,
    );
    let master_distance = locomotor_distance_to_goal(list, ctx, master, master_ai)?;
    let my_distance = locomotor_distance_to_goal(list, ctx, object, my_ai)?;
    let (a, b) = (list.objects[object].position, list.objects[master].position);
    let distance_sqr = (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
    let master_position = b;
    let master_is_moving = ai(list, master, master_ai).is_moving();
    if distance_sqr > must_catch_up_radius * must_catch_up_radius {
        if master_is_moving {
            let set = if master_distance > my_distance {
                LOCOMOTORSET_WANDER
            } else {
                LOCOMOTORSET_PANIC
            };
            choose_locomotor_set(list, ctx, object, my_ai, set);
            let new = goal_position(list, ctx, master).unwrap_or([0.0; 3]);
            if length(new) < 1.0 {
                ai_move_to_position(list, ctx, object, my_ai, master_position, CommandSource::Ai)?;
            } else {
                let mine = goal_position(list, ctx, object).unwrap_or([0.0; 3]);
                let delta = [mine[0] - new[0], mine[1] - new[1], mine[2] - new[2]];
                if length(delta) > 5.0 * PATHFIND_CELL_SIZE_F {
                    ai_move_to_position(list, ctx, object, my_ai, new, CommandSource::Ai)?;
                }
            }
        } else {
            choose_locomotor_set(list, ctx, object, my_ai, LOCOMOTORSET_PANIC);
            ai_move_to_position(list, ctx, object, my_ai, master_position, CommandSource::Ai)?;
        }
        if distance_sqr > (must_catch_up_radius * 3.0) * (must_catch_up_radius * 3.0) {
            let ModuleState::MobMemberSlaved {
                catch_up_crisis_timer,
                ..
            } = &mut list.objects[object].modules[module].state
            else {
                unreachable!("a MobMemberSlavedUpdate module");
            };
            *catch_up_crisis_timer += 1;
            let timer = *catch_up_crisis_timer;
            if timer > bail_time {
                crate::death::kill(list, ctx, object)?;
                return Ok(UPDATE_SLEEP_NONE);
            } else if timer > bail_time / 3 {
                ai_move_to_position(list, ctx, object, my_ai, master_position, CommandSource::Ai)?;
            }
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    let ModuleState::MobMemberSlaved {
        catch_up_crisis_timer,
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    *catch_up_crisis_timer = 0;
    if ai(list, object, my_ai).is_moving() {
        match ctx.random.inclusive_i32(0, 10) {
            1 => choose_locomotor_set(list, ctx, object, my_ai, LOCOMOTORSET_WANDER),
            2 => choose_locomotor_set(list, ctx, object, my_ai, LOCOMOTORSET_PANIC),
            3 => choose_locomotor_set(list, ctx, object, my_ai, LOCOMOTORSET_NORMAL),
            _ => {}
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    let has_spawner = (0..list.objects[master].modules.len()).any(|m| {
        matches!(
            module_data(list, ctx, master, m),
            Some(ModuleData::SpawnBehavior(_))
        )
    });
    if !has_spawner {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if ai(list, master, master_ai).is_idle() {
        crate::ai_player::ai_idle(list, ctx, object)?;
        return Ok(UPDATE_SLEEP_NONE);
    }
    // maySpawnSelfTaskAI, with the mob's last command from the AI and a
    // count of those self tasking, only matters to one told otherwise.
    if squirrelliness != 0.0
        && ai(list, master, master_ai).last_command_source == CommandSource::Ai
        && ai(list, object, my_ai).last_command_source != CommandSource::Ai
    {
        return Err(unsupported("a mob member's own mood target is not ported"));
    }
    let ModuleState::MobMemberSlaved {
        is_self_tasking, ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    *is_self_tasking = false;
    Ok(UPDATE_SLEEP_NONE)
}

fn length([x, y, z]: [f32; 3]) -> f32 {
    (x * x + y * y + z * z).sqrt()
}

/// `AIUpdateInterface::chooseLocomotorSet`.
pub(crate) fn choose_locomotor_set(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    set: usize,
) {
    let [x, y, _] = list.objects[object].position;
    let surfaces = list.pathfinder.valid_surfaces_at(x, y);
    let Some(data) = module_data(list, ctx, object, module).and_then(|d| d.ai_update()) else {
        unreachable!("an AI module");
    };
    let now = ctx.frame;
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    state.choose_locomotor_set(data, set, ctx.locomotors, now, ctx.random, surfaces);
}
