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
use crate::ai::locomotion::{current_locomotor_surfaces, valid_movement_terrain};
use crate::ai::moving::{ai_follow_path, ai_move_to_position, locomotor_distance_to_goal};
use crate::art::{condition_bit, object_transform, pristine_bone_transforms, Matrix3D};
use crate::body;
use crate::locomotor::{PRECISE_Z_POS, ULTRA_ACCURATE};
use crate::module::{
    CommandSource, ModuleKind, ModuleState, LOCOMOTORSET_NORMAL, LOCOMOTORSET_PANIC,
    LOCOMOTORSET_WANDER,
};
use crate::object::{
    new_object, set_orientation, set_position, set_veterancy_level, NewObjectContext, ObjectId,
    ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{boundary_distance_2d, boundary_distance_2d_to_position};
use crate::pathfind::{
    add_object_to_pathfind_map, ai_module, remove_unit_from_pathfind_map, update_goal,
    PATHFIND_CELL_SIZE_F,
};
use crate::physics::{bounding_sphere_radius, physics_module, ALLOW_TO_FALL, DISABLED_UNMANNED};
use crate::player::Relationship;
use crate::properties::{clear_disabled, set_disabled, DISABLED_HELD};
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{
    GarrisonContainModuleData, ModuleData, OpenContainModuleData, SlavedUpdateModuleData,
    SpawnBehaviorModuleData, SpawnPointProductionExitUpdateModuleData,
    SupplyCenterProductionExitUpdateModuleData,
};
use std::f32::consts::PI;
use std::io;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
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

/// `MAX_SQUIRRELLINESS`: the most of a mob whose members may go off on
/// their own.
const MAX_SQUIRRELLINESS: f32 = 1.0;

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
    /// The contain's `m_whichExitPath` for a contain module whose own state
    /// is not modeled (a mob nexus's, for one); a transport's or overlord's
    /// keeps it in its own state.
    pub contain_which_exit_path: i32,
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
            contain_which_exit_path: 1,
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
    let rubble = body::set_initial_health(o, thing, &ctx.body, percent);
    o.status |= OBJECT_STATUS_MASKED;
    body::reclassify_rubble(list, ctx, object, rubble)
}

/// `SpawnBehavior::createSpawn`: through the spawner's exit, if it has a
/// door free, the next template in its list is made on the spawner's
/// team, its producer the spawner, enslaved to it and put out the door.
/// The original's `reclaimOrphanSpawn` never searches: its `prevName`
/// starts empty and is assigned only after a search, and every non-empty
/// template name differs from it, so even a spawner with
/// `CanReclaimOrphans` makes a new object. The spawn-point exit (a
/// Stinger site's), the supply center's, the default production exit's, a
/// parking place's, a tunnel's, a flight deck's and a contain's doors are
/// ported (a tunnel's exit makes its slaves selectable again), and leaving
/// by budding ([`exit_by_budding`], a mob's).
/// `Player::onUnitCreated` scores the spawn.
fn create_spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> io::Result<bool> {
    let Some(exit) = object_exit(list, ctx, object)? else {
        // `DEBUG_ASSERTCRASH(exitInterface != NULL, ...)`; a release build
        // returns FALSE and tries again on a later update.
        return Ok(false);
    };
    let names = &data.spawn_template_names;
    let s = spawn(list, object, module);
    // Retail's constructor dereferences the first name (an empty list is
    // undefined); `createSpawn` looks the name up again and
    // `ThingFactory::newObject` throws `ERROR_BAD_ARG` on the null
    // template. An empty list or an unknown name is invalid data here.
    let name = names
        .get(s.template_index)
        .ok_or_else(|| invalid_data("a spawner without a template"))?;
    let template = ctx
        .things
        .find_index(name)
        .ok_or_else(|| invalid_data("a spawner's missing template"))?;
    let reserved = reserve_via(list, ctx, object, exit, template)?;
    if reserved == ExitReservation::NoneAvailable {
        return Ok(false);
    }
    let team = list.objects[object].team;
    let made = new_object(list, ctx, template, Some(team), 0)?;
    let player = controlling_player(list, ctx, made);
    crate::score_keeper::add_object_built(list, ctx, player, made);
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
        exit_via(list, ctx, object, exit, made, reserved)?;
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

/// What `reserveDoorForExit` gave an exit: a parking place's space, that
/// none is needed (`DOOR_NONE_NEEDED`, or an exit with one always-free
/// door), or that none is free (`DOOR_NONE_AVAILABLE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExitReservation {
    Door(usize),
    NoneNeeded,
    NoneAvailable,
}

/// The exit's `reserveDoorForExit`, for a unit template.
fn reserve_via(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    exit: Exit,
    unit: usize,
) -> io::Result<ExitReservation> {
    Ok(match exit {
        Exit::SpawnPoint(exit) => {
            if reserve_door(list, ctx, object, exit)? {
                ExitReservation::NoneNeeded
            } else {
                ExitReservation::NoneAvailable
            }
        }
        Exit::Queue(exit) => {
            if is_free_to_exit(list, object, exit) {
                ExitReservation::NoneNeeded
            } else {
                ExitReservation::NoneAvailable
            }
        }
        Exit::ParkingPlace(module) => {
            // Retail passes a null unit type here, which a parking place
            // cannot read; the template being made answers its
            // `PRODUCED_AT_HELIPAD` question.
            match crate::parking_place::reserve_door_for_exit(list, ctx, object, module, unit)? {
                crate::parking_place::ParkingExitDoor::Door(door) => ExitReservation::Door(door),
                crate::parking_place::ParkingExitDoor::NoneNeeded => ExitReservation::NoneNeeded,
                crate::parking_place::ParkingExitDoor::NoneAvailable => {
                    ExitReservation::NoneAvailable
                }
            }
        }
        // "Uses the same door for all production."
        Exit::FlightDeck(_) | Exit::Default(_) | Exit::SupplyCenter(_) | Exit::Contain(_) => {
            ExitReservation::NoneNeeded
        }
    })
}

/// `reserveDoorForExit` on the object's exit, for a unit leaving it.
pub(crate) fn reserve_door_for_exit(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    unit: usize,
) -> io::Result<bool> {
    let Some(exit) = object_exit(list, ctx, object)? else {
        return Ok(false);
    };
    Ok(reserve_via(list, ctx, object, exit, unit)? != ExitReservation::NoneAvailable)
}

/// `exitObjectViaDoor` on the object's exit, for a unit leaving it.
pub(crate) fn exit_object_via_door(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    made: usize,
) -> io::Result<()> {
    let Some(exit) = object_exit(list, ctx, object)? else {
        return Ok(());
    };
    let reserved = reserve_via(list, ctx, object, exit, list.objects[made].template)?;
    if reserved == ExitReservation::NoneAvailable {
        return Ok(());
    }
    exit_via(list, ctx, object, exit, made, reserved)
}

