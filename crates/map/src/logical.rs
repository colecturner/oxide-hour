// Based on EA's WorldHeightMap.cpp and TerrainLogic.cpp; see
// reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The logic pass over a map (`WorldHeightMap` with `logicalDataOnly`)
//! and `TerrainLogic`'s waypoint pass.
//!
//! The logic pass also reads `SidesList`, which is not ported yet, so no
//! loader is offered: the handlers here are registered by the caller.
use crate::height_map::{parse_world_info, WorldHeightMap, WorldInfo};
use crate::map_object::{parse_object, MapObject};
use crate::polygon_trigger::{parse_polygon_triggers, PolygonTriggers};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::chunk::{ChunkInfo, ChunkInput};
use std::io;

/// What the logic pass reads, with the name keys it allocates (move the
/// game's generator in, and back out once done).
pub struct LogicalMap {
    pub name_keys: NameKeyGenerator,
    /// The size and heights (`ParseSizeOnly`).
    pub height_map: WorldHeightMap,
    pub world_info: Option<WorldInfo>,
    /// `MapObject::TheMapObjectListPtr`, in file order.
    pub objects: Vec<MapObject>,
    pub polygon_triggers: PolygonTriggers,
    /// `GlobalData`'s water extent, for version 1 triggers (default 0).
    pub water_extent: (f32, f32),
}

impl LogicalMap {
    pub fn new(name_keys: NameKeyGenerator) -> Self {
        Self {
            name_keys,
            height_map: WorldHeightMap::default(),
            world_info: None,
            objects: Vec::new(),
            polygon_triggers: PolygonTriggers::default(),
            water_extent: (0.0, 0.0),
        }
    }
}

/// The `HeightMapData` handler (`ParseSizeOnlyInChunk`).
pub fn parse_size_only_chunk(
    file: &mut ChunkInput<'_, LogicalMap>,
    info: &ChunkInfo,
    map: &mut LogicalMap,
) -> io::Result<bool> {
    map.height_map
        .parse_height_map_data(file, info.version, true)?;
    Ok(true)
}

/// The `WorldInfo` handler (`ParseWorldDictDataChunk`).
pub fn parse_world_dict_chunk(
    file: &mut ChunkInput<'_, LogicalMap>,
    _: &ChunkInfo,
    map: &mut LogicalMap,
) -> io::Result<bool> {
    map.world_info = Some(parse_world_info(file, &mut map.name_keys)?);
    Ok(true)
}

/// The `ObjectsList` handler (`ParseObjectsDataChunk`): registers the
/// `Object` handler within it and parses its chunks, appending each object
/// to those read so far.
pub fn parse_objects_chunk(
    file: &mut ChunkInput<'_, LogicalMap>,
    info: &ChunkInfo,
    map: &mut LogicalMap,
) -> io::Result<bool> {
    file.register_parser(b"Object", &info.label, parse_object_chunk);
    file.parse(map)
}

fn parse_object_chunk(
    file: &mut ChunkInput<'_, LogicalMap>,
    info: &ChunkInfo,
    map: &mut LogicalMap,
) -> io::Result<bool> {
    if let Some(object) = parse_object(file, info, &mut map.name_keys)? {
        map.objects.push(object);
    }
    Ok(true)
}

/// The `PolygonTriggers` handler, which replaces the triggers.
pub fn parse_polygon_triggers_chunk(
    file: &mut ChunkInput<'_, LogicalMap>,
    info: &ChunkInfo,
    map: &mut LogicalMap,
) -> io::Result<bool> {
    map.polygon_triggers = parse_polygon_triggers(file, info.version, map.water_extent)?;
    Ok(true)
}

/// `TerrainLogic::parseWaypointData`: the links between waypoint ids, in
/// file order, which `addWaypointLink` then resolves against the waypoint
/// objects. The handler for a `WaypointsList` pass.
pub fn parse_waypoints_chunk(
    file: &mut ChunkInput<'_, Vec<(i32, i32)>>,
    _: &ChunkInfo,
    links: &mut Vec<(i32, i32)>,
) -> io::Result<bool> {
    let count = file.read_int()?;
    for _ in 0..count.max(0) {
        let waypoint1 = file.read_int()?;
        links.push((waypoint1, file.read_int()?));
    }
    Ok(true)
}
