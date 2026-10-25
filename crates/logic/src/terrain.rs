// Based on EA's TerrainLogic.cpp, BaseHeightMap.cpp and
// W3DBridgeBuffer.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The terrain queries objects make while a new game is set up: the
//! ground height, water areas and cliff cells, and the bridges the
//! terrain makes from the map's bridge points, which only guard the
//! layer queries that are not ported yet.
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_floor};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::map_object::{
    MapObject, FLAG_BRIDGE_POINT1, FLAG_BRIDGE_POINT2, MAP_XY_FACTOR,
};
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::terrain_logic;
use std::io;

/// The loaded map's terrain.
#[derive(Debug, Clone)]
pub struct Terrain<'a> {
    pub height_map: &'a WorldHeightMap,
    /// The map's polygon triggers, of which the water areas count.
    pub polygon_triggers: &'a [PolygonTrigger],
    /// `TerrainLogic::newMap`'s water grid, from the `WaveGuide1`
    /// waypoint.
    pub water_grid_enabled: bool,
    /// The ends of the bridges the terrain makes: each map object with
    /// the first bridge point flag and the next, if it has the second.
    pub bridges: Vec<[[f32; 2]; 2]>,
}

impl<'a> Terrain<'a> {
    pub fn new(
        height_map: &'a WorldHeightMap,
        polygon_triggers: &'a [PolygonTrigger],
        water_grid_enabled: bool,
        map_objects: &[MapObject],
    ) -> Self {
        let mut bridges = Vec::new();
        let mut i = 0;
        while i + 1 < map_objects.len() {
            let (a, b) = (&map_objects[i], &map_objects[i + 1]);
            if a.flags & FLAG_BRIDGE_POINT1 != 0 && b.flags & FLAG_BRIDGE_POINT2 != 0 {
                bridges.push([
                    [a.location[0], a.location[1]],
                    [b.location[0], b.location[1]],
                ]);
                i += 1;
            }
            i += 1;
        }
        Self {
            height_map,
            polygon_triggers,
            water_grid_enabled,
            bridges,
        }
    }

    /// `getGroundHeight`.
    pub fn ground_height(&self, x: f32, y: f32) -> f32 {
        terrain_logic::ground_height(Some(self.height_map), x, y)
    }

    /// `isUnderwater`: the highest water area holding the point (rounded
    /// to whole units), whose first point's z is the water's, is above the
    /// ground there. A water area below 0 never counts. The water grid's
    /// height comes from the client's water mesh, which is not ported.
    pub fn is_underwater(&self, x: f32, y: f32) -> io::Result<bool> {
        Ok(self
            .water_height(x, y)?
            .is_some_and(|z| self.ground_height(x, y) < z))
    }

    /// `Locomotor::getSurfaceHtAtPt`: the water's height where the point
    /// is underwater, the ground's elsewhere.
    pub fn surface_height(&self, x: f32, y: f32) -> io::Result<f32> {
        let ground = self.ground_height(x, y);
        Ok(match self.water_height(x, y)? {
            Some(z) if ground < z => z,
            _ => ground,
        })
    }

    /// The height of the water area `getWaterHandle` finds for the point,
    /// if any.
    pub(crate) fn water_height(&self, x: f32, y: f32) -> io::Result<Option<f32>> {
        if self.water_grid_enabled {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the water grid's height is not ported",
            ));
        }
        let point = [x + 0.5, y + 0.5].map(|v| fast_float2long_round(fast_float_floor(v)));
        let mut water_z = None;
        for trigger in self.polygon_triggers {
            if !trigger.is_water_area || !trigger.point_in_trigger(point) {
                continue;
            }
            let z = trigger.points[0][2] as f32;
            if z >= water_z.unwrap_or(0.0) {
                water_z = Some(z);
            }
        }
        Ok(water_z)
    }

    /// `isCliffCell`: the cliff flag of the cell holding the point, the
    /// cell clamped to the map's.
    pub fn is_cliff_cell(&self, x: f32, y: f32) -> bool {
        let map = self.height_map;
        let cell = |v: f32, extent: i32| {
            let i = ((v / MAP_XY_FACTOR) as i32).wrapping_add(map.border_size);
            let i = i.max(0);
            if i >= extent - 1 {
                extent - 2
            } else {
                i
            }
        };
        map.get_cliff_state(cell(x, map.width), cell(y, map.height))
    }

    /// Whether a point is within `distance` (in the 2D) of the line
    /// between a bridge's ends. The bridges' extents come from their
    /// models, which are not loaded.
    pub fn near_bridge(&self, x: f32, y: f32, distance: f32) -> bool {
        self.bridges.iter().any(|&[[ax, ay], [bx, by]]| {
            let (dx, dy) = (bx - ax, by - ay);
            let len_sqr = dx * dx + dy * dy;
            let t = if len_sqr > 0.0 {
                (((x - ax) * dx + (y - ay) * dy) / len_sqr).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (px, py) = (ax + t * dx - x, ay + t * dy - y);
            px * px + py * py < distance * distance
        })
    }
}

/// `getGroundHeight`, 0 without terrain.
pub(crate) fn ground_height(terrain: Option<&Terrain<'_>>, x: f32, y: f32) -> f32 {
    terrain.map_or(0.0, |t| t.ground_height(x, y))
}