/// The exit's `exitObjectViaDoor`.
fn exit_via(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    exit: Exit,
    made: usize,
    reserved: ExitReservation,
) -> io::Result<()> {
    match exit {
        Exit::SpawnPoint(exit) => exit_via_door(list, ctx, object, exit, made),
        Exit::SupplyCenter(exit) => {
            let rally = list.objects[object].modules[exit].rally_point;
            exit_supply_center(list, ctx, object, exit, made, rally)
        }
        Exit::Contain(module) => exit_contain(list, ctx, object, module, made),
        Exit::Queue(exit) => {
            let rally = list.objects[object].modules[exit].rally_point;
            exit_queue(list, ctx, object, exit, made, rally)
        }
        Exit::Default(exit) => {
            let rally = list.objects[object].modules[exit].rally_point;
            exit_default(list, ctx, object, exit, made, rally)
        }
        Exit::FlightDeck(exit) => {
            crate::flight_deck::exit_object_via_door(list, ctx, object, exit, made)
        }
        Exit::ParkingPlace(module) => {
            let door = match reserved {
                ExitReservation::Door(door) => Some(door),
                ExitReservation::NoneNeeded => None,
                // The original calls the exit with `DOOR_NONE_AVAILABLE`
                // after a failed budding reservation; it finds no space and
                // leaves the new object where it is.
                ExitReservation::NoneAvailable => return Ok(()),
            };
            crate::production::exit_parking(list, ctx, object, module, made, door)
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
                    let reserved = reserve_via(
                        list,
                        ctx,
                        barracks,
                        producer_exit,
                        list.objects[made].template,
                    )?;
                    exit_via(list, ctx, barracks, producer_exit, made, reserved)?;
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
    /// A contain's, which always has a door free for a spawner
    /// (`reserveDoorForExit(NULL, NULL)`).
    Contain(usize),
    Queue(usize),
    FlightDeck(usize),
    /// A `ParkingPlaceBehavior`'s, whose door reserves a space.
    ParkingPlace(usize),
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
                return Ok(Some(Exit::ParkingPlace(module)))
            }
            Some(ModuleData::QueueProductionExitUpdate(_)) => return Ok(Some(Exit::Queue(module))),
            _ => {}
        }
    }
    Ok(None)
}

/// `Object::getContain`'s module: the first behavior whose name ends in
/// `Contain`.
fn contain_exit(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<Exit> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().enumerate().find_map(|(module, m)| {
        let ModuleKind::Behavior(i) = m.kind else {
            return None;
        };
        nuggets[i]
            .name
            .ends_with(b"Contain")
            .then_some(Exit::Contain(module))
    })
}

/// `Object::getObjectExitInterface`: the first behavior with an update
/// exit, else the contain's.
fn object_exit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<Option<Exit>> {
    if let Some(exit) = behavior_exit(list, ctx, object)? {
        return Ok(Some(exit));
    }
    Ok(contain_exit(list, ctx, object))
}

/// The exit a spawner's producer would put its slave out, if it has one.
fn producer_exit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<Option<Exit>> {
    Ok(behavior_exit(list, ctx, object)?.or_else(|| contain_exit(list, ctx, object)))
}

/// `OpenContain::exitObjectViaDoor` for a module whose state cannot keep
/// its door countdown: the door opens, and the slave leaves by the art's
/// next exit path, cycled from one to the path count. A door that must
/// close again is an explicit stop, as its `DoorOpenTime` countdown has
/// nowhere to live.
fn exit_open_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
    open: &OpenContainModuleData,
) -> io::Result<()> {
    if open.door_open_time != 0 {
        return Err(unsupported(
            "a spawner's contain door with DoorOpenTime is not ported",
        ));
    }
    let exits = open.number_of_exit_paths;
    if exits <= 0 {
        add_object_to_pathfind_map(list, ctx, made);
        return Ok(());
    }
    if exits > 1 {
        let which = next_exit_path(list, object, module, exits);
        let start = format!("ExitStart{which:02}").into_bytes();
        let end = format!("ExitEnd{which:02}").into_bytes();
        return leave_open_contain_by_path(list, ctx, object, made, &start, &end);
    }
    leave_open_contain_by_path(list, ctx, object, made, b"ExitStart", b"ExitEnd")
}

/// `OpenContain::m_whichExitPath`, cycling from one to `exits`. A
/// transport's or overlord's own state keeps it; the other contain kinds
/// (a mob nexus's, a heal's, a parachute's) keep it in the spawner's
/// `SpawnBehavior` state. With neither, the first path is used.
fn next_exit_path(list: &mut ObjectList, object: usize, module: usize, exits: i32) -> i32 {
    if matches!(
        list.objects[object].modules[module].state,
        ModuleState::Transport(_) | ModuleState::Overlord(_)
    ) {
        let (ModuleState::Transport(contain) | ModuleState::Overlord(contain)) =
            &mut list.objects[object].modules[module].state
        else {
            unreachable!("a transport's state");
        };
        let which = contain.which_exit_path;
        contain.which_exit_path = which % exits + 1;
        return which;
    }
    let spawner = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Spawn(_)));
    let Some(spawner) = spawner else {
        return 1;
    };
    let spawn = spawn(list, object, spawner);
    let which = spawn.contain_which_exit_path;
    spawn.contain_which_exit_path = which % exits + 1;
    which
}

/// The end of `OpenContain::exitObjectViaDoor` with exit paths: the
/// slave goes to the art's start bone facing the container's way on
/// its layer, is added to the pathfinder's map, ignores no obstacle and
/// collisions for a second, and follows the end bone's path twice over,
/// ignoring the container. A vehicle container whose AI is idle leaves
/// and rejoins the pathfinder's map first. A container with no art puts
/// the slave at its own position.
fn leave_open_contain_by_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    made: usize,
    start_bone: &[u8],
    end_bone: &[u8],
) -> io::Result<()> {
    let start = crate::contain::single_logical_bone_position(list, ctx, object, start_bone)?;
    let mut end = crate::contain::single_logical_bone_position(list, ctx, object, end_bone)?;
    let angle = list.objects[object].orientation;
    let physics = physics_module(list, ctx, made);
    let can_fall = physics.is_some_and(|p| {
        matches!(&list.objects[made].modules[p].state,
            ModuleState::Physics(physics) if physics.flags & ALLOW_TO_FALL != 0)
    });
    set_position(list, ctx, made, start)?;
    set_orientation(list, ctx, made, angle)?;
    list.objects[made].layer = list.objects[object].layer;
    add_object_to_pathfind_map(list, ctx, made);
    let Some(ai) = ai_module(list, made) else {
        return Ok(());
    };
    let thing = &ctx.things.templates[list.objects[object].template];
    let container_idle =
        ai_module(list, object).is_some_and(|m| crate::ai::is_idle_now(list, object, m));
    if container_idle && crate::game_logic::is_kind_of(thing, "VEHICLE") {
        let at = list.objects[object].position;
        remove_unit_from_pathfind_map(list, ctx, object)?;
        crate::pathfind::update_pos(list, ctx, object, at)?;
        let layer = crate::object::layer_for_destination(list, ctx, at)?;
        update_goal(list, ctx, object, at, layer)?;
    }
    let frame = ctx.frame;
    let ModuleState::Ai(state) = &mut list.objects[made].modules[ai].state else {
        unreachable!("an AI module");
    };
    state.ignore_obstacle = INVALID_ID;
    state.ignore_collisions_until = frame + LOGICFRAMES_PER_SECOND as u32;
    crate::pathfind::destination::adjust_to_possible_destination(list, ctx, made, &mut end)?;
    let set_fall = |list: &mut ObjectList, on: bool| {
        if let Some(p) = physics {
            if let ModuleState::Physics(physics) = &mut list.objects[made].modules[p].state {
                if on {
                    physics.flags |= ALLOW_TO_FALL;
                } else {
                    physics.flags &= !ALLOW_TO_FALL;
                }
            }
        }
    };
    set_fall(list, false);
    let id = list.objects[object].id;
    // `OpenContain::exitObjectViaDoor` adds `m_rallyPoint` when one was set
    // (reference/ea-OpenContain.cpp:1024-1029).
    let mut path = vec![end, end];
    if let Some(rally) = crate::contain::contain_rally_point(list, ctx, object) {
        path.push(rally);
    }
    ai_follow_path(list, ctx, made, ai, path, id, CommandSource::Ai, false)?;
    let layer = crate::object::layer_for_destination(list, ctx, end)?;
    update_goal(list, ctx, made, end, layer)?;
    set_fall(list, can_fall);
    Ok(())
}

