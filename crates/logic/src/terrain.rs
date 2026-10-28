// Based on EA's TerrainLogic.cpp, BaseHeightMap.cpp, W3DBridgeBuffer.cpp
// and vector3.h; see reference/logic.json and reference/w3d.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The terrain queries objects make while a new game is set up: the
//! ground height, water areas and cliff cells, and the bridges the
//! terrain makes from the map's bridge points and their models.
use crate::art::ArtLibrary;
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_floor, inv_sqrt};
use iron_dunes_data::roads::TerrainRoads;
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
    /// The bridges the client's bridge buffer loads, in map order (see
    /// [`Terrain::load_bridges`]).
    pub bridges: Vec<TerrainBridge>,
}

/// `BridgeInfo`: where a bridge lies, its ends and its corners.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BridgeInfo {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub bridge_width: f32,
    pub from_left: [f32; 3],
    pub from_right: [f32; 3],
    pub to_left: [f32; 3],
    pub to_right: [f32; 3],
}

/// A bridge the terrain makes from a pair of the map's bridge points.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainBridge {
    /// The first point's map object, whose name is the bridge's template
    /// and whose properties its object takes.
    pub map_object: usize,
    pub info: BridgeInfo,
}

/// A bridge of the terrain logic (`Bridge`), made for each bridge the
/// terrain loads.
#[derive(Debug, Clone, PartialEq)]
pub struct Bridge {
    /// The bridge template's name (`m_templateName`).
    pub template: Vec<u8>,
    pub info: BridgeInfo,
    /// `m_bounds`: the corners' lowest and highest x and y.
    pub bounds: [[f32; 2]; 2],
    /// `bridgeObjectID`: the object standing for the bridge in the damage
    /// system, if made.
    pub object: Option<crate::object::ObjectId>,
    /// `curDamageState`.
    pub cur_damage_state: u8,
    /// The pathfinding layer `Pathfinder::addBridge` gave it.
    pub layer: u8,
}

impl Bridge {
    /// The constructor's bounds of a bridge's corners.
    pub fn new(template: Vec<u8>, info: BridgeInfo) -> Self {
        let mut bounds = [[info.from_left[0], info.from_left[1]]; 2];
        for corner in [info.from_right, info.to_left, info.to_right] {
            for i in 0..2 {
                if bounds[0][i] > corner[i] {
                    bounds[0][i] = corner[i];
                }
                if bounds[1][i] < corner[i] {
                    bounds[1][i] = corner[i];
                }
            }
        }
        Self {
            template,
            info,
            bounds,
            object: None,
            cur_damage_state: crate::body::BODY_PRISTINE,
            layer: crate::object::LAYER_GROUND,
        }
    }
}

/// `MAX_BRIDGES`, the bridge buffer's size.
const MAX_BRIDGES: usize = 200;

/// `BRIDGE_FLOAT_AMT`, how far a bridge's ends float above the ground.
const BRIDGE_FLOAT_AMT: f32 = 0.25;

impl<'a> Terrain<'a> {
    pub fn new(
        height_map: &'a WorldHeightMap,
        polygon_triggers: &'a [PolygonTrigger],
        water_grid_enabled: bool,
    ) -> Self {
        Self {
            height_map,
            polygon_triggers,
            water_grid_enabled,
            bridges: Vec::new(),
        }
    }

    /// `W3DBridgeBuffer::loadBridges` for a new game: each map object
    /// with the first bridge point flag and the next, if it has the
    /// second (a first point that is last ends the search), floated
    /// above the ground, make a bridge (`addBridge`) if the bridge's
    /// template and its model load (`W3DBridge::load`), up to
    /// `MAX_BRIDGES`. The corners lie off the ends along the left
    /// normal, by the model's lowest and highest y at the template's
    /// scale (`getBridgeInfo`).
    pub fn load_bridges(
        &mut self,
        map_objects: &[MapObject],
        roads: &TerrainRoads,
        art: &mut ArtLibrary,
    ) -> io::Result<()> {
        self.bridges.clear();
        let mut i = 0;
        while i < map_objects.len() {
            let first = &map_objects[i];
            if first.flags & FLAG_BRIDGE_POINT1 == 0 {
                i += 1;
                continue;
            }
            let Some(second) = map_objects.get(i + 1) else {
                break;
            };
            if second.flags & FLAG_BRIDGE_POINT2 == 0 {
                i += 1;
                continue;
            }
            let end = |o: &MapObject| {
                let [x, y, _] = o.location;
                [x, y, self.ground_height(x, y) + BRIDGE_FLOAT_AMT]
            };
            let (from, to) = (end(first), end(second));
            if self.bridges.len() < MAX_BRIDGES {
                if let Some(info) = bridge_info(&first.name, from, to, roads, art)? {
                    self.bridges.push(TerrainBridge {
                        map_object: i,
                        info,
                    });
                }
            }
            i += 2;
        }
        Ok(())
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
    /// between a bridge's ends.
    pub fn near_bridge(&self, x: f32, y: f32, distance: f32) -> bool {
        self.bridges.iter().any(|b| {
            let ([ax, ay, _], [bx, by, _]) = (b.info.from, b.info.to);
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

/// `W3DBridge::load` of a pristine bridge and `getBridgeInfo`: `None`
/// without the template or the model.
fn bridge_info(
    template: &[u8],
    from: [f32; 3],
    to: [f32; 3],
    roads: &TerrainRoads,
    art: &mut ArtLibrary,
) -> io::Result<Option<BridgeInfo>> {
    let Some(bridge) = roads.find_bridge(template) else {
        return Ok(None);
    };
    let Some([min_y, max_y]) = art.bridge_width(&bridge.bridge_model_name)? else {
        return Ok(None);
    };
    let scale = bridge.bridge_scale;
    // The left normal of the bridge's direction, normalized.
    let v = [to[0] - from[0], to[1] - from[1]];
    let mut normal = [-v[1], v[0], 0.0f32];
    let len2 = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
    if len2 != 0.0 {
        let oolen = inv_sqrt(len2);
        normal = normal.map(|n| n * oolen);
    }
    let off = |p: [f32; 3], y: f32| [0, 1, 2].map(|i| p[i] + normal[i] * y * scale);
    Ok(Some(BridgeInfo {
        from,
        to,
        bridge_width: (max_y - min_y) * scale,
        from_left: off(from, max_y),
        from_right: off(from, min_y),
        to_left: off(to, max_y),
        to_right: off(to, min_y),
    }))
}

/// `Coord2D::toAngle`: the angle from the x axis, by the arc cosine of
/// the normalized x, 0 for a zero vector.
pub(crate) fn to_angle(v: [f32; 2]) -> f32 {
    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if len == 0.0 {
        return 0.0;
    }
    let c = (v[0] / len).clamp(-1.0, 1.0);
    if v[1] < 0.0 {
        -c.acos()
    } else {
        c.acos()
    }
}

/// `getGroundHeight`, 0 without terrain.
pub(crate) fn ground_height(terrain: Option<&Terrain<'_>>, x: f32, y: f32) -> f32 {
    terrain.map_or(0.0, |t| t.ground_height(x, y))
}
