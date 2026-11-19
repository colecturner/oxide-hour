// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PathfindLayer`: a bridge's own cells, over the ground cells its
//! bounds cover, which units cross the bridge on. The cells at its ends
//! connect to the ground's, which connect back; a ground cell under a
//! bridge too low to pass beneath is impassable. The walls' layer holds
//! the cells on top of the wall pieces, which connect to no other layer.
use super::{CellType, PathfindCell, Pathfinder, INV_PATHFIND_CELL_SIZE_F, PATHFIND_CELL_SIZE_F};
use crate::body::BODY_RUBBLE;
use crate::object::{NewObjectContext, Object, ObjectList, LAYER_GROUND, LAYER_WALL};
use crate::partition::{real_to_int_ceil, real_to_int_floor};
use crate::terrain::{ground_height, Bridge, Terrain};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use std::io;

/// `MAX_WALL_PIECES`.
const MAX_WALL_PIECES: usize = 128;

/// `LAYER_INVALID`: a cell that connects to no other layer.
pub const LAYER_INVALID: u8 = 0;

/// `LAYER_LAST`, the walls' layer: the pathfinder has a layer for each
/// up to it.
pub const LAYER_LAST: usize = 15;

/// `LAYER_Z_CLOSE_ENOUGH_F`: a bridge less than this above the ground
/// blocks the ground beneath.
pub(crate) const LAYER_Z_CLOSE_ENOUGH_F: f32 = 10.0;

/// `PathfindLayer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathfindLayer {
    /// `m_bridge`: an index into the terrain logic's bridges.
    pub bridge: Option<usize>,
    /// `m_layer`.
    pub layer: u8,
    /// `m_destroyed`.
    pub destroyed: bool,
    /// `m_xOrigin` and `m_yOrigin`: the ground cell of the first cell.
    pub origin: [i32; 2],
    /// `m_width` and `m_height`.
    pub size: [i32; 2],
    /// A column of `size[1]` cells for each x.
    pub cells: Vec<PathfindCell>,
    /// `m_zone`, which every cell takes.
    pub zone: u16,
    /// `m_startCell` and `m_endCell`: the ground cells just off the
    /// bridge's ends; -1 until classified.
    pub start_cell: [i32; 2],
    pub end_cell: [i32; 2],
}

/// What the walls' layer reads of a wall piece's object.
#[derive(Debug, Clone, Copy)]
pub(super) struct WallPiece {
    position: [f32; 3],
    orientation: f32,
    geometry: GeometryInfo,
}

impl WallPiece {
    pub(super) fn new(object: &Object) -> Self {
        Self {
            position: object.position,
            orientation: object.orientation,
            geometry: object.geometry,
        }
    }

    /// `GeometryInfo::get2DBounds`: a sphere's or cylinder's square, a
    /// box's turned corners.
    fn bounds(&self) -> [[f32; 2]; 2] {
        let [x, y, _] = self.position;
        let (major, minor) = (self.geometry.major_radius, self.geometry.minor_radius);
        if GEOMETRY_NAMES[self.geometry.geometry_type] != "BOX" {
            return [[x - major, y - major], [x + major, y + major]];
        }
        let (c, s) = (
            iron_dunes_core::fast_math::x87_cos(self.orientation),
            iron_dunes_core::fast_math::x87_sin(self.orientation),
        );
        let (exc, eyc, exs, eys) = (major * c, minor * c, major * s, minor * s);
        let corners = [
            [x - exc - eys, y + eyc - exs],
            [x + exc - eys, y + eyc + exs],
            [x + exc + eys, y - eyc + exs],
            [x - exc + eys, y - eyc - exs],
        ];
        let mut bounds = [corners[0]; 2];
        for corner in &corners[1..] {
            for k in 0..2 {
                bounds[0][k] = bounds[0][k].min(corner[k]);
                bounds[1][k] = bounds[1][k].max(corner[k]);
            }
        }
        bounds
    }

    /// One piece of `PathfindLayer::isPointOnWall`: within the rectangle
    /// of its radii (a sphere's major both ways), turned with it.
    pub(super) fn holds(&self, x: f32, y: f32) -> bool {
        WallTest::new(self).holds(x, y)
    }
}

