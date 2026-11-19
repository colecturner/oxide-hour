// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PathfindZoneManager`: the ground cells' zones, each a connected area
//! of one cell type, found in blocks of ten by ten cells and then joined
//! across the map in equivalency tables, one for each combination of
//! surfaces a locomotor set can cross. A map's zones are calculated as
//! its cells are classified, before any structure marks its footprint;
//! each footprint clears the zones of the cells it changes and fills
//! them back from their neighbors, and the whole calculation runs again
//! at the pathfinder's next update after the zones' frame.
use super::layer::LAYER_LAST;
use super::{CellType, PathfindCell, Pathfinder};
use crate::locomotor::surface;
use crate::object::LAYER_GROUND;
use std::io;

/// `ZONE_BLOCK_SIZE`.
pub const ZONE_BLOCK_SIZE: i32 = 10;

/// `UNINITIALIZED_ZONE`.
pub const UNINITIALIZED_ZONE: u16 = 0;

/// `ZONE_UPDATE_FREQUENCY`: frames from a later footprint to the zones'
/// recalculation.
pub const ZONE_UPDATE_FREQUENCY: u32 = 300;

/// `INITIAL_ZONES`.
const INITIAL_ZONES: usize = 256;

/// The zones `calculateZones`'s equivalency array, on the stack, holds.
const MAX_ZONES: usize = 24_000;

/// A cell's `m_zone` bitfield.
pub(super) const ZONE_BITS: u16 = 0x3FFF;

/// `ZoneBlock`: a block's zones, `first_zone` on, and their equivalency
/// across the surfaces within the block. A block of one zone has no
/// tables.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZoneBlock {
    pub first_zone: u16,
    pub num_zones: u16,
    pub ground_cliff: Vec<u16>,
    pub ground_water: Vec<u16>,
    pub ground_rubble: Vec<u16>,
    pub crusher: Vec<u16>,
    /// `m_interactsWithBridge`.
    pub interacts_with_bridge: bool,
    /// Not `m_markedPassable`, which a block starts with: whether a
    /// search's hierarchical path left the block out.
    pub not_passable: bool,
}

/// `PathfindZoneManager`. The equivalency tables are as long as the
/// zones allocated, which doubles from `INITIAL_ZONES`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZoneManager {
    /// `m_maxZone`: the zones in use, zone 0 marking none.
    pub max_zone: usize,
    /// `m_nextFrameToCalculateZones`.
    pub next_frame_to_calculate: u32,
    /// `m_zoneBlocks`, a column of `block_extent[1]` blocks for each x.
    pub block_extent: [i32; 2],
    pub blocks: Vec<ZoneBlock>,
    pub ground_cliff: Vec<u16>,
    pub ground_water: Vec<u16>,
    pub ground_rubble: Vec<u16>,
    pub terrain: Vec<u16>,
    pub crusher: Vec<u16>,
    pub hierarchical: Vec<u16>,
    /// Why the zones cannot be calculated, when they cannot.
    pub unknown: Option<String>,
}

/// `resolveZones`: both zones' equivalents become the smaller's.
fn resolve_zones(src: u16, target: u16, equivalency: &mut [u16], size: usize) {
    let src = equivalency[src as usize];
    let target = equivalency[target as usize];
    let last = if target < src {
        equivalency[target as usize]
    } else {
        equivalency[src as usize]
    };
    for zone in &mut equivalency[..size] {
        if *zone == target || *zone == src {
            *zone = last;
        }
    }
}

/// `resolveBlockZones`: the larger zone becomes the smaller.
fn resolve_block_zones(src: u16, target: u16, equivalency: &mut [u16], size: usize) {
    let (from, to) = if target < src {
        (src, target)
    } else {
        (target, src)
    };
    for zone in &mut equivalency[..size] {
        if *zone == from {
            *zone = to;
        }
    }
}

