// Based on EA's ProductionUpdate.cpp, ProductionExitUpdate/*.cpp and
// DockUpdate/*.cpp (each class's xfer); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ProductionUpdate`, the production exits and the docks.
use super::{
    data, state, unkept_i32, unkept_real, unkept_u32, xfer_coord, ModuleXfer, ModuleXferArgs,
};
use crate::module::ModuleState;
use crate::module_xfer::update_module;
use crate::object_xfer::{invalid, version, xfer_bit_names};
use crate::production::ProductionEntry;
use oxide_hour_core::xfer::{Xfer, XferMode};
use oxide_hour_data::module::{ModuleData, MODEL_CONDITION_NAMES};
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"ProductionUpdate" => ModuleXfer::with_extras(production, production_extras),
        b"DefaultProductionExitUpdate" | b"SupplyCenterProductionExitUpdate" => {
            ModuleXfer::retail(rally_point_exit)
        }
        b"QueueProductionExitUpdate" => ModuleXfer::retail(queue_exit),
        b"SpawnPointProductionExitUpdate" => {
            ModuleXfer::with_extras(spawn_point_exit, spawn_point_exit_extras)
        }
        b"SupplyCenterDockUpdate" => ModuleXfer::with_extras(supply_center_dock, dock_extras),
        b"SupplyWarehouseDockUpdate" => ModuleXfer::with_extras(supply_warehouse_dock, dock_extras),
        b"RepairDockUpdate" => ModuleXfer::with_extras(repair_dock, dock_extras),
        b"RailedTransportDockUpdate" => ModuleXfer::retail(railed_transport_dock),
        _ => return None,
    })
}

/// `PRODUCTION_UNIT` and `PRODUCTION_UPGRADE`.
const PRODUCTION_UNIT: u32 = 1;
const PRODUCTION_UPGRADE: u32 = 2;
/// `DOOR_NONE_AVAILABLE` and `DOOR_NONE_NEEDED`.
const DOOR_NONE_AVAILABLE: i32 = -1;
const DOOR_NONE_NEEDED: i32 = -2;

/// `ProductionUpdate::xfer` version 1 (`ProductionUpdate.cpp:1227`): the
/// queue (type, the thing's or upgrade's name, ID, percent complete,
/// frames, quantities and exit door), then the unique ID, the queue's
/// count, the construction complete frame, the doors (`DoorInfo`'s three
/// frames and `m_holdOpen`, padded to 16 bytes), and the model condition
/// changes. The port keeps no percent complete: it is written as the
/// update works it out from the frames under construction. A load builds
/// the queue anew.
fn production(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let things = args.ctx.things;
    let upgrades = args.ctx.upgrades;
    let saving = xfer.mode() == XferMode::Save;
    let percents: Vec<f32> = if saving {
        let player = crate::upgrade::controlling_player(args.list, args.ctx, args.object);
        let queue = match &args.list.objects[args.object].modules[args.module].state {
            ModuleState::Production(p) => p.queue.clone(),
            _ => return Err(invalid("a ProductionUpdate without its state")),
        };
        queue
            .iter()
            .map(|e| {
                let total = match e.upgrade {
                    Some(u) => (upgrades.templates[u].build_time * 30.0) as i32,
                    None => {
                        crate::production::calc_time_to_build(args.list, args.ctx, player, e.unit)
                    }
                };
                e.frames_under_construction as f32 / total as f32 * 100.0
            })
            .collect()
    } else {
        Vec::new()
    };
    let p = state!(args, ModuleState::Production(p) => p, "ProductionUpdate");
    let mut count = u16::try_from(p.queue.len()).map_err(|_| invalid("too long a queue"))?;
    xfer.xfer_unsigned_short(&mut count)?;
    if !saving {
        p.queue.clear();
    }
    for i in 0..usize::from(count) {
        let mut e = if saving {
            p.queue[i]
        } else {
            ProductionEntry::default()
        };
        let mut kind = if e.upgrade.is_some() {
            PRODUCTION_UPGRADE
        } else {
            PRODUCTION_UNIT
        };
        xfer.xfer_unsigned_int(&mut kind)?;
        let mut name = match e.upgrade {
            Some(u) => upgrades.templates[u].name.clone(),
            None => things.templates[e.unit].name.clone(),
        };
        xfer.xfer_ascii_string(&mut name)?;
        if !saving {
            let lossy = || String::from_utf8_lossy(&name).into_owned();
            match kind {
                PRODUCTION_UNIT => {
                    e.unit = things
                        .templates
                        .iter()
                        .position(|t| t.name == name)
                        .ok_or_else(|| {
                            invalid(format!(
                                "ProductionUpdate::xfer - Cannot find template '{}'",
                                lossy()
                            ))
                        })?;
                }
                PRODUCTION_UPGRADE => {
                    e.upgrade = Some(
                        upgrades
                            .templates
                            .iter()
                            .position(|t| t.name == name)
                            .ok_or_else(|| {
                                invalid(format!(
                                    "ProductionUpdate::xfer - Cannot find upgrade '{}'",
                                    lossy()
                                ))
                            })?,
                    );
                }
                _ => return Err(invalid(format!("production type {kind}"))),
            }
        }
        xfer.xfer_unsigned_int(&mut e.production_id)?;
        unkept_real(xfer, percents.get(i).copied().unwrap_or(0.0))?;
        xfer.xfer_int(&mut e.frames_under_construction)?;
        xfer.xfer_int(&mut e.quantity_total)?;
        xfer.xfer_int(&mut e.quantity_produced)?;
        let mut door = match e.exit_door {
            Some(d) => i32::try_from(d).map_err(|_| invalid("a door past an Int"))?,
            None if e.exit_door_none_needed => DOOR_NONE_NEEDED,
            None => DOOR_NONE_AVAILABLE,
        };
        xfer.xfer_int(&mut door)?;
        if !saving {
            e.exit_door = usize::try_from(door).ok();
            e.exit_door_none_needed = door == DOOR_NONE_NEEDED;
            p.queue.push(e);
        }
    }
    xfer.xfer_unsigned_int(&mut p.unique_id)?;
    let mut production_count = p.queue.len() as u32;
    xfer.xfer_unsigned_int(&mut production_count)?;
    xfer.xfer_unsigned_int(&mut p.construction_complete_frame)?;
    for door in &mut p.doors {
        xfer.xfer_unsigned_int(&mut door.opened_frame)?;
        xfer.xfer_unsigned_int(&mut door.wait_open_frame)?;
        xfer.xfer_unsigned_int(&mut door.closed_frame)?;
        xfer.xfer_bool(&mut door.hold_open)?;
        // The struct's padding.
        let mut pad = [0u8; 3];
        xfer.xfer_user(&mut pad)?;
    }
    xfer_bit_names(xfer, &mut p.clear_flags, &MODEL_CONDITION_NAMES)?;
    xfer_bit_names(xfer, &mut p.set_flags, &MODEL_CONDITION_NAMES)?;
    xfer.xfer_bool(&mut p.flags_dirty)
}

