// Based on EA's RebuildHoleBehavior.cpp and RebuildHoleExposeDie.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `RebuildHoleExposeDie` and `RebuildHoleBehavior`: a dying building of
//! an active player leaves a hole in its place, which waits for a worker
//! to rebuild it and heals meanwhile. The worker builds or resumes a free
//! reconstruction on the hole's site; while it does, the hole is masked
//! and the worker is unselectable. Finishing hands the hole's name to the
//! reconstruction and removes both the hole and its worker.
use crate::ai_player::construct;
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

/// `OBJECT_STATUS_UNSELECTABLE`.
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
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
    /// `m_workerTemplate`, resolved when the first worker is spawned.
    pub worker_template: Option<usize>,
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut RebuildHole {
    match &mut list.objects[object].modules[module].state {
        ModuleState::RebuildHole(state) => state,
        _ => unreachable!("a RebuildHoleBehavior"),
    }
}

/// `Object::maskObject`: sets or clears `OBJECT_STATUS_MASKED`; masking also
/// deselects the hole for every player except the one controlling it
/// (`reference/ea-Object.cpp:3336-3355`). Masking does not unregister it from
/// the partition.
fn mask_object(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, mask: bool) {
    if mask {
        list.objects[object].status |= OBJECT_STATUS_MASKED;
        let controlling = controlling_player(list, ctx, object);
        crate::dispatch::selection::deselect_object_from_all_players_except(
            list,
            ctx,
            object,
            controlling,
        );
    } else {
        list.objects[object].status &= !OBJECT_STATUS_MASKED;
    }
}

/// `RebuildHoleBehavior::transferBombs`: every mine whose `StickyBombUpdate`
/// targets the hole targets the reconstruction instead. The object scan is
/// `getFirstObject`/`getNextObject`, the original's list order (newest
/// first), and only the first sticky module of a mine is considered, as
/// `findUpdateModule` does.
fn transfer_bombs(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    hole: usize,
    reconstruction: usize,
) {
    let hole_id = list.objects[hole].id;
    let reconstruction_id = list.objects[reconstruction].id;
    let slots: Vec<usize> = list.slots().collect();
    for bomb in slots.into_iter().rev() {
        if !list.is_live(bomb)
            || !crate::game_logic::is_kind_of(
                &ctx.things.templates[list.objects[bomb].template],
                "MINE",
            )
        {
            continue;
        }
        for module in &mut list.objects[bomb].modules {
            if let ModuleState::StickyBomb { target, .. } = &mut module.state {
                if *target == hole_id {
                    *target = reconstruction_id;
                }
                break;
            }
        }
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
    mask_object(list, ctx, object, false);
    Ok(())
}

/// `RebuildHoleBehavior::startRebuildProcess`: save what the hole rebuilds
/// and the object that spawned it, then start the worker respawn process
/// anew, killing any worker it still has. A hole without the behavior
/// does nothing.
pub(crate) fn start_rebuild_process(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    hole: usize,
    rebuild_template: usize,
    spawner_id: crate::object::ObjectId,
) -> io::Result<()> {
    let module = list.objects[hole]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::RebuildHole(_)));
    let Some(module) = module else {
        return Ok(());
    };
    let worker_id = {
        let s = state(list, hole, module);
        s.rebuild_template = Some(rebuild_template);
        s.spawner_id = spawner_id;
        s.worker_id
    };
    let worker = list.find(worker_id);
    let Some(iron_dunes_data::module::ModuleData::RebuildHoleBehavior(d)) =
        crate::upgrade::module_data(list, ctx, hole, module)
    else {
        unreachable!("a RebuildHoleBehavior");
    };
    new_worker_respawn_process(list, ctx, hole, module, d, worker)
}

