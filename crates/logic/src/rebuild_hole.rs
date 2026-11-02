// Based on EA's RebuildHoleBehavior.cpp and RebuildHoleExposeDie.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `RebuildHoleExposeDie` and `RebuildHoleBehavior`: a dying building of
//! an active player leaves a hole in its place, which waits for a worker
//! to rebuild it and heals meanwhile. The worker itself is not ported.
use crate::body::{self, MaxHealthChange};
use crate::death::is_die_applicable;
use crate::destroy::destroy_object;
use crate::module::ModuleState;
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::controlling_player;
use iron_dunes_data::module::{RebuildHoleBehaviorModuleData, RebuildHoleExposeDieModuleData};
use std::io;

/// `OBJECT_STATUS_MASKED`.
const OBJECT_STATUS_MASKED: u128 = 1 << 22;

/// `RebuildHoleBehavior`'s state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RebuildHole {
    pub worker_id: ObjectId,
    pub reconstructing_id: ObjectId,
    pub spawner_id: ObjectId,
    pub worker_wait_counter: u32,
    /// What it rebuilds, a template index.
    pub rebuild_template: Option<usize>,
}

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut RebuildHole {
    match &mut list.objects[object].modules[module].state {
        ModuleState::RebuildHole(state) => state,
        _ => unreachable!("a RebuildHoleBehavior"),
    }
}

/// `newWorkerRespawnProcess`: a worker it has is destroyed, the wait for
/// the next starts, and the hole is unmasked.
fn new_worker_respawn_process(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &RebuildHoleBehaviorModuleData,
    worker: Option<usize>,
) -> io::Result<()> {
    if let Some(worker) = worker {
        destroy_object(list, ctx, worker)?;
    }
    let s = state(list, object, module);
    s.worker_id = INVALID_ID;
    s.worker_wait_counter = d.worker_respawn_delay as u32;
    list.objects[object].status &= !OBJECT_STATUS_MASKED;
    Ok(())
}

/// `update`: a worker gone or a reconstruction gone starts the wait for a
/// new worker anew; once the wait runs out, the worker is made (not
/// ported). A hurt hole heals a fraction of its greatest health each
/// frame, from itself. It never sleeps.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &RebuildHoleBehaviorModuleData,
) -> io::Result<u32> {
    let mut worker = None;
    let s = *state(list, object, module);
    if s.worker_id != INVALID_ID {
        worker = list.find(s.worker_id);
        if worker.is_none() {
            new_worker_respawn_process(list, ctx, object, module, d, None)?;
        }
    }
    let mut reconstructing = None;
    let s = *state(list, object, module);
    if s.reconstructing_id != INVALID_ID {
        reconstructing = list.find(s.reconstructing_id);
        if reconstructing.is_none() {
            new_worker_respawn_process(list, ctx, object, module, d, worker)?;
            state(list, object, module).reconstructing_id = INVALID_ID;
        }
    }
    let s = state(list, object, module);
    if worker.is_none() && s.worker_wait_counter > 0 {
        s.worker_wait_counter -= 1;
        if s.worker_wait_counter == 0 {
            return Err(unsupported("a rebuild hole's worker is not ported"));
        }
    }
    let o = &list.objects[object];
    let (health, max) = (body::health(o), body::max_health(o));
    if health < max {
        let amount = (d.hole_health_regen_percent_per_second / 30.0) * max;
        body::attempt_healing(list, ctx, object, amount, Some(object))?;
    }
    if let Some(reconstructing) = reconstructing {
        if list.objects[reconstructing].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
            let name = list.objects[object].name.clone();
            crate::script_engine::transfer_object_name(list, &name, reconstructing);
            if let Some(worker) = worker {
                destroy_object(list, ctx, worker)?;
            }
            destroy_object(list, ctx, object)?;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `RebuildHoleBehavior::onDie`: its worker, if any, and it are destroyed,
/// whatever the death.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let s = state(list, object, module);
    if s.worker_id != INVALID_ID {
        let id = s.worker_id;
        if let Some(worker) = list.find(id) {
            destroy_object(list, ctx, worker)?;
            state(list, object, module).worker_id = INVALID_ID;
        }
    }
    destroy_object(list, ctx, object)
}

/// `RebuildHoleExposeDie::onDie`: a building of an active player other
/// than the neutral one, not under construction, leaves its hole on its
/// team, where it stood and facing as it faced, as big as it was, with
/// its name, on the pathfinding map, its greatest health that of the
/// data. The hole starts the wait for a worker to rebuild the building,
/// and (if the data says) those attacking the building attack the hole.
pub(crate) fn expose_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    us: usize,
    d: &RebuildHoleExposeDieModuleData,
    info: &body::DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, us, &d.die.die_mux, info) {
        return Ok(());
    }
    let player = controlling_player(list, ctx, us);
    let p = &ctx.players.players[player];
    if player == 0
        || p.observer
        || p.is_player_dead
        || list.objects[us].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
    {
        return Ok(());
    }
    let Some(template) = ctx.things.find_index(&d.hole_name) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("no HoleName {}", String::from_utf8_lossy(&d.hole_name)),
        ));
    };
    let team = list.objects[us].team;
    let hole = new_object(list, ctx, template, Some(team), 0)?;
    let (pos, angle) = (list.objects[us].position, list.objects[us].orientation);
    set_position(list, ctx, hole, pos)?;
    set_orientation(list, ctx, hole, angle)?;
    // Object::setGeometryInfo: registered again for its new size.
    list.objects[hole].geometry = list.objects[us].geometry;
    if list.partition.data.get(hole).is_some_and(Option::is_some) {
        crate::partition::unregister_object(list, hole);
        crate::partition::register_object(list, hole);
    }
    let name = list.objects[us].name.clone();
    crate::script_engine::transfer_object_name(list, &name, hole);
    crate::pathfind::add_object_to_pathfind_map(list, ctx, hole);
    let thing = &ctx.things.templates[template];
    body::set_max_health(
        &mut list.objects[hole],
        thing,
        &ctx.body,
        d.hole_max_health,
        MaxHealthChange::SameCurrentHealth,
    );
    let module = list.objects[hole]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::RebuildHole(_)));
    if let Some(module) = module {
        // startRebuildProcess.
        let (rebuild, spawner) = (list.objects[us].template, list.objects[us].id);
        let s = state(list, hole, module);
        s.rebuild_template = Some(rebuild);
        s.spawner_id = spawner;
        let worker_id = s.worker_id;
        let worker = list.find(worker_id);
        let Some(iron_dunes_data::module::ModuleData::RebuildHoleBehavior(rd)) =
            crate::upgrade::module_data(list, ctx, hole, module)
        else {
            unreachable!("a RebuildHoleBehavior");
        };
        new_worker_respawn_process(list, ctx, hole, module, rd, worker)?;
    }
    if d.transfer_attackers {
        let (from, to) = (list.objects[us].id, list.objects[hole].id);
        crate::ai::transfer_attack(list, ctx, from, to);
    }
    Ok(())
}
