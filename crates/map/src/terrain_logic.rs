// Based on EA's TerrainLogic.cpp and .h, W3DTerrainLogic.cpp,
// BaseHeightMap.cpp and .h and W3DTerrainVisual.cpp; see reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TerrainLogic` as `W3DTerrainLogic` loads a map: the extent, boundaries
//! and height range from the logic pass, the waypoints and their links,
//! and the ground heights that `newMap` gives the waypoints.
use crate::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use crate::logical::LogicalMap;
use crate::map_object::{MapObject, MAP_XY_FACTOR};
use iron_dunes_core::dict::DictValue;
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_floor};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::chunk::{ChunkInfo, ChunkInput};
use std::io;

/// `K_MAX_HEIGHT`, `getMaxHeightValue`.
pub const K_MAX_HEIGHT: i32 = 255;

/// `getHeightMapHeight` (without the normal): the height of the triangle
/// under (x, y) on the terrain visual's heights, which are the client
/// pass's. Points within a cell of the edge (allowing for the border) take
/// the clamped sample's height instead. `None` is no terrain loaded yet,
/// which is 0.
pub fn ground_height(map: Option<&WorldHeightMap>, x: f32, y: f32) -> f32 {
    let Some(map) = map else {
        return 0.0;
    };
    let inv = 1.0 / MAP_XY_FACTOR;
    let (xdiv, ydiv) = (x * inv, y * inv);
    let (ixf, iyf) = (fast_float_floor(xdiv), fast_float_floor(ydiv));
    let (fx, fy) = (xdiv - ixf, ydiv - iyf);
    let ix = fast_float2long_round(ixf).wrapping_add(map.border_size);
    let iy = fast_float2long_round(iyf).wrapping_add(map.border_size);
    let x_extent = map.width;
    // A sample outside the data, which the original reads out of bounds,
    // is 0 here.
    let sample = |x: i32, y: i32| f32::from(map.get_height(x, y));
    if ix > x_extent - 3 || iy > map.height - 3 || iy < 1 || ix < 1 {
        // `getClipHeight`.
        let x = ix.clamp(0, (x_extent - 1).max(0));
        let y = iy.clamp(0, (map.height - 1).max(0));
        return sample(x, y) * MAP_HEIGHT_SCALE;
    }
    let p0 = sample(ix, iy);
    let p2 = sample(ix + 1, iy + 1);
    if fy > fx {
        let p3 = sample(ix, iy + 1);
        (p3 + (1.0 - fy) * (p0 - p3) + fx * (p2 - p3)) * MAP_HEIGHT_SCALE
    } else {
        let p1 = sample(ix + 1, iy);
        (p1 + fy * (p2 - p1) + (1.0 - fx) * (p0 - p1)) * MAP_HEIGHT_SCALE
    }
}

/// `Waypoint`.
#[derive(Debug, Clone, PartialEq)]
pub struct Waypoint {
    /// `WaypointID`, unsigned.
    pub id: u32,
    pub name: Vec<u8>,
    pub location: [f32; 3],
    pub path_labels: [Vec<u8>; 3],
    pub bi_directional: bool,
    /// Indexes into [`TerrainLogic::waypoints`], at most [`MAX_LINKS`].
    pub links: Vec<usize>,
}

/// `Waypoint::MAX_LINKS`: further links are dropped.
pub const MAX_LINKS: usize = 8;

/// `TerrainLogic` after `loadMap` (and `newMap`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TerrainLogic {
    /// `m_mapDX` and `m_mapDY`: the logic pass's width and height.
    pub map_dx: i32,
    pub map_dy: i32,
    pub boundaries: Vec<(i32, i32)>,
    pub active_boundary: i32,
    pub map_min_z: f32,
    pub map_max_z: f32,
    /// The waypoint list from its head: each waypoint is put first, so the
    /// last waypoint object leads.
    pub waypoints: Vec<Waypoint>,
    /// Whether `newMap` found the `WaveGuide1` waypoint, which turns the
    /// water grid on.
    pub water_grid_enabled: bool,
}

fn ascii(object: &MapObject, name_keys: &mut NameKeyGenerator, name: &[u8]) -> Vec<u8> {
    match object.properties.get(name_keys.name_to_key(name)) {
        Some(DictValue::AsciiString(value)) => value.clone(),
        _ => Vec::new(),
    }
}