/// [`WallPiece::holds`] with its turn worked out once, for testing many
/// points: the same `Cos`/`Sin` of the same angle, so the same answers.
#[derive(Debug, Clone, Copy)]
pub(super) struct WallTest {
    position: [f32; 2],
    major: f32,
    minor: f32,
    c: f32,
    s: f32,
    /// No point further than this from the centre on either axis can be
    /// held: the rectangle's half-diagonal is at most `major + minor`.
    reach: f32,
}

impl WallTest {
    pub(super) fn new(piece: &WallPiece) -> Self {
        let major = piece.geometry.major_radius;
        let minor = if GEOMETRY_NAMES[piece.geometry.geometry_type] == "SPHERE" {
            major
        } else {
            piece.geometry.minor_radius
        };
        Self {
            position: [piece.position[0], piece.position[1]],
            major,
            minor,
            c: iron_dunes_core::fast_math::x87_cos(-piece.orientation),
            s: iron_dunes_core::fast_math::x87_sin(-piece.orientation),
            reach: major.abs() + minor.abs() + 1.0,
        }
    }

    pub(super) fn holds(&self, x: f32, y: f32) -> bool {
        let (ptx, pty) = (x - self.position[0], y - self.position[1]);
        // A shortcut only: such points fail both tests below anyway.
        if ptx.abs() > self.reach || pty.abs() > self.reach {
            return false;
        }
        let (c, s) = (self.c, self.s);
        (ptx * c - pty * s).abs() <= self.major && (ptx * s + pty * c).abs() <= self.minor
    }
}

impl Default for PathfindLayer {
    fn default() -> Self {
        Self {
            bridge: None,
            layer: LAYER_GROUND,
            destroyed: false,
            origin: [0; 2],
            size: [0; 2],
            cells: Vec::new(),
            zone: 0,
            start_cell: [-1; 2],
            end_cell: [-1; 2],
        }
    }
}

/// `TerrainLogic::getHighestLayerForDestination` with
/// `onlyHealthyBridges = true`: the layer of the wall or bridge nearest
/// below the point, skipping any bridge whose `curDamageState` is
/// `BODY_RUBBLE`, else the ground (a point under the ground is on it).
pub fn highest_healthy_layer_for_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
) -> io::Result<u8> {
    let mut best_layer = LAYER_GROUND;
    let mut best_distance = pos[2] - ground_height(ctx.terrain, pos[0], pos[1]);
    let wall_height = list.pathfinder.wall_height;
    if best_distance > wall_height / 2.0 && list.pathfinder.is_point_on_wall(pos[0], pos[1]) {
        let delta = pos[2] - wall_height;
        if delta >= 0.0 && delta.abs() < best_distance.abs() {
            best_layer = LAYER_WALL;
            best_distance = delta;
        }
    }
    // From the list's head, the newest bridge.
    for bridge in list.bridges.iter().rev() {
        if bridge.cur_damage_state == BODY_RUBBLE {
            continue;
        }
        if bridge.is_point_on_bridge(pos[0], pos[1]) {
            let delta = pos[2] - bridge.bridge_height(pos[0], pos[1])?;
            if delta >= 0.0 && delta.abs() < best_distance.abs() {
                best_layer = bridge.layer;
                best_distance = delta;
            }
        }
    }
    Ok(best_layer)
}

impl PathfindLayer {
    /// `isUnused`: no bridge, unless it is the walls' layer with cells.
    pub fn is_unused(&self) -> bool {
        if self.layer == LAYER_WALL && self.size[0] > 0 {
            return false;
        }
        self.bridge.is_none()
    }

    /// `PathfindLayer::reset`'s bridge half: the layer is free again.
    fn reset_bridge(&mut self) {
        self.bridge = None;
        self.layer = LAYER_GROUND;
        self.destroyed = false;
        self.size = [0; 2];
        self.origin = [0; 2];
        self.cells.clear();
        self.start_cell = [-1; 2];
        self.end_cell = [-1; 2];
        self.zone = 0;
    }

    /// `init` for a bridge: false if the layer has one.
    fn init(&mut self, bridge: usize, layer: u8) -> bool {
        if self.bridge.is_some() {
            return false;
        }
        self.bridge = Some(bridge);
        self.layer = layer;
        self.destroyed = false;
        true
    }