/// `flattenZones`: each zone through the table and the hierarchical
/// zones twice, then the table's zones joined wherever the hierarchical
/// zones differ.
fn flatten_zones(zones: &mut [u16], hierarchical: &[u16], size: usize) {
    for i in 0..size {
        let zone = hierarchical[zones[i] as usize];
        zones[i] = hierarchical[zones[zone as usize] as usize];
    }
    for i in 0..size {
        if zones[i] != hierarchical[i] {
            resolve_zones(zones[i], hierarchical[i], zones, size);
        }
    }
}

/// `waterGround`: clear beside a type with the water bit, which rubble
/// and impassable bridge cells have too.
fn is_water_ground(target: CellType, src: CellType) -> bool {
    let water = CellType::Water as u8;
    (target == CellType::Clear && src as u8 & water != 0)
        || (src == CellType::Clear && target as u8 & water != 0)
}

/// `groundRubble`.
fn is_ground_rubble(target: CellType, src: CellType) -> bool {
    matches!(
        (target, src),
        (CellType::Clear, CellType::Rubble) | (CellType::Rubble, CellType::Clear)
    )
}

/// `groundCliff`.
fn is_ground_cliff(target: CellType, src: CellType) -> bool {
    matches!(
        (target, src),
        (CellType::Cliff, CellType::Clear) | (CellType::Clear, CellType::Cliff)
    )
}

/// `terrain`: the same type, an obstacle counting as clear.
fn terrain(target: CellType, src: CellType) -> bool {
    let ground = |t| match t {
        CellType::Obstacle => CellType::Clear,
        t => t,
    };
    ground(target) == ground(src)
}

/// `crusherGround`: a fence's cell beside a clear one.
fn crusher_ground(target: &PathfindCell, src: &PathfindCell, fixed: bool) -> bool {
    let fence = |c: &PathfindCell| c.kind == CellType::Obstacle && c.is_obstacle_fence(fixed);
    (fence(target) && src.kind == CellType::Clear) || (fence(src) && target.kind == CellType::Clear)
}

impl ZoneManager {
    /// `markZonesDirty`: before frame 2 the zones are due at frame 2,
    /// after it within `ZONE_UPDATE_FREQUENCY` frames.
    pub fn mark_zones_dirty(&mut self, frame: u32) {
        if frame < 2 {
            self.next_frame_to_calculate = 2;
            return;
        }
        self.next_frame_to_calculate = self
            .next_frame_to_calculate
            .min(frame.saturating_add(ZONE_UPDATE_FREQUENCY));
    }

    /// `needToCalculateZones`.
    pub fn need_to_calculate_zones(&self, frame: u32) -> bool {
        self.next_frame_to_calculate <= frame
    }

    /// `PathfindZoneManager::getEffectiveTerrainZone`: the zone as terrain,
    /// an obstacle counting as clear.
    pub fn effective_terrain_zone(&self, zone: u16) -> u16 {
        self.hierarchical[self.terrain[zone as usize] as usize]
    }

    /// `PathfindZoneManager::getEffectiveZone`: the zone a locomotor set
    /// that crosses the surfaces sees.
    pub fn effective_zone(&self, surfaces: u32, crusher: bool, zone: u16) -> u16 {
        if zone as usize > self.max_zone {
            return 0;
        }
        let [ground, water, cliff] =
            ["GROUND", "WATER", "CLIFF"].map(|s| surfaces & surface(s) != 0);
        if surfaces & surface!("AIR") != 0 || (ground && water && cliff) {
            return 1;
        }
        let zone = if crusher {
            self.crusher[zone as usize]
        } else {
            zone
        };
        if ground && cliff {
            return self.ground_cliff[zone as usize];
        }
        if ground && water {
            return self.ground_water[zone as usize];
        }
        if ground && surfaces & surface!("RUBBLE") != 0 {
            return self.ground_rubble[zone as usize];
        }
        self.hierarchical[zone as usize]
    }
}