impl TerrainLogic {
    /// `W3DTerrainLogic::loadMap` after the logic pass: the extent,
    /// boundaries (the first active) and height range, then
    /// `TerrainLogic::loadMap`'s waypoints and the `WaypointsList` pass
    /// over `data`. The waypoints are snapped to `terrain`, the terrain
    /// visual's heights at that moment: the previous map's, or none for the
    /// first map, since this map's load later; `newMap` snaps them again.
    /// As in the original, a waypoint pass that throws keeps the links made
    /// so far, and one that fails to parse fails the load.
    pub fn load_map(
        logical: &mut LogicalMap,
        data: &[u8],
        terrain: Option<&WorldHeightMap>,
    ) -> io::Result<Self> {
        let height_map = &logical.height_map;
        let mut logic = Self {
            map_dx: height_map.width,
            map_dy: height_map.height,
            boundaries: height_map.boundaries.clone(),
            ..Self::default()
        };
        let (mut min_height, mut max_height) = (K_MAX_HEIGHT, 0);
        for j in 0..logic.map_dy {
            for i in 0..logic.map_dx {
                let height = i32::from(height_map.get_height(i, j));
                min_height = min_height.min(height);
                max_height = max_height.max(height);
            }
        }
        logic.map_min_z = min_height as f32 * MAP_HEIGHT_SCALE;
        logic.map_max_z = max_height as f32 * MAP_HEIGHT_SCALE;
        for object in logical.objects.iter().filter(|o| o.is_waypoint()) {
            logic.add_waypoint(object, &mut logical.name_keys, terrain);
        }
        if let Ok(mut file) = ChunkInput::new(data) {
            if file.is_valid_file_type() {
                file.register_parser(b"WaypointsList", b"", parse_waypoint_data_chunk);
                match file.parse(&mut logic) {
                    Ok(true) | Err(_) => {}
                    Ok(false) => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "unable to read waypoint info",
                        ))
                    }
                }
            }
        }
        Ok(logic)
    }

    /// `addWaypoint`: the path labels and bidirectional flag are looked up
    /// (keying their static keys in that order), then the name and id.
    fn add_waypoint(
        &mut self,
        object: &MapObject,
        name_keys: &mut NameKeyGenerator,
        terrain: Option<&WorldHeightMap>,
    ) {
        let [x, y, _] = object.location;
        let location = [x, y, ground_height(terrain, x, y)];
        let path_labels = [
            ascii(object, name_keys, b"waypointPathLabel1"),
            ascii(object, name_keys, b"waypointPathLabel2"),
            ascii(object, name_keys, b"waypointPathLabel3"),
        ];
        let bi_directional = object
            .properties
            .get(name_keys.name_to_key(b"waypointPathBiDirectional"))
            == Some(&DictValue::Bool(true));
        let name = ascii(object, name_keys, b"waypointName");
        let id = match object.properties.get(name_keys.name_to_key(b"waypointID")) {
            Some(DictValue::Int(id)) => *id as u32,
            _ => 0,
        };
        let waypoint = Waypoint {
            id,
            name,
            location,
            path_labels,
            bi_directional,
            links: Vec::new(),
        };
        // Put first: shift the existing links' indexes.
        for other in &mut self.waypoints {
            for link in &mut other.links {
                *link += 1;
            }
        }
        self.waypoints.insert(0, waypoint);
    }

    /// `addWaypointLink`: the last waypoint in the list with each id is
    /// used. Distinct waypoints not yet linked are linked, and, when the
    /// first is bidirectional, linked back unless already linked back.
    pub fn add_waypoint_link(&mut self, id1: i32, id2: i32) {
        let find = |id: i32| self.waypoints.iter().rposition(|w| w.id == id as u32);
        let (Some(first), Some(second)) = (find(id1), find(id2)) else {
            return;
        };
        if first == second || self.waypoints[first].links.contains(&second) {
            return;
        }
        add_link(&mut self.waypoints[first], second);
        if self.waypoints[first].bi_directional && !self.waypoints[second].links.contains(&first) {
            add_link(&mut self.waypoints[second], first);
        }
    }

    /// `newMap`'s waypoint work: each waypoint is snapped to the new map's
    /// ground, and the water grid follows whether `WaveGuide1` exists. (The
    /// W3D version first loads the roads and bridges.)
    pub fn new_map(&mut self, terrain: &WorldHeightMap) {
        for waypoint in &mut self.waypoints {
            let [x, y, _] = waypoint.location;
            waypoint.location[2] = ground_height(Some(terrain), x, y);
        }
        self.water_grid_enabled = self.waypoint_by_name(b"WaveGuide1").is_some();
    }

    /// `getWaypointByName`: the first in the list, case-sensitive.
    pub fn waypoint_by_name(&self, name: &[u8]) -> Option<usize> {
        self.waypoints.iter().position(|w| w.name == name)
    }

    /// `getWaypointByID`: the first in the list.
    pub fn waypoint_by_id(&self, id: u32) -> Option<usize> {
        self.waypoints.iter().position(|w| w.id == id)
    }

    /// `getClosestWaypointOnPath`: among waypoints with the label
    /// (case-insensitive), the first strictly closest in the plane. None
    /// for an empty label.
    pub fn closest_waypoint_on_path(&self, pos: [f32; 3], label: &[u8]) -> Option<usize> {
        if label.is_empty() {
            return None;
        }
        let mut closest: Option<(usize, f32)> = None;
        for (i, way) in self.waypoints.iter().enumerate() {
            if !way
                .path_labels
                .iter()
                .any(|l| label.eq_ignore_ascii_case(l))
            {
                continue;
            }
            let [x, y, _] = way.location;
            let dist = (x - pos[0]) * (x - pos[0]) + (y - pos[1]) * (y - pos[1]);
            if closest.is_none_or(|(_, best)| dist < best) {
                closest = Some((i, dist));
            }
        }
        closest.map(|(i, _)| i)
    }

    /// `isPurposeOfPath`: whether the waypoint has the label
    /// (case-sensitive); false for an empty label.
    pub fn is_purpose_of_path(&self, waypoint: usize, label: &[u8]) -> bool {
        !label.is_empty()
            && self.waypoints[waypoint]
                .path_labels
                .iter()
                .any(|l| l == label)
    }
}

/// `Waypoint::addLink`.
fn add_link(waypoint: &mut Waypoint, link: usize) {
    if waypoint.links.len() < MAX_LINKS {
        waypoint.links.push(link);
    }
}

/// `parseWaypointData`: id pairs, linked as they are read.
fn parse_waypoint_data_chunk(
    file: &mut ChunkInput<'_, TerrainLogic>,
    _: &ChunkInfo,
    logic: &mut TerrainLogic,
) -> io::Result<bool> {
    let count = file.read_int()?;
    for _ in 0..count.max(0) {
        let waypoint1 = file.read_int()?;
        let waypoint2 = file.read_int()?;
        logic.add_waypoint_link(waypoint1, waypoint2);
    }
    Ok(true)
}