/// The worker-spawning half of `update`: the hole makes a worker on its
/// own team at its position, then tells its AI to build a free
/// reconstruction, or to resume the one it already had. Attackers of the
/// hole follow the reconstruction before the hole is masked; the worker
/// becomes unselectable, the reconstruction's producer is the hole (so its
/// death can give the attack back), and mines on the hole follow it. The
/// worker template is resolved once and kept.
fn spawn_worker(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &RebuildHoleBehaviorModuleData,
    existing: Option<usize>,
) -> io::Result<(usize, Option<usize>)> {
    let s = *state(list, object, module);
    let template = if let Some(template) = s.worker_template {
        template
    } else {
        let Some(template) = ctx.things.find_index(&d.worker_template_name) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "no WorkerObjectName {}",
                    String::from_utf8_lossy(&d.worker_template_name)
                ),
            ));
        };
        state(list, object, module).worker_template = Some(template);
        template
    };
    let Some(rebuild) = s.rebuild_template else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a rebuild hole has no building to rebuild",
        ));
    };
    let hole_team = list.objects[object].team;
    let hole_id = list.objects[object].id;
    let (pos, angle) = (
        list.objects[object].position,
        list.objects[object].orientation,
    );
    let worker = new_object(list, ctx, template, Some(hole_team), 0)?;
    set_position(list, ctx, worker, pos)?;
    let worker_id = list.objects[worker].id;
    state(list, object, module).worker_id = worker_id;

    if crate::pathfind::ai_module(list, worker).is_none() {
        // The original leaves a worker with no `AIUpdateInterface` in place,
        // without masking itself or forgetting a reconstruction it already
        // had; that reconstruction can complete in this same update.
        return Ok((worker, existing));
    }
    let reconstructing = if let Some(reconstructing) = existing {
        crate::ai::dozer::ai_resume_construction(list, ctx, worker, reconstructing)?;
        reconstructing
    } else {
        let player = controlling_player(list, ctx, object);
        construct(list, ctx, player, worker, rebuild, pos, angle, true)?
            .expect("a rebuild skips construct's checks")
    };
    let reconstruction_id = list.objects[reconstructing].id;
    // Before masking, as in the original: the hole is still a target then.
    crate::ai::transfer_attack(list, ctx, hole_id, reconstruction_id);
    state(list, object, module).reconstructing_id = reconstruction_id;
    list.objects[reconstructing].producer = hole_id;
    list.objects[worker].status |= OBJECT_STATUS_UNSELECTABLE;
    mask_object(list, ctx, object, true);
    transfer_bombs(list, ctx, object, reconstructing);
    Ok((worker, Some(reconstructing)))
}

/// `update`: a worker gone or a reconstruction gone starts the wait for a
/// new worker anew; once the wait runs out, a worker is made on the hole's
/// team and either builds a new free reconstruction or resumes the old
/// one. A hurt hole heals a fraction of its greatest health each frame,
/// from itself. When the reconstruction completes, the hole's name goes to
/// it and the worker and hole are destroyed. It never sleeps.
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
    if worker.is_none() {
        let spawn_due = {
            let s = state(list, object, module);
            if s.worker_wait_counter > 0 {
                s.worker_wait_counter -= 1;
                s.worker_wait_counter == 0
            } else {
                false
            }
        };
        if spawn_due {
            let (made, resumed) = spawn_worker(list, ctx, object, module, d, reconstructing)?;
            worker = Some(made);
            reconstructing = resumed;
        }
    }
    let o = &list.objects[object];
    let (health, max) = (body::health(o), body::max_health(o));
    if health < max {
        // Retail multiplies by the rounded reciprocal `1.0f/30` instead of
        // dividing (0x677620-0x677638).
        let amount = (d.hole_health_regen_percent_per_second * (1.0 / 30.0)) * max;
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

/// `RebuildHoleBehavior::~RebuildHoleBehavior`: deleting the hole instead
/// of killing it still destroys the worker it tracks. The original runs
/// this when the object actually leaves the list at the end of the frame,
/// after its `onDelete` modules, so the worker joins the end of the destroy
/// list and is deleted in the same pass. A death has already destroyed the
/// worker and cleared the ID, and an already flagged worker is ignored.
pub(crate) fn on_delete_instance(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let worker_ids: Vec<ObjectId> = list.objects[object]
        .modules
        .iter()
        .filter_map(|m| match &m.state {
            ModuleState::RebuildHole(s) => Some(s.worker_id),
            _ => None,
        })
        .collect();
    for id in worker_ids {
        if id == INVALID_ID {
            continue;
        }
        if let Some(worker) = list.find(id) {
            destroy_object(list, ctx, worker)?;
        }
    }
    Ok(())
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
    let rubble = body::set_max_health(
        &mut list.objects[hole],
        thing,
        &ctx.body,
        d.hole_max_health,
        MaxHealthChange::SameCurrentHealth,
    );
    body::reclassify_rubble(list, ctx, hole, rubble)?;
    // startRebuildProcess: the building it replaces and the object that
    // spawned the hole.
    let (rebuild, spawner) = (list.objects[us].template, list.objects[us].id);
    start_rebuild_process(list, ctx, hole, rebuild, spawner)?;
    if d.transfer_attackers {
        let (from, to) = (list.objects[us].id, list.objects[hole].id);
        crate::ai::transfer_attack(list, ctx, from, to);
    }
    Ok(())
}