impl ZoneBlock {
    /// `ZoneBlock::getEffectiveZone`, within the block.
    pub fn effective_zone(&self, surfaces: u32, crusher: bool, zone: u16) -> u16 {
        if zone == UNINITIALIZED_ZONE {
            return zone;
        }
        let [ground, water, cliff] =
            ["GROUND", "WATER", "CLIFF"].map(|s| surfaces & surface(s) != 0);
        if surfaces & surface!("AIR") != 0 || (ground && water && cliff) {
            return 1;
        }
        if self.num_zones < 2 {
            return self.first_zone;
        }
        let first = self.first_zone;
        if zone < first || zone >= first + self.num_zones {
            return first;
        }
        let mut zone = zone - first;
        if crusher {
            zone = self.crusher[zone as usize] - first;
        }
        if ground && cliff {
            return self.ground_cliff[zone as usize];
        }
        if ground && water {
            return self.ground_water[zone as usize];
        }
        if ground && surfaces & surface!("RUBBLE") != 0 {
            return self.ground_rubble[zone as usize];
        }
        zone + first
    }
}

impl Pathfinder {
    fn zone(&self, x: i32, y: i32) -> u16 {
        self.cells[self.at(x, y)].zone
    }

    /// `PathfindCell::setZone`, into the cell's 14 bits.
    fn set_zone(&mut self, x: i32, y: i32, zone: u16) {
        self.get(x, y).zone = zone & ZONE_BITS;
    }

    fn kind(&self, x: i32, y: i32) -> CellType {
        self.cells[self.at(x, y)].kind
    }

    /// The bounds of a block, clipped to the extent.
    fn block_bounds(&self, x_block: i32, y_block: i32) -> ([i32; 2], [i32; 2]) {
        let lo = [x_block * ZONE_BLOCK_SIZE, y_block * ZONE_BLOCK_SIZE];
        let [hx, hy] = self.extent_hi;
        let hi = [
            (lo[0] + ZONE_BLOCK_SIZE - 1).min(hx),
            (lo[1] + ZONE_BLOCK_SIZE - 1).min(hy),
        ];
        (lo, hi)
    }

    /// `applyZone`: a cell without a zone takes its neighbor's, else the
    /// two zones are joined.
    fn apply_zone(&mut self, target: (i32, i32), src: (i32, i32), table: &mut [u16], size: usize) {
        let src_zone = table[self.zone(src.0, src.1) as usize];
        let target_zone = table[self.zone(target.0, target.1) as usize];
        if target_zone == 0 {
            self.set_zone(target.0, target.1, src_zone);
        } else if target_zone != src_zone {
            resolve_zones(src_zone, target_zone, table, size);
        }
    }

    /// `applyBlockZone`.
    fn apply_block_zone(&self, target: (i32, i32), src: (i32, i32), table: &mut [u16], first: u16) {
        let size = table.len();
        let src_zone = table[(self.zone(src.0, src.1) - first) as usize];
        let target_zone = table[(self.zone(target.0, target.1) - first) as usize];
        if target_zone != src_zone {
            resolve_block_zones(src_zone, target_zone, table, size);
        }
    }