    /// `allocateCells`: the cells the bridge's bounds cover (the margin
    /// `PATHFIND_CELL_SIZE/100` is 0 in integers), a cell more each way,
    /// within the map's cells, the high edge left out.
    fn allocate_cells(&mut self, bounds: [[f32; 2]; 2], hi: [i32; 2]) {
        let [lo, top] = bounds;
        let mut origin = lo.map(|v| real_to_int_floor(v * INV_PATHFIND_CELL_SIZE_F) - 1);
        let mut max = top.map(|v| real_to_int_ceil(v * INV_PATHFIND_CELL_SIZE_F) + 1);
        self.size = [0; 2];
        for k in 0..2 {
            origin[k] = origin[k].max(0);
            max[k] = max[k].min(hi[k]);
        }
        self.origin = origin;
        if max[0] <= origin[0] || max[1] <= origin[1] {
            return;
        }
        self.size = [max[0] - origin[0], max[1] - origin[1]];
        self.cells = vec![PathfindCell::default(); (self.size[0] * self.size[1]) as usize];
    }

    /// `PathfindLayer::getCell`: whether it has a cell there, not
    /// impassable.
    pub(super) fn holds_cell(&self, x: i32, y: i32) -> bool {
        let (i, j) = (x - self.origin[0], y - self.origin[1]);
        i >= 0
            && i < self.size[0]
            && j >= 0
            && j < self.size[1]
            && self.cells[self.at(i, j)].kind != CellType::Impassable
    }

    pub(super) fn at(&self, i: i32, j: i32) -> usize {
        (i * self.size[1] + j) as usize
    }

    /// `applyZone`: every cell takes the layer's zone.
    pub(super) fn apply_zone(&mut self) {
        let zone = self.zone;
        for cell in &mut self.cells {
            cell.zone = zone & super::zone::ZONE_BITS;
        }
    }
}

impl Pathfinder {
    /// `Pathfinder::addBridge`: the first unused layer above the ground
    /// takes the bridge; the ground once none is left.
    pub fn add_bridge(&mut self, bridge: usize) -> u8 {
        for layer in LAYER_GROUND as usize + 1..=LAYER_LAST {
            if self.layers[layer].is_unused() {
                return if self.layers[layer].init(bridge, layer as u8) {
                    layer as u8
                } else {
                    LAYER_GROUND
                };
            }
        }
        LAYER_GROUND
    }

    /// `newMap`'s cells for the layers in use below the walls'.
    pub(super) fn allocate_layers(&mut self, bridges: &[Bridge]) {
        let hi = self.extent_hi;
        for layer in &mut self.layers[..LAYER_LAST] {
            if let Some(bridge) = layer.bridge.filter(|_| !layer.is_unused()) {
                layer.allocate_cells(bridges[bridge].bounds, hi);
            }
        }
    }

    /// `TerrainLogic::deleteBridge`'s pathfinder side: the deleted bridge's
    /// layer is released, and every later bridge's layer moves down with
    /// the terrain logic's Vec (the original keeps stable `Bridge*`
    /// pointers, so only the Vec index needs renumbering here).
    pub(crate) fn remove_bridge(&mut self, at: usize) {
        // The walls' slot is `LAYER_LAST` too, and `add_bridge` may use it.
        for layer in &mut self.layers[..=LAYER_LAST] {
            match layer.bridge {
                Some(bridge) if bridge == at => layer.reset_bridge(),
                Some(bridge) if bridge > at => layer.bridge = Some(bridge - 1),
                _ => {}
            }
        }
    }

    /// `Pathfinder::addWallPiece`, up to the last piece the original holds.
    pub fn add_wall_piece(&mut self, piece: crate::object::ObjectId) {
        if self.wall_pieces.len() < MAX_WALL_PIECES - 1 {
            self.wall_pieces.push(piece);
        }
    }

    /// `Pathfinder::removeWallPiece`: the last piece fills the hole the
    /// removed one leaves.
    pub fn remove_wall_piece(&mut self, piece: crate::object::ObjectId) {
        if let Some(at) = self.wall_pieces.iter().position(|&id| id == piece) {
            self.wall_pieces.swap_remove(at);
        }
    }

