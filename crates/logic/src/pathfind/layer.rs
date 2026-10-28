// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PathfindLayer`: a bridge's own cells, over the ground cells its
//! bounds cover, which units cross the bridge on. The cells at its ends
//! connect to the ground's, which connect back; a ground cell under a
//! bridge too low to pass beneath is impassable. The walls' layer is not
//! ported.
use super::{CellType, PathfindCell, Pathfinder, PATHFIND_CELL_SIZE_F};
use crate::object::{LAYER_GROUND, LAYER_WALL};
use crate::partition::{real_to_int_ceil, real_to_int_floor};
use crate::terrain::{Bridge, Terrain};
use std::io;

/// `LAYER_INVALID`: a cell that connects to no other layer.
pub const LAYER_INVALID: u8 = 0;

/// `LAYER_LAST`, the walls' layer: the pathfinder has a layer for each
/// up to it.
pub const LAYER_LAST: usize = 15;

/// `LAYER_Z_CLOSE_ENOUGH_F`: a bridge less than this above the ground
/// blocks the ground beneath.
const LAYER_Z_CLOSE_ENOUGH_F: f32 = 10.0;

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

impl PathfindLayer {
    /// `isUnused`: no bridge, unless it is the walls' layer with cells.
    pub fn is_unused(&self) -> bool {
        if self.layer == LAYER_WALL && self.size[0] > 0 {
            return false;
        }
        self.bridge.is_none()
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
    fn allocate_cells(&mut self, bridge: &Bridge, hi: [i32; 2]) {
        let [lo, top] = bridge.bounds;
        let mut origin = lo.map(|v| real_to_int_floor(v / PATHFIND_CELL_SIZE_F) - 1);
        let mut max = top.map(|v| real_to_int_ceil(v / PATHFIND_CELL_SIZE_F) + 1);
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

    fn at(&self, i: i32, j: i32) -> usize {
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
                layer.allocate_cells(&bridges[bridge], hi);
            }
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
            if self.layers[index].is_unused() {
                continue;
            }
            let Some(bridge) = self.layers[index].bridge else {
                continue;
            };
            let bridge = &bridges[bridge];
            let layer = &mut self.layers[index];
            layer.start_cell = [-1; 2];
            layer.end_cell = [-1; 2];
            let ([w, h], origin) = (layer.size, layer.origin);
            for i in 0..w {
                for j in 0..h {
                    self.classify_layer_map_cell(
                        index,
                        i + origin[0],
                        j + origin[1],
                        bridge,
                        terrain,
                    )?;
                }
                let info = &bridge.info;
                let mut dir = crate::terrain::normalize([
                    info.to[0] - info.from[0],
                    info.to[1] - info.from[1],
                    info.to[2] - info.from[2],
                ]);
                dir[0] *= PATHFIND_CELL_SIZE_F * 0.7;
                dir[1] *= PATHFIND_CELL_SIZE_F * 0.7;
                let cell = |v: f32| real_to_int_floor(v / PATHFIND_CELL_SIZE_F);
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
        layer.cells[at] = cell;
        Ok(())
    }
}
