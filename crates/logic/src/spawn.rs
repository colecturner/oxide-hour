// Based on EA's SpawnBehavior.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpawnBehavior`, an object that makes and replaces its slaves: a
//! Stinger site's soldiers, a mob's members.

use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::controlling_player;
use iron_dunes_data::module::SpawnBehaviorModuleData;
use std::io;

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
        }
    }
}

fn spawn(list: &mut ObjectList, object: usize, module: usize) -> &mut Spawn {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Spawn(spawn) => spawn,
        _ => unreachable!("a SpawnBehavior module"),
    }
}

/// `SpawnBehavior::update`, every frame. A mob's aggregate health, which
/// would take its members' health, veterancy and selection, is not
/// ported. The first update sets each slave's replacement time: with an
/// initial burst, whether the spawner was produced (a map object was
/// not, so 0), as the original pushes that rather than the birth frame
/// it computes; otherwise the slave's index. Then every half second, if
/// it should spawn, each slave whose time has passed is made, which is
/// not ported: a slave leaves through the spawner's exit, at the art's
/// spawn points (a Stinger site) or told to move to a rally point (a
/// supply stash's worker), which needs the pathfinder. A spawner that is turned off, under construction, sold
/// or the neutral player's does not spawn, and a one-shot spawner being
/// reconstructed turns itself off.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpawnBehaviorModuleData,
) -> io::Result<u32> {
    if data.aggregate_health {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a spawner's aggregate health is not ported",
        ));
    }
    let s = spawn(list, object, module);
    if !s.initial_burst_times_inited {
        s.initial_burst_times_inited = true;
        let runtime_produced = 0;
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
        let now = ctx.frame as i32;
        if spawn(list, object, module)
            .replacement_times
            .iter()
            .any(|&time| now > time)
        {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "making a spawner's slaves is not ported",
            ));
        }
        let s = spawn(list, object, module);
        if data.is_one_shot && s.one_shot_countdown <= 0 {
            s.active = false;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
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