    /// `Pathfinder::isPointOnWall`: the point's cell on the walls' layer
    /// is clear. The cell's own type is what counts: an impassable one
    /// leaves the ground's cell, which is not on the layer.
    pub fn is_point_on_wall(&self, x: f32, y: f32) -> bool {
        let wall = &self.layers[LAYER_WALL as usize];
        if self.wall_pieces.is_empty() || wall.is_unused() {
            return false;
        }
        let i = real_to_int_floor(x * INV_PATHFIND_CELL_SIZE_F) - wall.origin[0];
        let j = real_to_int_floor(y * INV_PATHFIND_CELL_SIZE_F) - wall.origin[1];
        if i < 0 || i >= wall.size[0] || j < 0 || j >= wall.size[1] {
            return false;
        }
        wall.cells[wall.at(i, j)].kind == CellType::Clear
    }

    /// `newMap`'s walls' layer, with wall pieces: the cells of the union
    /// of their bounds (`allocateCellsForWallLayer`). A bridge holding the
    /// layer already keeps it (`init` fails), though the cells are made.
    pub(super) fn allocate_wall_layer(&mut self, walls: &[WallPiece]) {
        let Some(first) = walls.first() else {
            return;
        };
        let mut bounds = first.bounds();
        for wall in &walls[1..] {
            let other = wall.bounds();
            for k in 0..2 {
                if bounds[0][k] > other[0][k] {
                    bounds[0][k] = other[0][k];
                }
                if bounds[1][k] < other[1][k] {
                    bounds[1][k] = other[1][k];
                }
            }
        }
        let hi = self.extent_hi;
        let layer = &mut self.layers[LAYER_WALL as usize];
        if layer.bridge.is_none() {
            layer.layer = LAYER_WALL;
            layer.destroyed = false;
        }
        layer.allocate_cells(bounds, hi);
    }

    /// `PathfindLayer::classifyWallCells`, and `classifyWallMapCell`: a
    /// cell with all four corners on the wall is clear, with some of them
    /// blocks the bridge, with none is impassable; then each clear cell
    /// inside the layer with a neighbor that is not clear becomes a
    /// cliff. Walls are not destroyed yet, so that case is not here.
    pub(super) fn classify_wall_cells(&mut self, walls: &[WallPiece]) {
        let tests: Vec<WallTest> = walls.iter().map(WallTest::new).collect();
        let layer = &mut self.layers[LAYER_WALL as usize];
        let [w, h] = layer.size;
        let origin = layer.origin;
        for i in 0..w {
            for j in 0..h {
                let left = (i + origin[0]) as f32 * PATHFIND_CELL_SIZE_F;
                let top = (j + origin[1]) as f32 * PATHFIND_CELL_SIZE_F;
                let (right, bottom) = (left + PATHFIND_CELL_SIZE_F, top + PATHFIND_CELL_SIZE_F);
                let count = [(left, top), (left, bottom), (right, bottom), (right, top)]
                    .iter()
                    .filter(|&&(x, y)| tests.iter().any(|wall| wall.holds(x, y)))
                    .count();
                let kind = match count {
                    4 => CellType::Clear,
                    0 => CellType::Impassable,
                    _ => CellType::BridgeImpassable,
                };
                let at = layer.at(i, j);
                layer.cells[at] = PathfindCell {
                    kind,
                    ..PathfindCell::default()
                };
            }
        }
        for i in 1..w - 1 {
            for j in 1..h - 1 {
                let pinched = (i - 1..i + 2).any(|k| {
                    (j - 1..j + 2).any(|l| layer.cells[layer.at(k, l)].kind != CellType::Clear)
                });
                let at = layer.at(i, j);
                layer.cells[at].pinched = pinched;
            }
        }
        for cell in &mut layer.cells {
            if cell.pinched && cell.kind == CellType::Clear {
                cell.kind = CellType::Cliff;
            }
            cell.pinched = false;
        }
    }

    /// `classifyMap`'s pass over the layers in use below the walls'
    /// (`PathfindLayer::classifyCells`): each cell from the bridge, then
    /// the ground cells just off its ends, `0.7` of a cell along its
    /// direction (`Coord3D::normalize`d). A destroyed bridge's cells all
    /// block the bridge, and the ground no longer connects to them.
    pub(super) fn classify_layers(
        &mut self,
        bridges: &[Bridge],
        terrain: &Terrain<'_>,
    ) -> io::Result<()> {
        for index in 0..LAYER_LAST {
            if !self.layers[index].is_unused() {
                self.classify_layer(index, bridges, terrain)?;
            }
        }
        Ok(())
    }