    /// `ZoneBlock::blockCalculateZones`: the block's range of zones, and
    /// where they join across water, rubble, cliffs and fences.
    fn block_calculate_zones(&self, lo: [i32; 2], hi: [i32; 2]) -> ZoneBlock {
        let mut min = self.zone(lo[0], lo[1]);
        let mut max = min;
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                min = min.min(self.zone(i, j));
                max = max.max(self.zone(i, j));
            }
        }
        let mut block = ZoneBlock {
            first_zone: min,
            num_zones: 1 + max - min,
            ..ZoneBlock::default()
        };
        if block.num_zones == 1 {
            return block;
        }
        let first = block.first_zone;
        let identity: Vec<u16> = (0..block.num_zones).map(|i| i + first).collect();
        block.ground_cliff = identity.clone();
        block.ground_water = identity.clone();
        block.ground_rubble = identity.clone();
        block.crusher = identity;
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                let neighbors = [(i > lo[0], (i - 1, j)), (j > lo[1], (i, j - 1))];
                for (inside, (k, l)) in neighbors {
                    if !inside || self.zone(i, j) == self.zone(k, l) {
                        continue;
                    }
                    let (cell, other) = (&self.cells[self.at(i, j)], &self.cells[self.at(k, l)]);
                    let (a, b) = (cell.kind, other.kind);
                    if is_water_ground(a, b) {
                        self.apply_block_zone((i, j), (k, l), &mut block.ground_water, first);
                    }
                    if is_ground_rubble(a, b) {
                        self.apply_block_zone((i, j), (k, l), &mut block.ground_rubble, first);
                    }
                    if is_ground_cliff(a, b) {
                        self.apply_block_zone((i, j), (k, l), &mut block.ground_cliff, first);
                    }
                    if crusher_ground(cell, other, self.failover.use_fixed) {
                        self.apply_block_zone((i, j), (k, l), &mut block.crusher, first);
                    }
                }
            }
        }
        block
    }

    /// `PathfindZoneManager::calculateZones`: each block's cells joined to
    /// their left and upper neighbors of the same type (a block with a
    /// cell leading onto a bridge interacts with bridges), the zones
    /// renumbered in order, a zone for each layer, which its cells take
    /// (the blocks of a bridge's end cells interact with bridges), the
    /// blocks' tables, then the map's tables from the neighbors across
    /// blocks and types, a clear cell leading onto a bridge joining the
    /// bridge's zone. More zones than the original holds leave the zones
    /// unknown.
    pub(super) fn calculate_zones(&mut self) {
        if self.zones.unknown.is_some() {
            return;
        }
        if let Err(e) = self.try_calculate_zones() {
            self.zones.unknown = Some(e.to_string());
        }
    }

    fn try_calculate_zones(&mut self) -> io::Result<()> {
        let [hx, hy] = self.extent_hi;
        let count = [
            (hx + ZONE_BLOCK_SIZE) / ZONE_BLOCK_SIZE,
            (hy + ZONE_BLOCK_SIZE) / ZONE_BLOCK_SIZE,
        ];
        self.zones.block_extent = count;
        self.zones.blocks =
            vec![ZoneBlock::default(); (count[0].max(0) * count[1].max(0)) as usize];

        let mut equivalency: Vec<u16> = (0..MAX_ZONES as u16).collect();
        let mut max_zone = 1;
        for layer in &mut self.layers {
            layer.zone = 0;
        }
        for x_block in 0..count[0] {
            for y_block in 0..count[1] {
                let (lo, hi) = self.block_bounds(x_block, y_block);
                for j in lo[1]..=hi[1] {
                    for i in lo[0]..=hi[0] {
                        if self.cells[self.at(i, j)].connect_layer > LAYER_GROUND {
                            let block = (x_block * count[1] + y_block) as usize;
                            self.zones.blocks[block].interacts_with_bridge = true;
                        }
                        self.set_zone(i, j, 0);
                        if i > lo[0] && self.kind(i, j) == self.kind(i - 1, j) {
                            self.apply_zone((i, j), (i - 1, j), &mut equivalency, max_zone);
                        }
                        if j > lo[1] && self.kind(i, j) == self.kind(i, j - 1) {
                            self.apply_zone((i, j), (i, j - 1), &mut equivalency, max_zone);
                        }
                        if self.zone(i, j) == 0 {
                            if max_zone == MAX_ZONES {
                                return Err(io::Error::new(
                                    io::ErrorKind::Unsupported,
                                    "more pathfinding zones than the original holds",
                                ));
                            }
                            self.set_zone(i, j, max_zone as u16);
                            max_zone += 1;
                        }
                    }
                }
            }
        }

        // Renumbered in order of their first cells.
        let total = max_zone;
        let mut collapsed = vec![0u16; MAX_ZONES];
        max_zone = 1;
        for i in 1..total {
            let zone = equivalency[i] as usize;
            if zone == i {
                collapsed[i] = max_zone as u16;
                max_zone += 1;
            } else {
                collapsed[i] = collapsed[zone];
            }
        }
        for cell in &mut self.cells {
            cell.zone = collapsed[cell.zone as usize] & ZONE_BITS;
        }
        // Each layer takes the next zone, its zone (0) having none.
        for index in 0..=LAYER_LAST {
            let layer = &mut self.layers[index];
            let mut zone = collapsed[layer.zone as usize];
            if zone == 0 {
                zone = max_zone as u16;
                max_zone += 1;
            }
            layer.zone = zone;
            layer.apply_zone();
            if !layer.is_unused() && !layer.destroyed {
                let (start, end) = (layer.start_cell, layer.end_cell);
                self.set_bridge(start);
                self.set_bridge(end);
            }
        }
        self.zones.max_zone = max_zone;

        let mut allocated = INITIAL_ZONES;
        while allocated <= max_zone {
            allocated *= 2;
        }
        for x_block in 0..count[0] {
            for y_block in 0..count[1] {
                let (lo, hi) = self.block_bounds(x_block, y_block);
                let at = (x_block * count[1] + y_block) as usize;
                let interacts = self.zones.blocks[at].interacts_with_bridge;
                self.zones.blocks[at] = ZoneBlock {
                    interacts_with_bridge: interacts,
                    ..self.block_calculate_zones(lo, hi)
                };
            }
        }

        let identity: Vec<u16> = (0..allocated as u16).collect();
        let mut hierarchical = identity.clone();
        let mut terrain_zones = identity.clone();
        let mut crusher = identity.clone();
        let mut ground_water = identity.clone();
        let mut ground_rubble = identity.clone();
        let mut ground_cliff = identity;
        for j in 0..=hy {
            for i in 0..=hx {
                let cell = &self.cells[self.at(i, j)];
                if cell.connect_layer > LAYER_GROUND && cell.kind == CellType::Clear {
                    let layer_zone = self.layers[cell.connect_layer as usize].zone;
                    resolve_zones(cell.zone, layer_zone, &mut hierarchical, max_zone);
                }
                let neighbors = [(i > 0, (i - 1, j), true), (j > 0, (i, j - 1), false)];
                for (inside, (k, l), left) in neighbors {
                    if !inside || self.zone(i, j) == self.zone(k, l) {
                        continue;
                    }
                    let (a, b) = (self.kind(i, j), self.kind(k, l));
                    if a == b {
                        self.apply_zone((i, j), (k, l), &mut hierarchical, max_zone);
                        continue;
                    }
                    let mut ladder = true;
                    if terrain(a, b) {
                        self.apply_zone((i, j), (k, l), &mut terrain_zones, max_zone);
                        ladder = false;
                    }
                    let fixed = self.failover.use_fixed;
                    if crusher_ground(
                        &self.cells[self.at(i, j)],
                        &self.cells[self.at(k, l)],
                        fixed,
                    ) {
                        self.apply_zone((i, j), (k, l), &mut crusher, max_zone);
                        ladder = false;
                    }
                    // The upper neighbor's ladder runs either way.
                    if !ladder && left {
                        continue;
                    }
                    if is_water_ground(a, b) {
                        self.apply_zone((i, j), (k, l), &mut ground_water, max_zone);
                    } else if is_ground_rubble(a, b) {
                        self.apply_zone((i, j), (k, l), &mut ground_rubble, max_zone);
                    } else if is_ground_cliff(a, b) {
                        self.apply_zone((i, j), (k, l), &mut ground_cliff, max_zone);
                    }
                }
            }
        }
        for i in 1..max_zone {
            hierarchical[i] = hierarchical[hierarchical[i] as usize];
        }
        for table in [
            &mut ground_cliff,
            &mut ground_water,
            &mut ground_rubble,
            &mut terrain_zones,
            &mut crusher,
        ] {
            flatten_zones(table, &hierarchical, max_zone);
        }
        let zones = &mut self.zones;
        zones.ground_cliff = ground_cliff;
        zones.ground_water = ground_water;
        zones.ground_rubble = ground_rubble;
        zones.terrain = terrain_zones;
        zones.crusher = crusher;
        zones.hierarchical = hierarchical;
        zones.next_frame_to_calculate = u32::MAX;
        Ok(())
    }

    /// `setBridge`: the block holding the cell (by truncating division,
    /// so -1 is in the first) interacts with bridges, if on the map.
    fn set_bridge(&mut self, [x, y]: [i32; 2]) {
        let [bx, by] = [x / ZONE_BLOCK_SIZE, y / ZONE_BLOCK_SIZE];
        let [ex, ey] = self.zones.block_extent;
        if bx < 0 || bx >= ex || by < 0 || by >= ey {
            return;
        }
        self.zones.blocks[(bx * ey + by) as usize].interacts_with_bridge = true;
    }

    /// `updateZonesForModify`: within each block the bounds (a cell wider
    /// at the high corner) cross, the cells without a zone take one from
    /// a neighbor of the same type, sweeping forward then back.
    pub(super) fn update_zones_for_modify(&mut self, lo: [i32; 2], hi: [i32; 2]) {
        let [hx, hy] = self.extent_hi;
        let hi = [
            (hi[0].saturating_add(1)).min(hx),
            (hi[1].saturating_add(1)).min(hy),
        ];
        let [bx, by] = self.zones.block_extent;
        for x_block in 0..bx {
            for y_block in 0..by {
                let (block_lo, block_hi) = self.block_bounds(x_block, y_block);
                let block_lo = [block_lo[0].max(lo[0]), block_lo[1].max(lo[1])];
                let block_hi = [block_hi[0].min(hi[0]), block_hi[1].min(hi[1])];
                if block_lo[0] > block_hi[0] || block_lo[1] > block_hi[1] {
                    continue;
                }
                self.zones.blocks[(x_block * by + y_block) as usize].interacts_with_bridge = false;
                self.fill_zones(block_lo, block_hi);
            }
        }
    }

    fn fill_zones(&mut self, lo: [i32; 2], hi: [i32; 2]) {
        // Takes a neighbor's zone if it matches; true once the cell has one.
        let take = |p: &mut Self, (i, j): (i32, i32), (k, l): (i32, i32)| {
            p.set_zone(i, j, p.zone(k, l));
            p.zone(i, j) != UNINITIALIZED_ZONE
        };
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                if self.zone(i, j) != UNINITIALIZED_ZONE {
                    continue;
                }
                let kind = self.kind(i, j);
                if i > lo[0] && kind == self.kind(i - 1, j) && take(self, (i, j), (i - 1, j)) {
                    continue;
                }
                if j > lo[1] {
                    if kind == self.kind(i, j - 1) && take(self, (i, j), (i, j - 1)) {
                        continue;
                    }
                    if i < hi[0]
                        && kind == self.kind(i + 1, j - 1)
                        && kind == self.kind(i + 1, j)
                        && take(self, (i, j), (i + 1, j - 1))
                    {
                        continue;
                    }
                }
            }
        }
        for j in (lo[1]..=hi[1]).rev() {
            for i in (lo[0]..=hi[0]).rev() {
                if self.zone(i, j) != UNINITIALIZED_ZONE {
                    continue;
                }
                let kind = self.kind(i, j);
                if i < hi[0] && kind == self.kind(i + 1, j) && take(self, (i, j), (i + 1, j)) {
                    continue;
                }
                if j < hi[1] {
                    if kind == self.kind(i, j + 1) && take(self, (i, j), (i, j + 1)) {
                        continue;
                    }
                    if i < hi[0]
                        && kind == self.kind(i + 1, j + 1)
                        && kind == self.kind(i + 1, j)
                        && take(self, (i, j), (i + 1, j + 1))
                    {
                        continue;
                    }
                }
            }
        }
    }
}