/// Each entry's unit as the port keeps it for an upgrade too, and whether
/// its door holds a parking space.
fn production_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let p = state!(args, ModuleState::Production(p) => p, "ProductionUpdate");
    let mut count = p.queue.len() as u32;
    xfer.xfer_unsigned_int(&mut count)?;
    if count as usize != p.queue.len() {
        return Err(invalid("the production extras' queue is not the queue"));
    }
    for e in &mut p.queue {
        let mut unit = e.unit as u32;
        xfer.xfer_unsigned_int(&mut unit)?;
        e.unit = unit as usize;
        xfer.xfer_bool(&mut e.parking_space_reserved)?;
    }
    Ok(())
}

/// The rally point, kept on the module.
fn xfer_rally_point(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let module = args.module();
    let mut point = module.rally_point.unwrap_or([0.0; 3]);
    let mut exists = module.rally_point.is_some();
    xfer_coord(xfer, &mut point)?;
    xfer.xfer_bool(&mut exists)?;
    module.rally_point = exists.then_some(point);
    Ok(())
}

/// `DefaultProductionExitUpdate::xfer` and
/// `SupplyCenterProductionExitUpdate::xfer`, each version 1
/// (`ProductionExitUpdate/DefaultProductionExitUpdate.cpp:196`,
/// `ProductionExitUpdate/SupplyCenterProductionExitUpdate.cpp:225`):
/// `m_rallyPoint` and `m_rallyPointExists`.
fn rally_point_exit(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    xfer_rally_point(xfer, args)
}

/// `QueueProductionExitUpdate::xfer` version 1
/// (`ProductionExitUpdate/QueueProductionExitUpdate.cpp:316`). The port
/// keeps no `m_creationClearDistance`, which only the client's exit path
/// reads: the constructor's 0.
fn queue_exit(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let delay = state!(args, ModuleState::QueueExit { current_delay, .. } => current_delay,
        "QueueProductionExitUpdate");
    xfer.xfer_unsigned_int(delay)?;
    xfer_rally_point(xfer, args)?;
    unkept_real(xfer, 0.0)?;
    let burst = state!(args, ModuleState::QueueExit { current_burst_count, .. } =>
        current_burst_count, "QueueProductionExitUpdate");
    xfer.xfer_unsigned_int(burst)
}

/// `SpawnPointProductionExitUpdate::xfer` version 1
/// (`ProductionExitUpdate/SpawnPointProductionExitUpdate.cpp:205`): only
/// the occupiers; the bones are found again when first asked for.
fn spawn_point_exit(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    let s = state!(args, ModuleState::SpawnPointExit(s) => s, "SpawnPointProductionExitUpdate");
    for id in &mut s.occupiers {
        xfer.xfer_object_id(id)?;
    }
    Ok(())
}