    /// `PathfindLayer::classifyCells` of one layer in use.
    pub(super) fn classify_layer(
        &mut self,
        index: usize,
        bridges: &[Bridge],
        terrain: &Terrain<'_>,
    ) -> io::Result<()> {
        let Some(bridge) = self.layers[index].bridge else {
            return Ok(());
        };
        let bridge = &bridges[bridge];
        let layer = &mut self.layers[index];
        layer.start_cell = [-1; 2];
        layer.end_cell = [-1; 2];
        let ([w, h], origin) = (layer.size, layer.origin);
        for i in 0..w {
            for j in 0..h {
                self.classify_layer_map_cell(index, i + origin[0], j + origin[1], bridge, terrain)?;
            }
            let info = &bridge.info;
            let mut dir = bridge_dir_normalize([
                info.to[0] - info.from[0],
                info.to[1] - info.from[1],
                info.to[2] - info.from[2],
            ]);
            dir[0] *= PATHFIND_CELL_SIZE_F * 0.7;
            dir[1] *= PATHFIND_CELL_SIZE_F * 0.7;
            let cell = |v: f32| real_to_int_floor(v * INV_PATHFIND_CELL_SIZE_F);
            let layer = &mut self.layers[index];
            layer.start_cell = [cell(info.from[0] - dir[0]), cell(info.from[1] - dir[1])];
            layer.end_cell = [cell(info.to[0] + dir[0]), cell(info.to[1] + dir[1])];
        }
        if self.layers[index].destroyed {
            for i in 0..w {
                for j in 0..h {
                    let layer = &mut self.layers[index];
                    let at = layer.at(i, j);
                    if layer.cells[at].connect_layer == LAYER_GROUND {
                        let ground = self.at(i + origin[0], j + origin[1]);
                        self.cells[ground].connect_layer = LAYER_INVALID;
                    }
                    self.layers[index].cells[at].kind = CellType::BridgeImpassable;
                }
            }
        }
        Ok(())
    }

    /// `PathfindLayer::classifyLayerMapCell`: a cell whose four corners
    /// are on the bridge is clear; otherwise it is off the bridge
    /// (impassable, or blocking the bridge if a corner is on it), it
    /// blocks the bridge where a side crosses it, and else is clear on
    /// an end, or where it is an entry point, which connects it and the
    /// ground cell to each other. A cell on the bridge (but not an entry)
    /// whose middle is less than `LAYER_Z_CLOSE_ENOUGH_F` above the
    /// ground blocks the ground cell under it, unless that holds an
    /// obstacle.
    fn classify_layer_map_cell(
        &mut self,
        index: usize,
        i: i32,
        j: i32,
        bridge: &Bridge,
        terrain: &Terrain<'_>,
    ) -> io::Result<()> {
        let top = j as f32 * PATHFIND_CELL_SIZE_F;
        let bottom = top + PATHFIND_CELL_SIZE_F;
        let left = i as f32 * PATHFIND_CELL_SIZE_F;
        let right = left + PATHFIND_CELL_SIZE_F;
        let corners = [(left, top), (left, bottom), (right, bottom), (right, top)];
        let count = corners
            .iter()
            .filter(|&&(x, y)| bridge.is_point_on_bridge(x, y))
            .count();
        let layer_id = self.layers[index].layer;
        let mut cell = PathfindCell {
            kind: CellType::Impassable,
            ..PathfindCell::default()
        };
        if count == 4 {
            cell.kind = CellType::Clear;
        } else {
            if count != 0 {
                cell.kind = CellType::BridgeImpassable;
            }
            let bounds = [[left, top], [right, bottom]];
            if bridge.is_cell_on_side(bounds) {
                cell.kind = CellType::BridgeImpassable;
            } else {
                if bridge.is_cell_on_end(bounds) {
                    cell.kind = CellType::Clear;
                }
                if bridge.is_cell_entry_point(bounds) {
                    cell.kind = CellType::Clear;
                    cell.connect_layer = LAYER_GROUND;
                    let ground = self.at(i, j);
                    self.cells[ground].connect_layer = layer_id;
                }
            }
        }
        let center = [left + 5.0, top + 5.0];
        if cell.kind != CellType::Impassable && cell.connect_layer != LAYER_GROUND {
            let ground_height = terrain.ground_height(center[0], center[1]);
            let bridge_height = bridge.bridge_height(center[0], center[1])?;
            if ground_height + LAYER_Z_CLOSE_ENOUGH_F > bridge_height {
                let ground = self.at(i, j);
                if self.cells[ground].kind != CellType::Obstacle {
                    self.set_type(i, j, CellType::BridgeImpassable);
                }
            }
        }
        let layer = &mut self.layers[index];
        let origin = layer.origin;
        let at = layer.at(i - origin[0], j - origin[1]);
        // `PathfindCell::reset`, which `classifyLayerMapCell` calls first,
        // releases the old cell's info unconditionally before the new
        // classification replaces it (`reference/ea-AIPathfind.cpp:1214-1229`).
        if let Some(info) = layer.cells[at].info.take() {
            self.infos_in_use -= 1;
            self.pool.give_back(info);
        }
        layer.cells[at] = cell;
        Ok(())
    }
}