/// `GarrisonContain::exitObjectViaDoor` for a newly made spawn: unlike
/// `OpenContain`, it scatters from the building's centre (moved front or
/// back when the slave's locomotor cannot stand there), then walks to that
/// place. The removal that precedes it is `OpenContain::removeFromContain`,
/// which does nothing for a spawn that is not contained.
fn exit_garrison_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    made: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let mut start = list.objects[object].position;
    let angle = list.objects[object].orientation;
    if let Some(ai) = ai_module(list, made) {
        if let Some(surfaces) = current_locomotor_surfaces(list, ctx, made, ai) {
            if !valid_movement_terrain(list, surfaces, start) {
                let offset = list.objects[object].geometry.major_radius;
                start[0] -= iron_dunes_core::fast_math::x87_mul_ext(
                    offset,
                    iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
                );
                start[1] -= iron_dunes_core::fast_math::x87_mul_ext(
                    offset,
                    iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
                );
                if !valid_movement_terrain(list, surfaces, start) {
                    start[0] += iron_dunes_core::fast_math::x87_mul_ext(
                        2.0 * offset,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
                    );
                    start[1] += iron_dunes_core::fast_math::x87_mul_ext(
                        2.0 * offset,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
                    );
                    if !valid_movement_terrain(list, surfaces, start) {
                        start = list.objects[object].position;
                    }
                }
            }
        }
    }
    if d.is_enclosing_container {
        let ground = ground_height(ctx.terrain, start[0], start[1]);
        set_position(list, ctx, made, [start[0], start[1], ground])?;
    }
    set_orientation(list, ctx, made, angle)?;
    add_object_to_pathfind_map(list, ctx, made);
    let mut end = start;
    if let Some(ai) = ai_module(list, made) {
        crate::pathfind::destination::adjust_to_possible_destination(list, ctx, made, &mut end)?;
        let id = list.objects[object].id;
        ai_follow_path(list, ctx, made, ai, vec![end], id, CommandSource::Ai, false)?;
        let layer = crate::object::layer_for_destination(list, ctx, end)?;
        update_goal(list, ctx, made, end, layer)?;
    }
    Ok(())
}

/// `getObjectExitInterface`'s contain exit, through the module's own
/// `exitObjectViaDoor`. A fresh spawn is not in the contain, so the
/// guarded `removeFromContain` is skipped: retail's base removal returns
/// at its `containedBy` test. A tunnel still announces its removal, as
/// its override does even for an object it does not hold.
fn exit_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
) -> io::Result<()> {
    let data = module_data(list, ctx, object, module);
    if matches!(
        data,
        Some(ModuleData::TunnelContain(_) | ModuleData::CaveContain(_))
    ) {
        return crate::contain::exit_object_via_door(list, ctx, object, made);
    }
    if list.objects[made].contained_by == Some(object) {
        crate::contain::remove_from_contain(list, ctx, object, made)?;
    }
    match data {
        Some(ModuleData::GarrisonContain(d)) => exit_garrison_contain(list, ctx, object, made, d),
        Some(ModuleData::OpenContain(d)) => exit_open_contain(list, ctx, object, module, made, d),
        Some(ModuleData::MobNexusContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.open)
        }
        Some(ModuleData::TransportContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.open)
        }
        Some(ModuleData::HealContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.open)
        }
        Some(ModuleData::HelixContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.transport.open)
        }
        Some(ModuleData::InternetHackContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.transport.open)
        }
        Some(ModuleData::RiderChangeContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.transport.open)
        }
        Some(ModuleData::OverlordContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.transport.open)
        }
        Some(ModuleData::ParachuteContain(d)) => {
            exit_open_contain(list, ctx, object, module, made, &d.open)
        }
        _ => unreachable!("a contain module"),
    }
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
/// production path to the natural rally point, with the interface's set
/// rally point appended when the unit's locomotor can reach it, ignoring
/// the factory.
fn exit_default(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
    rally: Option<[f32; 3]>,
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
    let natural = natural_rally_point(list, object, d.natural_rally_point);
    if let Some(ai) = ai_module(list, made) {
        let mut path = vec![natural];
        if let Some(rally) = rally {
            if crate::physics::is_doing_ground_movement(
                list,
                ctx,
                made,
                crate::ai::ai(list, made, ai),
            )? {
                let mut destination = rally;
                if crate::pathfind::destination::adjust_destination(
                    list,
                    ctx,
                    made,
                    &mut destination,
                )? {
                    path.push(destination);
                }
            }
        }
        let id = list.objects[object].id;
        ai_follow_path(list, ctx, made, ai, path, id, CommandSource::Ai, true)?;
    }
    Ok(())
}