/// The spawn points as found: retail finds them again after a load, from
/// the same bones at the same place.
fn spawn_point_exit_extras(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    use crate::sx::Sx;
    version(xfer, 1)?;
    let s = state!(args, ModuleState::SpawnPointExit(s) => s, "SpawnPointProductionExitUpdate");
    s.bones_initialized.sx(xfer)?;
    s.points.sx(xfer)?;
    s.angles.sx(xfer)
}

/// `DockUpdate::xfer` version 1 (`DockUpdate/DockUpdate.cpp:556`). A dock
/// class the port does not model writes its constructor's values.
fn dock_update(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)?;
    if matches!(args.state(), ModuleState::Unported) {
        let mut d = constructed_dock(args)?;
        return dock_fields(xfer, &mut d);
    }
    let d = state!(args, ModuleState::Dock(d) => d, "DockUpdate");
    dock_fields(xfer, d)
}

fn dock_fields(xfer: &mut dyn Xfer, d: &mut crate::dock::Dock) -> io::Result<()> {
    xfer_coord(xfer, &mut d.enter_position)?;
    xfer_coord(xfer, &mut d.dock_position)?;
    xfer_coord(xfer, &mut d.exit_position)?;
    xfer.xfer_int(&mut d.number_approach_positions)?;
    xfer.xfer_bool(&mut d.positions_loaded)?;
    let mut size = d.approach_positions.len() as i32;
    xfer.xfer_int(&mut size)?;
    let size = usize::try_from(size).map_err(|_| invalid("a negative vector size"))?;
    d.approach_positions.resize(size, [0.0; 3]);
    for p in &mut d.approach_positions {
        xfer_coord(xfer, p)?;
    }
    let mut size = d.approach_position_owners.len() as i32;
    xfer.xfer_int(&mut size)?;
    let size = usize::try_from(size).map_err(|_| invalid("a negative vector size"))?;
    d.approach_position_owners
        .resize(size, crate::object::INVALID_ID);
    for id in &mut d.approach_position_owners {
        xfer.xfer_object_id(id)?;
    }
    let mut size = d.approach_position_reached.len() as i32;
    xfer.xfer_int(&mut size)?;
    let size = usize::try_from(size).map_err(|_| invalid("a negative vector size"))?;
    d.approach_position_reached.resize(size, false);
    for reached in &mut d.approach_position_reached {
        xfer.xfer_bool(reached)?;
    }
    xfer.xfer_object_id(&mut d.active_docker)?;
    xfer.xfer_bool(&mut d.docker_inside)?;
    xfer.xfer_bool(&mut d.dock_crippled)?;
    xfer.xfer_bool(&mut d.dock_open)
}

/// The dock the constructor makes, for a dock class the port does not
/// model.
fn constructed_dock(args: &ModuleXferArgs<'_, '_>) -> io::Result<crate::dock::Dock> {
    match data(args)? {
        ModuleData::RailedTransportDockUpdate(d) => Ok(crate::dock::Dock::new(&d.dock, false, 0)),
        _ => Err(invalid("a dock without dock data")),
    }
}

/// `SupplyCenterDockUpdate::xfer` version 1
/// (`DockUpdate/SupplyCenterDockUpdate.cpp:199`).
fn supply_center_dock(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    dock_update(xfer, args)
}

/// `SupplyWarehouseDockUpdate::xfer` version 1
/// (`DockUpdate/SupplyWarehouseDockUpdate.cpp:202`): `m_boxesStored`.
fn supply_warehouse_dock(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    dock_update(xfer, args)?;
    let d = state!(args, ModuleState::Dock(d) => d, "SupplyWarehouseDockUpdate");
    xfer.xfer_int(&mut d.boxes_stored)
}

/// `RepairDockUpdate::xfer` version 1 (`DockUpdate/RepairDockUpdate.cpp:172`):
/// `m_lastRepair` and `m_healthToAddPerFrame`.
fn repair_dock(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    dock_update(xfer, args)?;
    let d = state!(args, ModuleState::Dock(d) => d, "RepairDockUpdate");
    xfer.xfer_object_id(&mut d.last_repair)?;
    xfer.xfer_real(&mut d.health_to_add_per_frame)
}

/// `m_numberApproachPositionBones`, which retail does not save.
fn dock_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let d = state!(args, ModuleState::Dock(d) => d, "DockUpdate");
    xfer.xfer_int(&mut d.number_approach_position_bones)
}

/// `RailedTransportDockUpdate::xfer` version 1
/// (`DockUpdate/RailedTransportDockUpdate.cpp:538`). The port does not
/// model the dock: the constructor's values (`UNLOAD_ALL` is -1).
fn railed_transport_dock(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    dock_update(xfer, args)?;
    unkept_u32(xfer, crate::object::INVALID_ID)?;
    unkept_real(xfer, 0.0)?;
    unkept_u32(xfer, crate::object::INVALID_ID)?;
    unkept_real(xfer, 0.0)?;
    unkept_i32(xfer, -1)
}
