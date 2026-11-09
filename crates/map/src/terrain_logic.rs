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
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_floor, inv_sqrt};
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
    ground_height_sampled(map, x, y, |x, y| map.get_height(x, y))
}

/// [`ground_height`], with the raw heights read through `height`.
pub fn ground_height_sampled(
    map: &WorldHeightMap,
    x: f32,
    y: f32,
    height: impl Fn(i32, i32) -> u8,
) -> f32 {
    let inv = 1.0 / MAP_XY_FACTOR;
    let (xdiv, ydiv) = (x * inv, y * inv);
    let (ixf, iyf) = (fast_float_floor(xdiv), fast_float_floor(ydiv));
    let (fx, fy) = (xdiv - ixf, ydiv - iyf);
    let ix = fast_float2long_round(ixf).wrapping_add(map.border_size);
    let iy = fast_float2long_round(iyf).wrapping_add(map.border_size);
    let x_extent = map.width;
    // A sample outside the data, which the original reads out of bounds,
    // is 0 here.
    let sample = |x: i32, y: i32| f32::from(height(x, y));
    if ix > x_extent - 3 || iy > map.height - 3 || iy < 1 || ix < 1 {
        // `getClipHeight`.
        let x = ix.clamp(0, (x_extent - 1).max(0));
        let y = iy.clamp(0, (map.height - 1).max(0));
        return sample(x, y) * MAP_HEIGHT_SCALE;
    }
    let p0 = sample(ix, iy);
    let p2 = sample(ix + 1, iy + 1);
    // The retail build's x87 compiler adds the two weighted triangle
    // corrections before the base sample: `(A + B) + base`, not the
    // C++ source order's `(base + A) + B`.  The Kana/floodedplains
    // frame-100 CRC for TreePalm1 object 755 (55CF6743 vs 55CF6742)
    // is the one-ULP difference between these two orders.
    if fy > fx {
        let p3 = sample(ix, iy + 1);
        ((1.0 - fy) * (p0 - p3) + fx * (p2 - p3) + p3) * MAP_HEIGHT_SCALE
    } else {
        let p1 = sample(ix + 1, iy);
        (fy * (p2 - p1) + (1.0 - fx) * (p0 - p1) + p1) * MAP_HEIGHT_SCALE
    }
}

/// The normal `BaseHeightMapRenderObjClass::getHeightMapHeight` reports:
/// up off the height map or without one, else the slopes around the
/// point's cell, smoothed across it, crossed and normalized
/// (`Vector3::Normalized_Cross_Product`, with `WWMath::Inv_Sqrt`).
pub fn ground_normal(map: Option<&WorldHeightMap>, x: f32, y: f32) -> [f32; 3] {
    let Some(map) = map else {
        return [0.0, 0.0, 1.0];
    };
    ground_normal_sampled(map, x, y, |x, y| map.get_height(x, y))
}

/// `ground_normal` over a height source, as `ground_height_sampled` overlays
/// a flattened or cratered map. The sample offsets and arithmetic are the
/// same as the original's.
pub fn ground_normal_sampled(
    map: &WorldHeightMap,
    x: f32,
    y: f32,
    height: impl Fn(i32, i32) -> u8,
) -> [f32; 3] {
    const UP: [f32; 3] = [0.0, 0.0, 1.0];
    let inv = 1.0 / MAP_XY_FACTOR;
    let (xdiv, ydiv) = (x * inv, y * inv);
    let (ixf, iyf) = (fast_float_floor(xdiv), fast_float_floor(ydiv));
    let (fx, fy) = (xdiv - ixf, ydiv - iyf);
    let ix = fast_float2long_round(ixf).wrapping_add(map.border_size);
    let iy = fast_float2long_round(iyf).wrapping_add(map.border_size);
    if ix > map.width - 3 || iy > map.height - 3 || iy < 1 || ix < 1 {
        return UP;
    }
    let d = |dx: i32, dy: i32| f32::from(height(ix + dx, iy + dy));
    let (d0, d1, d2, d3) = (d(0, 0), d(1, 0), d(1, 1), d(0, 1));
    let (d4, d5, d6, d7) = (d(0, -1), d(1, -1), d(2, 0), d(2, 1));
    let (d8, d9, d11) = (d(1, 2), d(0, 2), d(-1, 0));
    // The original's own pairs, one of them a repeat.
    let (x0, x1, x2, x3) = (d1 - d11, d6 - d0, d7 - d3, d6 - d0);
    let (y0, y1, y2, y3) = (d3 - d4, d2 - d5, d8 - d1, d9 - d0);
    let across = |a: f32, b: f32| a * (1.0 - fx) + fx * b;
    let up = |left: f32, right: f32| {
        (f64::from(left) * (1.0 - f64::from(fy)) + f64::from(fy * right)) as f32
    };
    let delta_x = up(across(x0, x3), across(x1, x2));
    let delta_y = up(across(y0, y3), across(y1, y2));
    let run = 2.0 * MAP_XY_FACTOR / MAP_HEIGHT_SCALE;
    // `l2r` is `(run, 0, delta_x)` and `n2f` is `(0, run, delta_y)`, so
    // their cross product's x and y are `-run * delta`. The MSVC build
    // folds the literal zero terms this way; keeping the generic
    // `0 * delta - delta * run` form would lose the negative zero the
    // retail flat-terrain normal has.
    let cross = [-run * delta_x, -run * delta_y, run * run];
    let length2 = cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2];
    let oolen = inv_sqrt(length2);
    cross.map(|c| c * oolen)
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
