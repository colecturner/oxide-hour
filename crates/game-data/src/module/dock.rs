// Based on EA's DockUpdate.cpp and .h, RepairDockUpdate.cpp and .h,
// RailedTransportDockUpdate.cpp and .h, SupplyCenterDockUpdate.cpp and .h
// and SupplyWarehouseDockUpdate.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Dock module data: where units come to repair, unload or pick up
//! supplies.
use super::ModuleRefs;
use crate::fields::{parse_duration_real, parse_duration_unsigned_int};
use oxide_hour_formats::ini::{Ini, IniResult};

/// `DockUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct DockUpdateModuleData {
    /// A count of approach positions, or `DYNAMIC_APPROACH_VECTOR_FLAG`.
    pub number_approach_positions: i32,
    pub is_allow_passthrough: bool,
}

impl Default for DockUpdateModuleData {
    fn default() -> Self {
        Self {
            number_approach_positions: 0,
            is_allow_passthrough: true,
        }
    }
}

/// `DockUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn dock_field(
    ini: &mut Ini<'_>,
    data: &mut DockUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"NumberApproachPositions" => data.number_approach_positions = ini.parse_int()?,
        b"AllowsPassthrough" => data.is_allow_passthrough = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

data_class! {
    /// `RepairDockUpdateModuleData`.
    RepairDockUpdateModuleData, repair_dock_field: dock: DockUpdateModuleData = dock_field {
        /// Frames; one, an instant heal, by default.
        frames_for_full_heal: f32 = 1.0,
    }
    |ini, data, _refs| {
        b"TimeForFullHeal" => data.frames_for_full_heal = parse_duration_real(ini)?,
    }
}

data_class! {
    /// `RailedTransportDockUpdateModuleData`.
    RailedTransportDockUpdateModuleData, railed_transport_dock_field: dock: DockUpdateModuleData = dock_field {
        /// Frames.
        pull_inside_duration: u32 = 0,
        push_outside_duration: u32 = 0,
        tolerance_distance: f32 = 50.0,
    }
    |ini, data, _refs| {
        b"PullInsideDuration" => data.pull_inside_duration = parse_duration_unsigned_int(ini)?,
        b"PushOutsideDuration" => data.push_outside_duration = parse_duration_unsigned_int(ini)?,
        b"ToleranceDistance" => data.tolerance_distance = ini.parse_real()?,
    }
}

data_class! {
    /// `SupplyCenterDockUpdateModuleData`.
    SupplyCenterDockUpdateModuleData, supply_center_dock_field: dock: DockUpdateModuleData = dock_field {
        /// Frames.
        grant_temporary_stealth_frames: u32 = 0,
    }
    |ini, data, _refs| {
        b"GrantTemporaryStealth" => {
            data.grant_temporary_stealth_frames = parse_duration_unsigned_int(ini)?
        },
    }
}

data_class! {
    /// `SupplyWarehouseDockUpdateModuleData`.
    SupplyWarehouseDockUpdateModuleData, supply_warehouse_dock_field: dock: DockUpdateModuleData = dock_field {
        starting_boxes: i32 = 1,
        delete_when_empty: bool = false,
    }
    |ini, data, _refs| {
        b"StartingBoxes" => data.starting_boxes = ini.parse_int()?,
        b"DeleteWhenEmpty" => data.delete_when_empty = ini.parse_bool()?,
    }
}
