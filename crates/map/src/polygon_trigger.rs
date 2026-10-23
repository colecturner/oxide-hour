// Based on EA's PolygonTrigger.cpp and .h and MapReaderWriterInfo.h; see
// reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PolygonTrigger`: the named areas, water areas and rivers of the
//! `PolygonTriggers` chunk.
use crate::map_object::MAP_XY_FACTOR;
use iron_dunes_formats::chunk::ChunkInput;
use std::io;

/// `K_TRIGGERS_VERSION_1`: no water areas yet; a default one is added.
pub const K_TRIGGERS_VERSION_1: u16 = 1;
/// Adds the water area flag.
pub const K_TRIGGERS_VERSION_2: u16 = 2;
/// Adds the river flag and start.
pub const K_TRIGGERS_VERSION_3: u16 = 3;
/// Adds the layer name.
pub const K_TRIGGERS_VERSION_4: u16 = 4;

/// `PolygonTrigger`, as read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolygonTrigger {
    pub trigger_name: Vec<u8>,
    pub layer_name: Vec<u8>,
    pub trigger_id: i32,
    pub is_water_area: bool,
    pub is_river: bool,
    pub river_start: i32,
    /// `ICoord3D` points.
    pub points: Vec<[i32; 3]>,
}

/// What `ParsePolygonTriggersDataChunk` leaves: the triggers in file order
/// and `s_currentID`, the next id new triggers take.
#[derive(Debug, Clone, PartialEq)]
pub struct PolygonTriggers {
    pub triggers: Vec<PolygonTrigger>,
    pub next_id: i32,
}

impl Default for PolygonTriggers {
    /// After `deleteTriggers`.
    fn default() -> Self {
        Self {
            triggers: Vec::new(),
            next_id: 1,
        }
    }
}

/// `ParsePolygonTriggersDataChunk`: replaces the triggers. A trigger with
/// fewer than two points is read and dropped. Version 1 maps get a water
/// area around the map, sized by `GlobalData`'s water extent (whose
/// default is 0), with the largest id read; it is unnamed in release
/// builds.
pub fn parse_polygon_triggers<U>(
    file: &mut ChunkInput<'_, U>,
    version: u16,
    water_extent: (f32, f32),
) -> io::Result<PolygonTriggers> {
    let mut triggers = Vec::new();
    let mut max_trigger_id = 0;
    let count = file.read_int()?;
    for _ in 0..count.max(0) {
        let trigger_name = file.read_ascii_string()?;
        let layer_name = if version >= K_TRIGGERS_VERSION_4 {
            file.read_ascii_string()?
        } else {
            Vec::new()
        };
        let trigger_id = file.read_int()?;
        let is_water_area = version >= K_TRIGGERS_VERSION_2 && file.read_byte()? != 0;
        let (mut is_river, mut river_start) = (false, 0);
        if version >= K_TRIGGERS_VERSION_3 {
            is_river = file.read_byte()? != 0;
            river_start = file.read_int()?;
        }
        max_trigger_id = max_trigger_id.max(trigger_id);
        let num_points = file.read_int()?;
        let mut points = Vec::new();
        for _ in 0..num_points.max(0) {
            points.push([file.read_int()?, file.read_int()?, file.read_int()?]);
        }
        if num_points < 2 {
            continue;
        }
        triggers.push(PolygonTrigger {
            trigger_name,
            layer_name,
            trigger_id,
            is_water_area,
            is_river,
            river_start,
            points,
        });
    }
    if version == K_TRIGGERS_VERSION_1 {
        let low = (-30.0 * MAP_XY_FACTOR) as i32;
        let high_x = (30.0 * MAP_XY_FACTOR + water_extent.0) as i32;
        let high_y = (30.0 * MAP_XY_FACTOR + water_extent.1) as i32;
        triggers.push(PolygonTrigger {
            trigger_id: max_trigger_id,
            is_water_area: true,
            points: vec![
                [low, low, 7],
                [high_x, low, 7],
                [high_x, high_y, 7],
                [low, high_y, 7],
            ],
            ..PolygonTrigger::default()
        });
        max_trigger_id += 1;
    }
    Ok(PolygonTriggers {
        triggers,
        next_id: max_trigger_id + 1,
    })
}