/// `QueueProductionExitUpdate::exitObjectViaDoor`: the new object stands
/// at the create point, on the ground unless the exit allows being made
/// in the air, and the factory's way. Made in the air, it takes the speed
/// of a producer with physics. It is added to the pathfinder's map, and its
/// AI follows the exit production path to the natural rally point, snapped
/// to its cell and doubled to keep units from stacking; a set rally point
/// replaces the doubled point when the unit's locomotor can reach it. The
/// exit's delay starts, and one fewer unit is left to burst.
fn exit_queue(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
    rally: Option<[f32; 3]>,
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
    let natural = natural_rally_point(list, object, d.natural_rally_point);
    let natural = crate::pathfind::destination::snap_position(list, ctx, made, natural)?;
    if let Some(ai) = ai_module(list, made) {
        let mut path = vec![natural];
        match rally {
            Some(rally) => {
                if crate::physics::is_doing_ground_movement(
                    list,
                    ctx,
                    made,
                    crate::ai::ai(list, made, ai),
                )? {
                    let mut destination = rally;
                    if crate::pathfind::destination::adjust_destination(
                        list,
                        ctx,
                        made,
                        &mut destination,
                    )? {
                        path.push(destination);
                    }
                }
            }
            None => path.push(natural),
        }
        let id = list.objects[object].id;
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
/// point through the transform, then the interface's set rally point if
/// one exists, ignoring the spawner; a supply truck's forced wanting
/// state is not ported.
fn exit_supply_center(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
    rally: Option<[f32; 3]>,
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
    let natural = [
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
    let mut path = vec![transform.transform_vector(natural)];
    if let Some(rally) = rally {
        path.push(rally);
    }
    let id = list.objects[object].id;
    ai_follow_path(list, ctx, made, ai, path, id, CommandSource::Ai, true)?;
    // setForceWantingState, on a supply truck or worker.
    if let ModuleState::Ai(state) = &mut list.objects[made].modules[ai].state {
        if state.supply_truck.is_some() {
            state.force_wanting = true;
        }
    }
    // `SupplyCenterProductionExitUpdate::exitObjectViaDoor`: a stealthed
    // supply center gives the new object a temporary stealth grant, unless
    // its own stealth (a GPS scrambler's, say) should take precedence.
    let frames = d.grant_temporary_stealth_frames;
    if frames > 0 && list.objects[object].status & OBJECT_STATUS_STEALTHED != 0 {
        let stealth = (0..list.objects[made].modules.len()).find(|&m| {
            matches!(
                module_data(list, ctx, made, m),
                Some(ModuleData::StealthUpdate(_))
            )
        });
        if let Some(stealth) = stealth {
            let temporary = matches!(
                list.objects[made].modules[stealth].state,
                ModuleState::Stealth { frames_granted, .. } if frames_granted > 0
            );
            if temporary || list.objects[made].status & crate::death::status_bit("CAN_STEALTH") == 0
            {
                crate::stealth::receive_grant(list, ctx, made, stealth, true, frames)?;
            }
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
        // `convertBonePosToWorldPos`'s inlined `mul` (SpawnPointProductionExitUpdate.cpp:163), on the x87.
        let world = Matrix3D::multiply_retail_x87(&transform, bone);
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
/// makes the slave unselectable, then a stealthed slaver grants the
/// slave's own stealth; `MobMemberSlavedUpdate` takes the slaver.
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

/// `SpawnBehavior::onDamage` and `onSlaverDamage`: every living slave's
/// first `SlavedUpdate` interface hears its slaver's damage. Both
/// `SlavedUpdate` and `MobMemberSlavedUpdate` answer `onSlaverDamage` by
/// making the slave's AI go prone (`aiGoProne`), which passes the damage
/// through `aiDoCommand` (the dead and a computer player's sleeping units
/// do not listen) before finding the slave's `ProneUpdate` update module
/// by name and calling its `goProne` with the damage
/// (reference/ea-SpawnBehavior.cpp:800-821,
/// reference/ea-SlavedUpdate.cpp:105-111,
/// reference/ea-MobMemberSlavedUpdate.cpp:124-130,
/// reference/ea-AIUpdate.cpp:2596-2622, :3944-3951). A slave without an
/// AI or a `ProneUpdate` takes nothing.
pub(crate) fn on_damage(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    actual_damage_dealt: f32,
) {
    for slave in living_spawns(list, object, module) {
        let hears = list.objects[slave].modules.iter().any(|m| {
            matches!(
                m.state,
                ModuleState::Slaved { .. } | ModuleState::MobMemberSlaved { .. }
            )
        });
        if !hears {
            continue;
        }
        let Some(ai) = ai_module(list, slave) else {
            continue;
        };
        // `AIUpdateInterface::aiGoProne` sends `AICMD_GO_PRONE` through
        // `aiDoCommand`, whose `isAllowedToRespondToAiCommands` rejects the
        // effectively dead and a computer player's sleeping units.
        if !crate::ai::combat_drop::allowed_to_respond_to_ai_commands(
            list,
            ctx,
            slave,
            ai,
            CommandSource::Ai,
        ) {
            continue;
        }
        let prone = (0..list.objects[slave].modules.len()).find_map(|module| {
            match module_data(list, ctx, slave, module) {
                Some(ModuleData::ProneUpdate(d)) => Some((module, d.damage_to_frames_ratio)),
                _ => None,
            }
        });
        if let Some((module, damage_to_frames_ratio)) = prone {
            crate::prone::go_prone(
                list,
                slave,
                module,
                damage_to_frames_ratio,
                actual_damage_dealt,
            );
        }
    }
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
    for module in 0..list.objects[slave].modules.len() {
        match module_data(list, ctx, slave, module) {
            Some(ModuleData::SlavedUpdate(d)) => {
                let range = d.guard_max_range as f32;
                // GameLogicRandomValue is the integer one.
                let direction = ctx.random.inclusive_i32(0, (2.0 * PI) as i32) as f32;
                {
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
                    guard_point_offset[0] += iron_dunes_core::fast_math::x87_mul_ext(
                        range,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(direction).1,
                    );
                    guard_point_offset[1] += iron_dunes_core::fast_math::x87_mul_ext(
                        range,
                        iron_dunes_core::fast_math::x87_sin_cos_ext(direction).0,
                    );
                    o.status |= OBJECT_STATUS_UNSELECTABLE;
                }
                // `startSlavedEffects`: a stealthed slaver grants the
                // slave's own `StealthUpdate` true, with no frames. A slave
                // without one takes nothing and continues.
                if list.objects[slaver].status & OBJECT_STATUS_STEALTHED != 0 {
                    if let Some(stealth) = stealth_module(list, ctx, slave) {
                        crate::stealth::receive_grant(list, ctx, slave, stealth, true, 0)?;
                    }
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

/// `Object::getStealth`: the object's first `StealthUpdate` module.
fn stealth_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::StealthUpdate(_))
        )
    })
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

/// `REPAIRSTATE_NONE`, `UNPACKING`, `PACKING`, `READY`, `EXTENDING`,
/// `RETRACTING` and `WELDING`.
const REPAIRSTATE_NONE: i32 = 0;
const REPAIRSTATE_UNPACKING: i32 = 1;
const REPAIRSTATE_PACKING: i32 = 2;
const REPAIRSTATE_READY: i32 = 3;
const REPAIRSTATE_EXTENDING: i32 = 4;
const REPAIRSTATE_RETRACTING: i32 = 5;
const REPAIRSTATE_WELDING: i32 = 6;

/// `CLOSE_ENOUGH_SQR` and `STRAY_MULTIPLIER`.
const CLOSE_ENOUGH_SQR: f32 = 15.0 * 15.0;
const STRAY_MULTIPLIER: f32 = 2.0;

/// `LOGICFRAMES_PER_SECOND`, for the repair rate.
const LOGICFRAMES_PER_SECOND: f32 = 30.0;

/// `DISABLED_UNMANNED`'s index, for `Object::setDisabled`.
const DISABLED_UNMANNED_INDEX: usize = 5;

/// The repair model conditions `setRepairModelConditionStates` clears.
const REPAIR_MODEL_CONDITIONS: [&str; 8] = [
    "PACKING",
    "UNPACKING",
    "FIRING_B",
    "FIRING_C",
    "BETWEEN_FIRING_SHOTS_B",
    "BETWEEN_FIRING_SHOTS_C",
    "RELOADING_B",
    "RELOADING_C",
];

/// `m_guardPointOffset.x` and `.y` of the slave.
fn guard_point_offset(list: &ObjectList, object: usize, module: usize) -> [f32; 3] {
    match &list.objects[object].modules[module].state {
        ModuleState::Slaved {
            guard_point_offset, ..
        } => *guard_point_offset,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn slaved_frames_to_wait(list: &ObjectList, object: usize, module: usize) -> i32 {
    match &list.objects[object].modules[module].state {
        ModuleState::Slaved { frames_to_wait, .. } => *frames_to_wait,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn slaved_repair_state(list: &ObjectList, object: usize, module: usize) -> i32 {
    match &list.objects[object].modules[module].state {
        ModuleState::Slaved { repair_state, .. } => *repair_state,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn slaved_repairing(list: &ObjectList, object: usize, module: usize) -> bool {
    match &list.objects[object].modules[module].state {
        ModuleState::Slaved { repairing, .. } => *repairing,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn set_slaved_frames_to_wait(list: &mut ObjectList, object: usize, module: usize, frames: i32) {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Slaved { frames_to_wait, .. } => *frames_to_wait = frames,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn set_slaved_repair_state(list: &mut ObjectList, object: usize, module: usize, state: i32) {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Slaved { repair_state, .. } => *repair_state = state,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

fn set_slaved_repairing(list: &mut ObjectList, object: usize, module: usize, repairing: bool) {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Slaved { repairing: r, .. } => *r = repairing,
        _ => unreachable!("a SlavedUpdate module"),
    }
}

/// `Team::getRelationship` of the master's team to the slave's, which is
/// what `SlavedUpdate::update` asks. Unlike `Object::getRelationship`,
/// the undetected-defector status is not consulted.
fn slaved_team_relationship(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: usize,
    to: usize,
) -> Relationship {
    let (from_team, to_team) = (list.objects[from].team, list.objects[to].team);
    let from_player = controlling_player(list, ctx, from);
    let to_player = controlling_player(list, ctx, to);
    let team = &ctx.teams.teams[from_team];
    let player = &ctx.players.players[from_player];
    if let Some(&relation) = team
        .team_relations
        .get(&to_team)
        .or_else(|| team.player_relations.get(&to_player))
        .or_else(|| player.team_relations.get(&to_team))
    {
        return relation;
    }
    ctx.players.players[from_player]
        .relations
        .get(&to_player)
        .copied()
        .unwrap_or(Relationship::Neutral)
}

/// `SlavedUpdate::stopSlavedEffects`: the slave forgets its master and
/// guard point, is selectable again, and is no longer held.
fn stop_slaved_effects(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    {
        let ModuleState::Slaved {
            slaver,
            guard_point_offset,
            ..
        } = &mut list.objects[object].modules[module].state
        else {
            unreachable!("a SlavedUpdate module");
        };
        *slaver = INVALID_ID;
        *guard_point_offset = [0.0; 3];
    }
    list.objects[object].status &= !OBJECT_STATUS_UNSELECTABLE;
    clear_disabled(list, object, DISABLED_HELD, ctx);
}

/// `Object::setLayer`: the slave follows its master's layer, leaving and
/// claiming the pathfinder's cells as that does.
fn set_slaved_layer(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    master: usize,
) -> io::Result<()> {
    let layer = list.objects[master].layer;
    crate::object::set_layer(list, ctx, object, layer)
}

/// The squared distance between two object positions, `FROM_CENTER_3D`.
fn center_distance_sqr_3d(list: &ObjectList, a: usize, b: usize) -> f32 {
    let (pa, pb) = (list.objects[a].position, list.objects[b].position);
    crate::partition::center_distance_sqr_3d_between(pa, pb)
}

/// The squared distance from an object's position to a position,
/// `FROM_CENTER_3D`.
fn center_distance_sqr_3d_to_position(list: &ObjectList, object: usize, pos: [f32; 3]) -> f32 {
    crate::partition::center_distance_sqr_3d_between(list.objects[object].position, pos)
}

/// `Coord3D::normalize`: zero length is left alone. Retail inlines both
/// `SlavedUpdate` copies (VA 0x6ad637, 0x6ad884) as `z*z + y*y`, then `x*x`.
fn normalize_3d(v: [f32; 3]) -> [f32; 3] {
    let length = ((v[2] * v[2] + v[1] * v[1]) + v[0] * v[0]).sqrt();
    if length != 0.0 {
        [v[0] / length, v[1] / length, v[2] / length]
    } else {
        v
    }
}

/// `GameLogicRandomValue(0, 2*PI)` as a direction in radians.
fn random_direction(ctx: &mut NewObjectContext<'_>) -> f32 {
    ctx.random.inclusive_i32(0, (2.0 * PI) as i32) as f32
}

/// `setRepairModelConditionStates`: clear every repair state, then set the
/// one asked for.
fn set_repair_model_condition_states(list: &mut ObjectList, object: usize, flag: &str) {
    let mut cleared = 0u128;
    for name in REPAIR_MODEL_CONDITIONS {
        cleared |= condition_bit(name);
    }
    let o = &mut list.objects[object];
    o.module_conditions = (o.module_conditions & !cleared) | condition_bit(flag);
}

/// `AIUpdateInterface::getCurLocomotor` and `Locomotor::setUltraAccurate`
/// or `setUsePreciseZPos`.
fn set_current_locomotor_flag(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    flag: u32,
    set: bool,
) {
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        return;
    };
    let Some(current) = state.current_locomotor else {
        return;
    };
    let Some(locomotor) = state.locomotor_set.locomotors.get_mut(current) else {
        return;
    };
    if set {
        locomotor.flags |= flag;
    } else {
        locomotor.flags &= !flag;
    }
}

/// `SlavedUpdate::moveToNewRepairSpot`: wander around the master by
/// `RepairRange`, at a random repair altitude, on the panic locomotors.
fn move_to_new_repair_spot(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    master: usize,
    data: &SlavedUpdateModuleData,
) -> io::Result<()> {
    if data.repair_range == 0 {
        return Ok(());
    }
    let direction = random_direction(ctx);
    let mut spot = list.objects[master].position;
    spot[0] += iron_dunes_core::fast_math::x87_mul_ext(
        data.repair_range as f32,
        iron_dunes_core::fast_math::x87_sin_cos_ext(direction).1,
    );
    spot[1] += iron_dunes_core::fast_math::x87_mul_ext(
        data.repair_range as f32,
        iron_dunes_core::fast_math::x87_sin_cos_ext(direction).0,
    );
    spot[2] = ground_height(ctx.terrain, spot[0], spot[1]);
    spot[2] += ctx
        .random
        .real_f32(data.repair_min_altitude, data.repair_max_altitude);
    {
        let ModuleState::Slaved {
            guard_point_offset, ..
        } = &mut list.objects[object].modules[module].state
        else {
            unreachable!("a SlavedUpdate module");
        };
        *guard_point_offset = spot;
    }
    if let Some(ai) = ai_module(list, object) {
        choose_locomotor_set(list, ctx, object, ai, LOCOMOTORSET_PANIC);
        set_current_locomotor_flag(list, object, ai, ULTRA_ACCURATE, true);
        ai_move_to_position(list, ctx, object, ai, spot, CommandSource::Ai)?;
        set_current_locomotor_flag(list, object, ai, PRECISE_Z_POS, true);
    }
    Ok(())
}

/// `SlavedUpdate::setRepairState`: the arm's unpack, ready, extend, weld,
/// retract and pack states, with their random waits.
fn set_repair_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    master: usize,
    data: &SlavedUpdateModuleData,
    repair_state: i32,
) -> io::Result<()> {
    let current = slaved_repair_state(list, object, module);
    if repair_state == current {
        return Ok(());
    }
    match repair_state {
        REPAIRSTATE_UNPACKING => {
            set_repair_model_condition_states(list, object, "UNPACKING");
            set_slaved_frames_to_wait(list, object, module, 15);
        }
        REPAIRSTATE_PACKING => {
            set_repair_model_condition_states(list, object, "PACKING");
            set_slaved_frames_to_wait(list, object, module, 15);
        }
        REPAIRSTATE_READY => match current {
            REPAIRSTATE_NONE => {
                set_repair_model_condition_states(list, object, "UNPACKING");
                set_slaved_repair_state(list, object, module, REPAIRSTATE_UNPACKING);
                set_slaved_frames_to_wait(list, object, module, 15);
            }
            REPAIRSTATE_WELDING => {
                set_slaved_repair_state(list, object, module, REPAIRSTATE_RETRACTING);
                set_slaved_frames_to_wait(list, object, module, 5);
                set_repair_model_condition_states(list, object, "FIRING_C");
                move_to_new_repair_spot(list, ctx, object, module, master, data)?;
            }
            _ => {
                let frames = ctx
                    .random
                    .inclusive_i32(data.min_ready_frames as i32, data.max_ready_frames as i32);
                set_slaved_repair_state(list, object, module, REPAIRSTATE_READY);
                set_slaved_frames_to_wait(list, object, module, frames);
            }
        },
        REPAIRSTATE_WELDING => {
            if current == REPAIRSTATE_READY {
                set_slaved_repair_state(list, object, module, REPAIRSTATE_EXTENDING);
                set_slaved_frames_to_wait(list, object, module, 5);
                set_repair_model_condition_states(list, object, "FIRING_B");
            } else {
                let frames = ctx
                    .random
                    .inclusive_i32(data.min_weld_frames as i32, data.max_weld_frames as i32);
                set_slaved_repair_state(list, object, module, REPAIRSTATE_WELDING);
                set_slaved_frames_to_wait(list, object, module, frames);
                // The welding particle system and sparks are the client's.
                set_slaved_repairing(list, object, module, true);
            }
        }
        _ => {}
    }
    Ok(())
}

/// `SlavedUpdate::endRepair`: back to the pack state, the update timer and
/// the normal locomotors, no longer accurate.
fn end_repair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if slaved_repair_state(list, object, module) != REPAIRSTATE_NONE {
        set_slaved_repair_state(list, object, module, REPAIRSTATE_NONE);
        set_slaved_frames_to_wait(list, object, module, SLAVED_UPDATE_RATE);
        set_slaved_repairing(list, object, module, false);
        set_repair_model_condition_states(list, object, "PACKING");
    }
    if let Some(ai) = ai_module(list, object) {
        choose_locomotor_set(list, ctx, object, ai, LOCOMOTORSET_NORMAL);
        set_current_locomotor_flag(list, object, ai, ULTRA_ACCURATE, false);
        set_current_locomotor_flag(list, object, ai, PRECISE_Z_POS, false);
    }
    Ok(())
}

/// `SlavedUpdate::doGuardLogic`: wander around the pinned point by
/// `GuardMaxRange` (the original reads that rather than the wander range)
/// and move there.
fn do_guard_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pinned: &mut [f32; 3],
    data: &SlavedUpdateModuleData,
) -> io::Result<()> {
    if data.guard_wander_range != 0 {
        let direction = random_direction(ctx);
        let offset = [
            iron_dunes_core::fast_math::x87_mul_ext(
                data.guard_max_range as f32,
                iron_dunes_core::fast_math::x87_sin_cos_ext(direction).1,
            ),
            iron_dunes_core::fast_math::x87_mul_ext(
                data.guard_max_range as f32,
                iron_dunes_core::fast_math::x87_sin_cos_ext(direction).0,
            ),
            0.0,
        ];
        pinned[0] += offset[0];
        pinned[1] += offset[1];
        let z = ground_height(ctx.terrain, pinned[0], pinned[1]);
        {
            let ModuleState::Slaved {
                guard_point_offset, ..
            } = &mut list.objects[object].modules[module].state
            else {
                unreachable!("a SlavedUpdate module");
            };
            *guard_point_offset = offset;
            guard_point_offset[2] = z;
        }
    }
    if let Some(ai) = ai_module(list, object) {
        ai_move_to_position(list, ctx, object, ai, *pinned, CommandSource::Ai)?;
    }
    Ok(())
}

/// `SlavedUpdate::doAttackLogic`: go to the master's victim, or as close to
/// it as `AttackRange` allows, wander by `AttackWanderRange`, and grant
/// `DRONE_SPOTTING` within `DistToTargetToGrantRangeBonus`.
fn do_attack_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    master: usize,
    target: usize,
    data: &SlavedUpdateModuleData,
) -> io::Result<()> {
    let target_position = list.objects[target].position;
    let master_position = list.objects[master].position;
    let distance = boundary_distance_2d_to_position(list, object, target_position);
    let attack_range = data.attack_range as f32;
    let mut attack_position = if distance > attack_range * attack_range {
        let vector = normalize_3d([
            target_position[0] - master_position[0],
            target_position[1] - master_position[1],
            target_position[2] - master_position[2],
        ]);
        let range = attack_range;
        [
            master_position[0] + vector[0] * range,
            master_position[1] + vector[1] * range,
            master_position[2] + vector[2] * range,
        ]
    } else {
        target_position
    };
    if data.attack_wander_range != 0 {
        let direction = random_direction(ctx);
        let offset = [
            iron_dunes_core::fast_math::x87_mul_ext(
                data.attack_wander_range as f32,
                iron_dunes_core::fast_math::x87_sin_cos_ext(direction).1,
            ),
            iron_dunes_core::fast_math::x87_mul_ext(
                data.attack_wander_range as f32,
                iron_dunes_core::fast_math::x87_sin_cos_ext(direction).0,
            ),
            0.0,
        ];
        attack_position[0] += offset[0];
        attack_position[1] += offset[1];
        let z = ground_height(ctx.terrain, attack_position[0], attack_position[1]);
        {
            let ModuleState::Slaved {
                guard_point_offset, ..
            } = &mut list.objects[object].modules[module].state
            else {
                unreachable!("a SlavedUpdate module");
            };
            *guard_point_offset = offset;
            guard_point_offset[2] = z;
        }
    }
    if let Some(ai) = ai_module(list, object) {
        ai_move_to_position(list, ctx, object, ai, attack_position, CommandSource::Ai)?;
    }
    let bonus_range = data.dist_to_target_to_grant_range_bonus as f32;
    if distance < bonus_range * bonus_range {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            master,
            WEAPONBONUSCONDITION_DRONE_SPOTTING,
            true,
        )?;
    }
    Ok(())
}

/// `SlavedUpdate::doScoutLogic`: go to the master's path destination, or
/// as close to it as `ScoutRange` allows, and wander by
/// `ScoutWanderRange`.
fn do_scout_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    master: usize,
    masters_destination: [f32; 3],
    data: &SlavedUpdateModuleData,
) -> io::Result<()> {
    let master_position = list.objects[master].position;
    let distance = boundary_distance_2d_to_position(list, object, masters_destination);
    let scout_range = data.scout_range as f32;
    let mut scout_position = if distance > scout_range * scout_range {
        let vector = normalize_3d([
            masters_destination[0] - master_position[0],
            masters_destination[1] - master_position[1],
            masters_destination[2] - master_position[2],
        ]);
        let range = scout_range;
        [
            master_position[0] + vector[0] * range,
            master_position[1] + vector[1] * range,
            master_position[2] + vector[2] * range,
        ]
    } else {
        masters_destination
    };
    if data.scout_wander_range != 0 {
        let direction = random_direction(ctx);
        let offset = [
            iron_dunes_core::fast_math::x87_mul_ext(
                data.scout_wander_range as f32,
                iron_dunes_core::fast_math::x87_sin_cos_ext(direction).1,
            ),
            iron_dunes_core::fast_math::x87_mul_ext(
                data.scout_wander_range as f32,
                iron_dunes_core::fast_math::x87_sin_cos_ext(direction).0,
            ),
            0.0,
        ];
        scout_position[0] += offset[0];
        scout_position[1] += offset[1];
        let z = ground_height(ctx.terrain, scout_position[0], scout_position[1]);
        {
            let ModuleState::Slaved {
                guard_point_offset, ..
            } = &mut list.objects[object].modules[module].state
            else {
                unreachable!("a SlavedUpdate module");
            };
            *guard_point_offset = offset;
            guard_point_offset[2] = z;
        }
    }
    if let Some(ai) = ai_module(list, object) {
        ai_move_to_position(list, ctx, object, ai, scout_position, CommandSource::Ai)?;
    }
    Ok(())
}

/// `SlavedUpdate::doRepairLogic`: close enough, run the arm's states and
/// weld; too far, fly to the master at a random repair altitude. Healing is
/// `RepairRatePerSecond / 30` per frame, with no damage source.
fn do_repair_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    master: usize,
    data: &SlavedUpdateModuleData,
) -> io::Result<()> {
    let Some(ai) = ai_module(list, object) else {
        return Ok(());
    };
    let distance = boundary_distance_2d(list, object, master, f32::INFINITY).1;
    let close_enough = distance < 12.0 * 12.0;
    if close_enough {
        match slaved_repair_state(list, object, module) {
            REPAIRSTATE_NONE => {
                set_repair_state(list, ctx, object, module, master, data, REPAIRSTATE_READY)?;
            }
            REPAIRSTATE_READY | REPAIRSTATE_EXTENDING
                if slaved_frames_to_wait(list, object, module) == 0 =>
            {
                set_repair_state(list, ctx, object, module, master, data, REPAIRSTATE_WELDING)?;
            }
            REPAIRSTATE_UNPACKING | REPAIRSTATE_WELDING | REPAIRSTATE_RETRACTING
                if slaved_frames_to_wait(list, object, module) == 0 =>
            {
                set_repair_state(list, ctx, object, module, master, data, REPAIRSTATE_READY)?;
            }
            _ => {}
        }
    } else {
        set_slaved_repairing(list, object, module, false);
        let radius = bounding_sphere_radius(&list.objects[master].geometry);
        let precise = distance < (radius * 2.0) * (radius * 2.0);
        set_current_locomotor_flag(list, object, ai, PRECISE_Z_POS, precise);
        let mut position = list.objects[master].position;
        let altitude = ctx
            .random
            .real_f32(data.repair_min_altitude, data.repair_max_altitude);
        position[2] += altitude;
        ai_move_to_position(list, ctx, object, ai, position, CommandSource::Ai)?;
        if slaved_frames_to_wait(list, object, module) == 0 {
            set_repair_state(list, ctx, object, module, master, data, REPAIRSTATE_READY)?;
        }
    }
    if close_enough && slaved_repairing(list, object, module) && list.objects[master].body.is_some()
    {
        // Retail multiplies by the rounded reciprocal `1.0f/30` instead of
        // dividing (0x6afeef-0x6afef2).
        let repair_amount = data.repair_rate_per_second * (1.0 / LOGICFRAMES_PER_SECOND);
        body::attempt_healing(list, ctx, master, repair_amount, None)?;
    }
    Ok(())
}

/// `SlavedUpdate::update`, every frame, though it acts only every
/// seventh while not repairing. An enslaved slave that can move checks
/// its master: one gone, dead or unmanned is freed, disabled as unmanned
/// and idled; one no longer allied takes it over. It then takes its guard
/// point's height, and repairs, attacks, scouts or guards as its ranges
/// and the master's health and victim say, clearing the master's
/// `DRONE_SPOTTING` bonus first.
pub(crate) fn update_slaved(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SlavedUpdateModuleData,
) -> io::Result<u32> {
    {
        let ModuleState::Slaved {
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
        if *repair_state == REPAIRSTATE_NONE {
            if *frames_to_wait > 0 {
                return Ok(UPDATE_SLEEP_NONE);
            }
            *frames_to_wait = SLAVED_UPDATE_RATE;
        }
    }
    let slaver = match &list.objects[object].modules[module].state {
        ModuleState::Slaved { slaver, .. } => *slaver,
        _ => unreachable!("a SlavedUpdate module"),
    };
    if slaver == INVALID_ID {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let Some(my_ai) = ai_module(list, object) else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    {
        // `getCurLocomotor` is null: a cell the pathfinder cannot classify
        // leaves no current locomotor, as it does for `isDoingGroundMovement`.
        let ai = ai(list, object, my_ai);
        if !ai.current_locomotor_known || ai.current_locomotor.is_none() {
            return Ok(UPDATE_SLEEP_NONE);
        }
    }
    let master = list.find(slaver).filter(|&m| {
        let o = &list.objects[m];
        !o.effectively_dead && o.disabled_mask & DISABLED_UNMANNED == 0
    });
    let Some(master) = master else {
        stop_slaved_effects(list, ctx, object, module);
        set_disabled(list, object, DISABLED_UNMANNED_INDEX, ctx);
        crate::ai_player::ai_idle(list, ctx, object)?;
        return Ok(UPDATE_SLEEP_NONE);
    };
    if slaved_team_relationship(list, ctx, master, object) != Relationship::Allies {
        let team = list.objects[master].team;
        crate::capture::defect(list, ctx, object, team)?;
    }
    if data.stay_on_same_layer_as_master {
        set_slaved_layer(list, ctx, object, master)?;
    }
    crate::weapon::set_weapon_bonus_condition(
        list,
        ctx,
        master,
        WEAPONBONUSCONDITION_DRONE_SPOTTING,
        false,
    )?;
    let target = ai_module(list, master)
        .map(|m| ai(list, master, m).current_victim)
        .filter(|&id| id != INVALID_ID)
        .and_then(|id| list.find(id));
    let health_percentage =
        if data.repair_rate_per_second > 0.0 && list.objects[master].body.is_some() {
            let health = body::health(&list.objects[master]);
            let max_health = body::max_health(&list.objects[master]);
            (health / max_health * 100.0) as i32
        } else {
            100
        };
    if health_percentage <= data.repair_when_health_below_percentage {
        do_repair_logic(list, ctx, object, module, master, data)?;
        return Ok(UPDATE_SLEEP_NONE);
    }
    if data.attack_range != 0 {
        if let Some(target) = target {
            end_repair(list, ctx, object, module)?;
            do_attack_logic(list, ctx, object, module, master, target, data)?;
            return Ok(UPDATE_SLEEP_NONE);
        }
    }
    if data.scout_range != 0 {
        if let Some(master_ai) = ai_module(list, master) {
            let destination = ai(list, master, master_ai)
                .path
                .as_ref()
                .and_then(|path| path.last().map(|last| path.nodes[last].position));
            if let Some(destination) = destination {
                let distance = boundary_distance_2d_to_position(list, master, destination);
                let half_range = data.guard_max_range as f32 * 0.5;
                if distance > half_range * half_range {
                    end_repair(list, ctx, object, module)?;
                    do_scout_logic(list, ctx, object, module, master, destination, data)?;
                    return Ok(UPDATE_SLEEP_NONE);
                }
            }
        }
    }
    if health_percentage < 100 {
        do_repair_logic(list, ctx, object, module, master, data)?;
        return Ok(UPDATE_SLEEP_NONE);
    }
    let master_position = list.objects[master].position;
    let offset = guard_point_offset(list, object, module);
    // Retail copies the whole master position and only adds the guard
    // offset's x and y; the slave's pinned z stays the master's z. The
    // ground height is stored in `m_guardPointOffset.z` instead.
    let mut pinned = [
        master_position[0] + offset[0],
        master_position[1] + offset[1],
        master_position[2],
    ];
    let ground = ground_height(ctx.terrain, pinned[0], pinned[1]);
    {
        let ModuleState::Slaved {
            guard_point_offset, ..
        } = &mut list.objects[object].modules[module].state
        else {
            unreachable!("a SlavedUpdate module");
        };
        guard_point_offset[2] = ground;
    }
    if data.guard_max_range != 0 {
        let idle = crate::ai::is_idle_now(list, object, my_ai);
        let pinned_distance = center_distance_sqr_3d_to_position(list, object, pinned);
        let master_distance = center_distance_sqr_3d(list, object, master);
        let stray = STRAY_MULTIPLIER * data.guard_max_range as f32;
        if (idle && pinned_distance > CLOSE_ENOUGH_SQR) || master_distance > stray * stray {
            end_repair(list, ctx, object, module)?;
            do_guard_logic(list, ctx, object, module, &mut pinned, data)?;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `SpawnBehavior::maySpawnSelfTaskAI`: whether a spawner lets one more
/// member go off on its own. It never does with no spawned members or no
/// squirrelliness to spare, nor when the spawner was last told what to do
/// by other than the AI; otherwise the share already self tasking must be
/// below the member's ratio. The spawner's count starts at
/// `NONE_SPAWNED_YET`, as in the original, not zero.
fn may_spawn_self_task_ai(
    list: &ObjectList,
    master: usize,
    spawner: usize,
    max_self_taskers_ratio: f32,
) -> bool {
    let ModuleState::Spawn(state) = &list.objects[master].modules[spawner].state else {
        unreachable!("a SpawnBehavior module");
    };
    if state.spawn_count == 0 || max_self_taskers_ratio == 0.0 {
        return false;
    }
    let Some(master_ai) = ai_module(list, master) else {
        return false;
    };
    if ai(list, master, master_ai).last_command_source != CommandSource::Ai {
        return false;
    }
    state.self_tasking_spawn_count as f32 / (state.spawn_count as f32) < max_self_taskers_ratio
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
/// its locomotors. Standing, it stops when the nexus idles. A member the
/// nexus lets go its own way below its squirrelliness, and which no other
/// command of its own has touched, looks for a mood target: one different
/// from its victim starts an attack with 999 shots from the AI and marks
/// it self tasking. With no target, with the share reached or without
/// squirrelliness, it starts no new attack; with no victim it attacks the
/// nexus's last victim it remembers (`m_primaryVictimID`, forgotten when the
/// nexus idles) with 999 shots and loses the mark.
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
    // The nexus's current victim becomes the remembered primary victim
    // (`reference/ea-MobMemberSlavedUpdate.cpp:198-207`).
    if let Some(master_victim) = list.find(ai(list, master, master_ai).current_victim) {
        let id = list.objects[master_victim].id;
        let ModuleState::MobMemberSlaved { primary_victim, .. } =
            &mut list.objects[object].modules[module].state
        else {
            unreachable!("a MobMemberSlavedUpdate module");
        };
        *primary_victim = id;
    }
    let Some(ModuleData::MobMemberSlavedUpdate(data)) = module_data(list, ctx, object, module)
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    let (must_catch_up_radius, squirrelliness, bail_time) = (
        data.must_catch_up_radius as f32,
        // `onObjectCreated`: `MIN(MAX_SQUIRRELLINESS, MAX(0, ratio))`.
        data.squirrelliness_ratio.clamp(0.0, MAX_SQUIRRELLINESS),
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
            // `AIUpdateInterface::getGoalPosition` is the state machine's
            // goal position, not the pathfinder's goal cell.
            let new = machine_goal_position(list, master, master_ai);
            if length_x_last(new) < 1.0 {
                ai_move_to_position(list, ctx, object, my_ai, master_position, CommandSource::Ai)?;
            } else {
                let mine = machine_goal_position(list, object, my_ai);
                let delta = [mine[0] - new[0], mine[1] - new[1], mine[2] - new[2]];
                if length_y_last(delta) > 5.0 * PATHFIND_CELL_SIZE_F {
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
    let Some(spawner) = (0..list.objects[master].modules.len()).find(|&m| {
        matches!(
            &list.objects[master].modules[m].state,
            ModuleState::Spawn(_)
        )
    }) else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    if crate::ai::is_idle_now(list, master, master_ai) {
        crate::ai_player::ai_idle(list, ctx, object)?;
        let ModuleState::MobMemberSlaved { primary_victim, .. } =
            &mut list.objects[object].modules[module].state
        else {
            unreachable!("a MobMemberSlavedUpdate module");
        };
        *primary_victim = crate::object::INVALID_ID;
        return Ok(UPDATE_SLEEP_NONE);
    }
    // `maySpawnSelfTaskAI`, then the member's own last command: one the
    // player or a script has directed more recently than the AI keeps to
    // it.
    let victim = list.find(ai(list, object, my_ai).current_victim);
    let mut self_tasked = false;
    if may_spawn_self_task_ai(list, master, spawner, squirrelliness)
        && ai(list, object, my_ai).last_command_source != CommandSource::Ai
    {
        let new_target = crate::ai::mood::next_mood_target(list, ctx, object, my_ai, false, false)?;
        if let Some(new_target) = new_target.filter(|&new_target| Some(new_target) != victim) {
            crate::ai::attack::ai_attack_object_with_max_shots(
                list,
                ctx,
                object,
                my_ai,
                new_target,
                999,
                CommandSource::Ai,
            )?;
            self_tasked = true;
        }
    }
    // `if (!victim)`: a member with no victim attacks the remembered
    // primary victim with 999 shots from the AI and loses the mark; after
    // a self task the new target stands in for its `victim`, as in the
    // original (`reference/ea-MobMemberSlavedUpdate.cpp:334-345`).
    if !self_tasked && victim.is_none() {
        let ModuleState::MobMemberSlaved { primary_victim, .. } =
            list.objects[object].modules[module].state
        else {
            unreachable!("a MobMemberSlavedUpdate module");
        };
        if let Some(primary) = list.find(primary_victim) {
            crate::ai::attack::ai_attack_object_with_max_shots(
                list,
                ctx,
                object,
                my_ai,
                primary,
                999,
                CommandSource::Ai,
            )?;
        }
    }
    let ModuleState::MobMemberSlaved {
        is_self_tasking, ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    if self_tasked {
        *is_self_tasking = true;
    } else if victim.is_none() {
        *is_self_tasking = false;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `AIUpdateInterface::getGoalPosition`: `getStateMachine()->getGoalPosition()`
/// (`reference/ea-AIUpdate.h:656`).
fn machine_goal_position(list: &ObjectList, object: usize, module: usize) -> [f32; 3] {
    ai(list, object, module)
        .machine
        .as_ref()
        .map_or([0.0; 3], |m| m.goal_position)
}

/// `nuPos.length()` in `MobMemberSlavedUpdate::update` as retail inlines
/// it (VA 0x6aeb1c-0x6aeb38): `y*y + z*z`, then `x*x`.
fn length_x_last([x, y, z]: [f32; 3]) -> f32 {
    ((y * y + z * z) + x * x).sqrt()
}

/// `goalDelta.length()` there (VA 0x6aeb89-0x6aeb9b): `x*x + z*z`, then
/// `y*y`.
fn length_y_last([x, y, z]: [f32; 3]) -> f32 {
    ((x * x + z * z) + y * y).sqrt()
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
    let surfaces = list
        .pathfinder
        .valid_surfaces_at(list.objects[object].layer, x, y);
    let Some(data) = module_data(list, ctx, object, module).and_then(|d| d.ai_update()) else {
        unreachable!("an AI module");
    };
    let now = ctx.frame;
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    if state.choose_locomotor_set_noting_change(
        data,
        set,
        ctx.locomotors,
        now,
        ctx.random,
        surfaces,
    ) == Some(true)
    {
        list.recompute_group_speed_of(object);
    }
}

#[cfg(test)]
mod length_order_tests {
    use super::*;

    #[test]
    fn slaved_and_mob_member_lengths_follow_retail_summation_order() {
        // (z*z + y*y) + x*x: 0x435e_675c; x-first gives 0x435e_675b.
        let v = [202.55f32, 33.87, 85.38];
        assert_eq!(length_x_last(v).to_bits(), 0x435e_675c);
        let len = f32::from_bits(0x435e_675c);
        assert_eq!(
            normalize_3d(v).map(f32::to_bits),
            v.map(|c| (c / len).to_bits())
        );
        // (x*x + z*z) + y*y: 0x43cd_d9cd; x-first gives 0x43cd_d9ce.
        let d = [-188.46f32, 295.53, 215.97];
        assert_eq!(length_y_last(d).to_bits(), 0x43cd_d9cd);
    }
}