/// `bridgeDir.normalize()` in `PathfindLayer::init`
/// (`reference/ea-AIPathfind.cpp:3519`) as retail inlines it
/// (VA 0x70c670-0x70c69c): the length sums `z*z + y*y`, then `x*x`.
fn bridge_dir_normalize(v: [f32; 3]) -> [f32; 3] {
    let len = ((v[2] * v[2] + v[1] * v[1]) + v[0] * v[0]).sqrt();
    if len != 0.0 {
        v.map(|c| c / len)
    } else {
        v
    }
}

#[cfg(test)]
mod bridge_dir_tests {
    use super::*;

    #[test]
    fn bridge_direction_length_adds_x_last_as_retail_inlines_it() {
        // (z*z + y*y) + x*x gives the length 0x435e_675c; x-first summation
        // gives 0x435e_675b.
        let v = [202.55f32, 33.87, 85.38];
        let len = f32::from_bits(0x435e_675c);
        assert_eq!(
            bridge_dir_normalize(v).map(f32::to_bits),
            v.map(|c| (c / len).to_bits())
        );
        let x_first = f32::from_bits(0x435e_675b);
        assert_ne!((v[0] / len).to_bits(), (v[0] / x_first).to_bits());
    }
}

#[cfg(test)]
mod wall_test_tests {
    use super::*;

    /// `PathfindLayer::isPointOnWall`'s test as written, angle per call.
    fn holds_as_retail(piece: &WallPiece, x: f32, y: f32) -> bool {
        let major = piece.geometry.major_radius;
        let minor = if GEOMETRY_NAMES[piece.geometry.geometry_type] == "SPHERE" {
            major
        } else {
            piece.geometry.minor_radius
        };
        let (c, s) = (
            iron_dunes_core::fast_math::x87_cos(-piece.orientation),
            iron_dunes_core::fast_math::x87_sin(-piece.orientation),
        );
        let (ptx, pty) = (x - piece.position[0], y - piece.position[1]);
        (ptx * c - pty * s).abs() <= major && (ptx * s + pty * c).abs() <= minor
    }

    /// The precomputed test, with its far-point shortcut, answers exactly
    /// as the per-call one over a grid of points around turned walls of
    /// each geometry, edges included.
    #[test]
    fn precomputed_wall_test_matches_the_per_call_one() {
        let mut checked = 0;
        for geometry_type in 0..3 {
            for &(major, minor) in &[(30.0f32, 5.0f32), (12.5, 12.5), (0.0, 7.0)] {
                for k in 0..16 {
                    let piece = WallPiece {
                        position: [503.25, 911.75, 0.0],
                        orientation: k as f32 * 0.4127 - 3.1,
                        geometry: GeometryInfo {
                            geometry_type,
                            major_radius: major,
                            minor_radius: minor,
                            ..GeometryInfo::default()
                        },
                    };
                    let test = WallTest::new(&piece);
                    for i in -90..=90 {
                        for j in -90..=90 {
                            let (x, y) = (503.25 + i as f32 * 0.5, 911.75 + j as f32 * 0.5);
                            assert_eq!(
                                test.holds(x, y),
                                holds_as_retail(&piece, x, y),
                                "{geometry_type} {major} {minor} {k} at {x},{y}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 4_000_000);
    }
}
