// Based on EA's PartitionManager.cpp, DiscreteCircle.cpp, Object.cpp and
// W3DTerrainLogic.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The partition manager: the map's grid of cells, the cells each object
//! covers, the objects whose cells need updating, and what each object
//! does on reaching a new cell: it looks (clearing the shroud for its
//! allies), shrouds, and adds its threat and value for its player.
//!
//! Possible collisions are checked, and handed to the objects' collide
//! modules (see [`crate::collide`]). The objects' cached shroudedness, which
//! the cells' shroud changes invalidate, is worked out when asked for. The
//! display and radar's shroud are client state.
use crate::collide::{collides_with, on_collide, CollideLocAndNormal, OBJECT_STATUS_NO_COLLISIONS};
use crate::logic_crc::CrcDebug;
use crate::minefield::bounding_circle_radius;
use crate::module::{ModuleKind, ModuleState};
use crate::object::{
    NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::physics::bounding_sphere_radius;
use crate::player::{Relationship, MAX_PLAYER_COUNT};
use crate::terrain::{ground_height, Terrain};
use crate::upgrade::controlling_player;
use oxide_hour_core::fast_math::{
    fast_float2long_round, fast_float_ceil, fast_float_floor, fast_float_trunc,
};
use oxide_hour_core::xfer::{Coord3D, Snapshot, Xfer, XferMode};
use oxide_hour_data::global_data::GlobalData;
use oxide_hour_data::thing::GEOMETRY_NAMES;
use oxide_hour_formats::ini::XferCrc;
use oxide_hour_map::map_object::MAP_XY_FACTOR;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io;

/// `PlayerMaskType` and `PLAYERMASK_ALL`.
pub type PlayerMask = u16;
pub const PLAYERMASK_ALL: PlayerMask = 0xffff;

/// `OBJECT_STATUS_STEALTHED`, `DETECTED` and `DISGUISED`.
const OBJECT_STATUS_STEALTHED: u128 = 1 << 16;
const OBJECT_STATUS_DETECTED: u128 = 1 << 17;
const OBJECT_STATUS_DISGUISED: u128 = 1 << 43;

/// `HUGE_DIST`.
pub(crate) const HUGE_DIST: f32 = 1_000_000.0;

/// `REAL_TO_INT_CEIL`.
pub(crate) fn real_to_int_ceil(f: f32) -> i32 {
    fast_float2long_round(fast_float_ceil(f))
}

/// `REAL_TO_INT_FLOOR`.
pub(crate) fn real_to_int_floor(f: f32) -> i32 {
    fast_float2long_round(fast_float_floor(f))
}

/// `REAL_TO_INT`.
pub(crate) fn real_to_int(f: f32) -> i32 {
    fast_float2long_round(fast_float_trunc(f))
}

/// `REAL_TO_UNSIGNEDINT`.
fn real_to_unsigned_int(f: f32) -> u32 {
    fast_float2long_round(fast_float_trunc(f)) as u32
}

/// `SightingInfo`: where an object last looked, shrouded or added its
/// threat or value, and for whom; invalid while `how_far` is 0.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SightingInfo {
    pub location: [f32; 3],
    pub how_far: f32,
    pub for_whom: PlayerMask,
    pub data: u32,
}

impl SightingInfo {
    /// `isInvalid`.
    pub fn is_invalid(&self) -> bool {
        self.how_far == 0.0
    }

    /// `SightingInfo::xfer`: version 1, then the location, how far, for whom
    /// and data. `PlayerMaskType` is an `UnsignedShort`, so the mask is two
    /// bytes (`ea-GameCommon.h:117-126`).
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let mut version = 1;
        xfer.xfer_version(&mut version, 1)?;

        let mut location = Coord3D {
            x: self.location[0],
            y: self.location[1],
            z: self.location[2],
        };
        xfer.xfer_coord3d(&mut location)?;
        let mut how_far = self.how_far;
        xfer.xfer_real(&mut how_far)?;
        let mut for_whom = self.for_whom;
        xfer.xfer_unsigned_short(&mut for_whom)?;
        let mut data = self.data;
        xfer.xfer_unsigned_int(&mut data)?;

        if xfer.mode() == XferMode::Load {
            self.location = [location.x, location.y, location.z];
            self.how_far = how_far;
            self.for_whom = for_whom;
            self.data = data;
        }
        Ok(())
    }
}

impl Snapshot for SightingInfo {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        SightingInfo::xfer(self, xfer)
    }
}

/// An object's `m_partitionLastLook`, `m_partitionRevealAllLastLook`,
/// `m_partitionLastShroud`, `m_partitionLastValue` and
/// `m_partitionLastThreat`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sightings {
    pub look: SightingInfo,
    pub reveal_all_look: SightingInfo,
    pub shroud: SightingInfo,
    pub value: SightingInfo,
    pub threat: SightingInfo,
}

/// `ShroudLevel`: a cell's shroud for one player, 1 shrouded, 0 fogged,
/// below 0 clear (minus the number looking), and the shrouders on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShroudLevel {
    pub current: i16,
    pub active: i16,
}

/// `CellShroudStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellShroudStatus {
    Clear,
    Fogged,
    Shrouded,
}

/// `PartitionCell`.
#[derive(Debug, Clone, PartialEq)]
pub struct PartitionCell {
    /// The objects with an intersection in the cell, as indices in the
    /// object list: the cell's list is this reversed, as each joins its
    /// front.
    pub cois: Vec<usize>,
    /// The lowest and highest ground in the cell (`PM_CACHE_TERRAIN_HEIGHT`).
    pub lo_z: f32,
    pub hi_z: f32,
    pub shroud: [ShroudLevel; MAX_PLAYER_COUNT],
    pub threat: [u32; MAX_PLAYER_COUNT],
    pub cash: [u32; MAX_PLAYER_COUNT],
}

impl PartitionCell {
    fn new(lo_z: f32, hi_z: f32) -> Self {
        Self {
            cois: Vec::new(),
            lo_z,
            hi_z,
            shroud: [ShroudLevel {
                current: 1,
                active: 0,
            }; MAX_PLAYER_COUNT],
            threat: [0; MAX_PLAYER_COUNT],
            cash: [0; MAX_PLAYER_COUNT],
        }
    }

    /// `getShroudStatusForPlayer`.
    pub fn shroud_status(&self, player: usize) -> CellShroudStatus {
        match self.shroud[player].current {
            1 => CellShroudStatus::Shrouded,
            0 => CellShroudStatus::Fogged,
            _ => CellShroudStatus::Clear,
        }
    }

    /// `addLooker`: a shrouded cell goes straight to -1.
    fn add_looker(&mut self, player: usize) {
        let level = &mut self.shroud[player];
        level.current = (level.current - 1).min(-1);
    }

    /// `removeLooker`: the last looker leaves it fogged, or shrouded if
    /// something shrouds it.
    fn remove_looker(&mut self, player: usize) {
        let level = &mut self.shroud[player];
        if level.current == -1 {
            level.current = level.active.min(1);
        } else {
            level.current += 1;
        }
    }

    /// `addShrouder`: a fogged cell becomes shrouded.
    fn add_shrouder(&mut self, player: usize) {
        let level = &mut self.shroud[player];
        level.active += 1;
        if level.current == 0 {
            level.current = 1;
        }
    }

    /// `removeShrouder`.
    fn remove_shrouder(&mut self, player: usize) {
        self.shroud[player].active -= 1;
    }

    /// The shroud levels as the one contiguous
    /// `ShroudLevel[MAX_PLAYER_COUNT]` block the original hands to a single
    /// `xferUser` call, in player order.
    fn shroud_bytes(&self) -> [u8; 4 * MAX_PLAYER_COUNT] {
        let mut bytes = [0u8; 4 * MAX_PLAYER_COUNT];
        for (bytes, level) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(&self.shroud) {
            bytes[..2].copy_from_slice(&level.current.to_le_bytes());
            bytes[2..].copy_from_slice(&level.active.to_le_bytes());
        }
        bytes
    }

    /// The inverse of [`PartitionCell::shroud_bytes`].
    fn set_shroud_bytes(&mut self, shroud: &[u8; 4 * MAX_PLAYER_COUNT]) {
        for (bytes, level) in shroud.as_chunks::<4>().0.iter().zip(&mut self.shroud) {
            level.current = i16::from_le_bytes([bytes[0], bytes[1]]);
            level.active = i16::from_le_bytes([bytes[2], bytes[3]]);
        }
    }

    /// `PartitionCell::crc`: the shroud for every player, as one block of
    /// `ShroudLevel`s, then the cell's x and y, each through its own
    /// `xferUser` call as in the original. The port does not store the
    /// cell's coordinates; the manager derives them from its x-major cell
    /// array, where the original's `m_cellX` and `m_cellY` are set.
    pub fn crc(&self, x: i16, y: i16, crc: &mut XferCrc) {
        // `shroud_bytes`, one whole word per player, added as it is read.
        for level in &self.shroud {
            let [c0, c1] = level.current.to_le_bytes();
            let [a0, a1] = level.active.to_le_bytes();
            crc.xfer_be_word(u32::from_be_bytes([c0, c1, a0, a1]));
        }
        crc.xfer(&x.to_le_bytes());
        crc.xfer(&y.to_le_bytes());
    }

    /// `PartitionCell::xfer`: version 1, then `m_shroudLevel` as one
    /// 64-byte `xferUser` block in player order
    /// (`ea-PartitionManager.cpp:1517-1528`).
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let mut version = 1;
        xfer.xfer_version(&mut version, 1)?;
        let mut shroud = self.shroud_bytes();
        xfer.xfer_user(&mut shroud)?;
        if xfer.mode() == XferMode::Load {
            self.set_shroud_bytes(&shroud);
        }
        Ok(())
    }
}

impl Snapshot for PartitionCell {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        PartitionCell::xfer(self, xfer)
    }
}

/// `PartitionData::m_dirtyStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirtyStatus {
    NotDirty,
    NeedCollisionCheck,
    NeedCellUpdateAndCollisionCheck,
}

/// `PartitionData`: an object's intersections with the cells.
#[derive(Debug, Clone, PartialEq)]
pub struct PartitionData {
    /// The cells of the intersections in use, in the array's order.
    pub cells: Vec<usize>,
    /// `m_coiArrayCount`: how many intersections the object may have.
    pub coi_array_count: usize,
    pub dirty: DirtyStatus,
    /// The cell holding the object's position when its cells were last
    /// updated.
    pub last_cell: Option<usize>,
    /// `m_everSeenByPlayer`: set when a status query finds one of the
    /// object's cells clear, cleared when it finds every cell shrouded or
    /// no cells at all. A fogged enemy building stays fogged only if its
    /// viewer has seen it. Like the original's lazy cached status query,
    /// asking for the status writes this.
    pub ever_seen_by_player: [Cell<bool>; MAX_PLAYER_COUNT],
}

/// `PartitionManager`.
#[derive(Debug, Clone, PartialEq)]
pub struct PartitionManager {
    pub cell_size: f32,
    pub cell_size_inv: f32,
    /// `TerrainLogic::m_activeBoundary`.
    pub active_boundary: usize,
    /// The world's extent in x and y; its low corner is the origin.
    pub extent_hi: [f32; 2],
    pub cell_count: [i32; 2],
    /// Cell `(x, y)` is at `y * cell_count[0] + x`.
    pub cells: Vec<PartitionCell>,
    /// Each registered object's data, by its index in the object list.
    pub data: Vec<Option<PartitionData>>,
    /// `m_moduleList`: the registered objects; the original's list is
    /// this reversed.
    pub modules: Vec<usize>,
    /// `m_dirtyModules`: the original's list is this reversed.
    pub dirty: Vec<usize>,
    /// `m_updatedSinceLastReset`.
    pub updated_since_last_reset: bool,
    /// `m_pendingUndoShroudReveals`, each with the frame after which it
    /// is undone as its data.
    pub pending_undo_shroud_reveals: VecDeque<SightingInfo>,
    /// `GlobalData::m_unlookPersistDuration`.
    pub unlook_persist_duration: u32,
    /// `m_maxGcoRadius`.
    pub max_gco_radius: i32,
    /// `m_radiusVec`: by radius, the cell offsets whose objects could be
    /// that many cells away (`FASTER_GCO` is defined).
    pub radius_vec: Vec<Vec<[i32; 2]>>,
    /// Port-only, derived with [`PartitionManager::radius_vec`]: where each
    /// offset comes in the searches' order. Never saved.
    pub offset_order: OffsetOrder,
    /// While `TheContactList` is being processed, the objects whose data
    /// left the manager; `removeSpecificPartitionData` drops their
    /// remaining contacts.
    pub contact_list_removed: Option<Vec<usize>>,
    /// Port-only, derived: one bit per cell, set while the cell's `cois`
    /// is not empty, so the radius searches skip empty cells without
    /// touching them. Kept by the functions that change a `cois` list and
    /// rebuilt by [`PartitionManager::rebuild_occupied`]; never saved.
    pub occupied: Vec<u64>,
    /// `getClosestObjects`' iteration flag and each object's
    /// `PartitionData::m_doneFlag`; never saved.
    pub gco_flags: GcoFlags,
}

/// `getClosestObjects`' `static Int theIterFlag` and each registered
/// object's `PartitionData::m_doneFlag`, by object index. A search counts
/// the flag up and marks each object it meets with it, skipping one that
/// already has it. The routine is not reentrant (its debug build asserts
/// so): a search a filter starts counts the shared flag up again, and the
/// outer search, reading the flag afresh, then skips whatever the inner
/// one met (and meets again what it had met itself before). A contact
/// weapon's range test against a structure makes such a search
/// (`Weapon::isWithinAttackRange`'s `iteratePotentialCollisions`), so a
/// terrorist's enemy scan can miss the unit beside it. Scratch state, not
/// part of the game: neither saved nor compared.
#[derive(Debug, Clone)]
pub struct GcoFlags {
    iter_flag: Cell<i32>,
    done: RefCell<Vec<i32>>,
}

impl Default for GcoFlags {
    fn default() -> Self {
        Self {
            iter_flag: Cell::new(1),
            done: RefCell::new(Vec::new()),
        }
    }
}

impl PartialEq for GcoFlags {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl GcoFlags {
    /// `++theIterFlag` at a search's start.
    fn begin(&self) {
        self.iter_flag.set(self.iter_flag.get().wrapping_add(1));
    }

    /// The done-flag test and mark: false for an object that already has
    /// the flag as it now stands, else marks it and is true.
    fn visit(&self, object: usize) -> bool {
        let flag = self.iter_flag.get();
        let mut done = self.done.borrow_mut();
        let Some(slot) = done.get_mut(object) else {
            drop(done);
            self.grow(object + 1);
            return self.visit(object);
        };
        if *slot == flag {
            return false;
        }
        *slot = flag;
        true
    }

    /// Room for the flags of `len` objects, each new one 0 (an object
    /// never met). A search makes room for every object at its start, so
    /// its [`GcoFlags::visit`]s never grow the flags.
    fn cover(&self, len: usize) {
        if self.done.borrow().len() < len {
            self.grow(len);
        }
    }

    #[cold]
    fn grow(&self, len: usize) {
        let mut done = self.done.borrow_mut();
        if done.len() < len {
            done.resize(len, 0);
        }
    }

    /// A new `PartitionData`'s `m_doneFlag` of 0.
    pub(crate) fn reset(&self, object: usize) {
        if let Some(flag) = self.done.borrow_mut().get_mut(object) {
            *flag = 0;
        }
    }

    /// Every object's data made anew, as a load does.
    pub(crate) fn reset_all(&self) {
        self.done.borrow_mut().clear();
    }
}

impl Default for PartitionManager {
    /// The manager before `init`: no cells.
    fn default() -> Self {
        Self {
            active_boundary: 0,
            cell_size: 0.0,
            cell_size_inv: 0.0,
            extent_hi: [0.0; 2],
            cell_count: [0; 2],
            cells: Vec::new(),
            occupied: Vec::new(),
            data: Vec::new(),
            modules: Vec::new(),
            dirty: Vec::new(),
            updated_since_last_reset: false,
            pending_undo_shroud_reveals: VecDeque::new(),
            unlook_persist_duration: 0,
            max_gco_radius: 0,
            radius_vec: Vec::new(),
            offset_order: OffsetOrder::default(),
            contact_list_removed: None,
            gco_flags: GcoFlags::default(),
        }
    }
}

/// `calcHeights`: the ground's range over a cell, sampled no finer than
/// the height map.
fn calc_heights(terrain: Option<&Terrain<'_>>, cell_size: f32, x: i32, y: i32) -> (f32, f32) {
    let x_base = x as f32 * cell_size;
    let y_base = y as f32 * cell_size;
    let steps = (cell_size / MAP_XY_FACTOR).ceil();
    let step = cell_size / steps;
    let (mut lo, mut hi) = (HUGE_DIST, -HUGE_DIST);
    let mut yy = 0.0;
    while yy <= cell_size {
        let mut xx = 0.0;
        while xx <= cell_size {
            let h = ground_height(terrain, x_base + xx, y_base + yy);
            lo = lo.min(h);
            hi = hi.max(h);
            xx += step;
        }
        yy += step;
    }
    (lo, hi)
}

/// `getExtent`'s high corner: the active boundary, none without terrain.
pub(crate) fn active_extent_hi(active: usize, terrain: Option<&Terrain<'_>>) -> [f32; 2] {
    terrain
        .and_then(|t| t.height_map.boundaries.get(active))
        .map_or([0.0; 2], |&(x, y)| {
            [x as f32 * MAP_XY_FACTOR, y as f32 * MAP_XY_FACTOR]
        })
}

impl PartitionManager {
    /// `init`, as `startNewGame` calls it once the terrain is loaded: the
    /// cells cover the map's active boundary (`getExtent`), at least one
    /// unit each way. Without terrain the world is that unit square.
    pub fn init(&mut self, global: &GlobalData, terrain: Option<&Terrain<'_>>) {
        self.cell_size = global.partition_cell_size.max(1.0);
        self.cell_size_inv = (1.0 / f64::from(self.cell_size)) as f32;
        self.unlook_persist_duration = global.unlook_persist_duration;
        self.init_cells(terrain);
    }

    /// The cells and what follows from them; the cell size stays.
    fn init_cells(&mut self, terrain: Option<&Terrain<'_>>) {
        self.extent_hi = active_extent_hi(self.active_boundary, terrain);
        for hi in &mut self.extent_hi {
            if *hi < 1.0 {
                *hi = 1.0;
            }
        }
        self.cell_count = self
            .extent_hi
            .map(|w| real_to_int_ceil(w * self.cell_size_inv));
        let [count_x, count_y] = self.cell_count;
        let mut cells = vec![PartitionCell::new(0.0, 0.0); (count_x * count_y) as usize];
        for x in 0..count_x {
            for y in 0..count_y {
                let (lo, hi) = calc_heights(terrain, self.cell_size, x, y);
                cells[(y * count_x + x) as usize] = PartitionCell::new(lo, hi);
            }
        }
        self.cells = cells;
        self.rebuild_occupied();
        self.calc_radius_vec();
    }

    /// `calcMinRadius`: the least distance, in whole cells (rounded up),
    /// between points of cell (0, 0) and of the cell at the offset,
    /// taken between their corners in double precision.
    fn calc_min_radius(&self, cur: [i32; 2]) -> i32 {
        let half = (f64::from(self.cell_size) * 0.5) as f32;
        let centers = [[-half, -half], [half, -half], [-half, half], [half, half]];
        let x = cur[0] as f32 * self.cell_size;
        let y = cur[1] as f32 * self.cell_size;
        let others = [
            [x - half, y - half],
            [x + half, y - half],
            [x - half, y + half],
            [x + half, y + half],
        ];
        let mut min_dist_sqr = 1e12f64;
        for c in centers {
            for o in others {
                let dx = f64::from(c[0] - o[0]);
                let dy = f64::from(c[1] - o[1]);
                let d = dx * dx + dy * dy;
                if min_dist_sqr > d {
                    min_dist_sqr = d;
                }
            }
        }
        // sqrtf, then back to double.
        let dist = f64::from((min_dist_sqr as f32).sqrt());
        real_to_int_ceil((dist / f64::from(self.cell_size)) as f32)
    }

    /// `calcRadiusVec`: every offset across the grid, row by row, filed
    /// under its least radius.
    fn calc_radius_vec(&mut self) {
        let [cx, cy] = self.cell_count;
        let dx = f64::from(cx) * f64::from(self.cell_size);
        let dy = f64::from(cy) * f64::from(self.cell_size);
        let max_possible = (dx * dx + dy * dy).sqrt();
        self.max_gco_radius = real_to_int_ceil((max_possible / f64::from(self.cell_size)) as f32);
        let mut radius_vec = vec![Vec::new(); self.max_gco_radius as usize + 1];
        for y in -cy + 1..cy {
            for x in -cx + 1..cx {
                let r = self.calc_min_radius([x, y]);
                if r <= self.max_gco_radius {
                    radius_vec[r as usize].push([x, y]);
                }
            }
        }
        self.offset_order = OffsetOrder::new([cx, cy], &radius_vec);
        self.radius_vec = radius_vec;
    }

    /// `worldToCell`.
    /// `estimateTerrainExtremesAlongLine` for the highest ground, by
    /// `iterateCellsAlongLine` (Bresenham's): `None` if no cell on the
    /// line is on the map.
    pub(crate) fn highest_terrain_along_line(&self, pos: [f32; 3], other: [f32; 3]) -> Option<f32> {
        let start = self.world_to_cell(pos[0], pos[1]);
        let end = self.world_to_cell(other[0], other[1]);
        let delta = ((end.0 - start.0).abs(), (end.1 - start.1).abs());
        let (mut x, mut y) = start;
        let mut inc1 = (
            if end.0 >= start.0 { 1 } else { -1 },
            if end.1 >= start.1 { 1 } else { -1 },
        );
        let mut inc2 = inc1;
        let (den, mut num, numadd, numpixels) = if delta.0 >= delta.1 {
            inc1.0 = 0;
            inc2.1 = 0;
            (delta.0, delta.0 / 2, delta.1, delta.0)
        } else {
            inc2.0 = 0;
            inc1.1 = 0;
            (delta.1, delta.1 / 2, delta.0, delta.1)
        };
        let mut highest = None;
        for _ in 0..=numpixels {
            if let Some(cell) = self.cell_at(x, y) {
                let z = self.cells[cell].hi_z;
                highest = Some(highest.map_or(z, |h: f32| if z > h { z } else { h }));
            }
            num += numadd;
            if num >= den {
                num -= den;
                x += inc1.0;
                y += inc1.1;
            }
            x += inc2.0;
            y += inc2.1;
        }
        highest
    }

    pub fn world_to_cell(&self, x: f32, y: f32) -> (i32, i32) {
        (
            real_to_int_floor(x * self.cell_size_inv),
            real_to_int_floor(y * self.cell_size_inv),
        )
    }

    /// `worldToCellDist`.
    pub fn world_to_cell_dist(&self, w: f32) -> i32 {
        real_to_int_ceil(w * self.cell_size_inv)
    }

    /// `getCellAt`: None off the grid.
    /// Recompute [`PartitionManager::occupied`] from the cells' `cois`.
    pub fn rebuild_occupied(&mut self) {
        self.occupied = vec![0; self.cells.len().div_ceil(64)];
        for cell in 0..self.cells.len() {
            self.note_occupancy(cell);
        }
    }

    /// Set the cell's [`PartitionManager::occupied`] bit from its `cois`.
    fn note_occupancy(&mut self, cell: usize) {
        let (word, bit) = (cell / 64, 1u64 << (cell % 64));
        if self.cells[cell].cois.is_empty() {
            self.occupied[word] &= !bit;
        } else {
            self.occupied[word] |= bit;
        }
    }

    /// Whether the cell may hold objects: false only for a cell whose
    /// `cois` is empty.
    fn may_be_occupied(&self, cell: usize) -> bool {
        self.occupied
            .get(cell / 64)
            .is_none_or(|word| word & (1u64 << (cell % 64)) != 0)
    }

    pub fn cell_at(&self, x: i32, y: i32) -> Option<usize> {
        let [count_x, count_y] = self.cell_count;
        (x >= 0 && y >= 0 && x < count_x && y < count_y).then(|| (y * count_x + x) as usize)
    }

    /// `revealMapForPlayerPermanently`: a looker on every cell that never
    /// leaves.
    pub fn reveal_map_for_player_permanently(&mut self, player: usize) {
        for cell in &mut self.cells {
            cell.add_looker(player);
        }
    }

    /// `revealMapForPlayer`: a look and an end to it on every cell clears
    /// the passive shroud.
    pub fn reveal_map_for_player(&mut self, player: usize) {
        for cell in &mut self.cells {
            cell.add_looker(player);
            cell.remove_looker(player);
        }
    }

    /// `undoRevealMapForPlayerPermanently`.
    pub fn undo_reveal_map_for_player_permanently(&mut self, player: usize, player_count: usize) {
        self.process_entire_pending_undo_shroud_reveals(player_count);
        for cell in &mut self.cells {
            cell.remove_looker(player);
        }
    }

    /// `shroudMapForPlayer`: a pulse of shroud on every cell.
    pub fn shroud_map_for_player(&mut self, player: usize, player_count: usize) {
        self.process_entire_pending_undo_shroud_reveals(player_count);
        for cell in &mut self.cells {
            cell.add_shrouder(player);
            cell.remove_shrouder(player);
        }
    }

    /// `processEntirePendingUndoShroudRevealQueue`.
    fn process_entire_pending_undo_shroud_reveals(&mut self, player_count: usize) {
        while let Some(s) = self.pending_undo_shroud_reveals.pop_front() {
            self.shroud_reveal(&s, player_count, false);
        }
    }

    /// `makeDirty`: an object not yet in the dirty list joins its front.
    pub(crate) fn make_dirty(&mut self, object: usize, need_cells: bool) {
        let data = self.data[object].as_mut().expect("a registered object");
        if data.dirty == DirtyStatus::NotDirty {
            data.dirty = if need_cells {
                DirtyStatus::NeedCellUpdateAndCollisionCheck
            } else {
                DirtyStatus::NeedCollisionCheck
            };
            self.dirty.push(object);
        } else if need_cells {
            data.dirty = DirtyStatus::NeedCellUpdateAndCollisionCheck;
        }
    }

    /// `PartitionData::addSubPixToCoverage`: an intersection with the
    /// cell, unless the object has one there or has used them all.
    fn add_coverage(&mut self, object: usize, cell: usize) {
        let data = self.data[object].as_mut().expect("a registered object");
        if data.cells.contains(&cell) || data.cells.len() >= data.coi_array_count {
            return;
        }
        data.cells.push(cell);
        self.cells[cell].cois.push(object);
        self.note_occupancy(cell);
    }

    /// `removeAllTouchedCells`.
    fn remove_all_touched_cells(&mut self, object: usize) {
        let data = self.data[object].as_mut().expect("a registered object");
        let mut cells = std::mem::take(&mut data.cells);
        for &cell in &cells {
            let cois = &mut self.cells[cell].cois;
            let at = cois.iter().position(|&o| o == object).expect("in the cell");
            cois.remove(at);
            self.note_occupancy(cell);
        }
        // Hand the emptied list back with its allocation, as `drain` did.
        cells.clear();
        self.data[object]
            .as_mut()
            .expect("a registered object")
            .cells = cells;
    }

    /// `doRectFill`: a grid of points at half the cell size over the
    /// rotated box.
    fn rect_fill(&mut self, object: usize, center: [f32; 2], half: [f32; 2], angle: f32) {
        let (c, s) = (
            oxide_hour_core::fast_math::x87_cos(angle),
            oxide_hour_core::fast_math::x87_sin(angle),
        );
        let step = self.cell_size * 0.5;
        let (ydx, ydy) = (s * step, -c * step);
        let (xdx, xdy) = (c * step, s * step);
        let step_inv_times_2 = 2.0 * (1.0 / step);
        let steps_x = real_to_int_ceil(half[0] * step_inv_times_2);
        let steps_y = real_to_int_ceil(half[1] * step_inv_times_2);
        let mut tl_x = center[0] - half[0] * c - half[1] * s;
        let mut tl_y = center[1] + half[1] * c - half[0] * s;
        for _ in 0..steps_y {
            let (mut x, mut y) = (tl_x, tl_y);
            for _ in 0..steps_x {
                let (cx, cy) = self.world_to_cell(x, y);
                if let Some(cell) = self.cell_at(cx, cy) {
                    self.add_coverage(object, cell);
                }
                x += xdx;
                y += xdy;
            }
            tl_x += ydx;
            tl_y += ydy;
        }
    }

    /// `hLineCircle`.
    fn h_line_circle(&mut self, object: usize, x1: i32, x2: i32, y: i32) {
        for x in x1..=x2 {
            if let Some(cell) = self.cell_at(x, y) {
                self.add_coverage(object, cell);
            }
        }
    }

    /// `doCircleFill`.
    fn circle_fill(&mut self, object: usize, center: [f32; 2], radius: f32) {
        let (cx, cy) = self.world_to_cell(center[0], center[1]);
        let r = self.world_to_cell_dist(radius).max(1);
        let mut y = r - 1;
        let mut dec = 3 - 2 * r;
        for x in 0..r {
            self.h_line_circle(object, cx - x, cx + x, cy + y);
            self.h_line_circle(object, cx - x, cx + x, cy - y);
            self.h_line_circle(object, cx - y, cx + y, cy + x);
            self.h_line_circle(object, cx - y, cx + y, cy - x);
            if dec >= 0 {
                dec += (1 - y) << 2;
                y -= 1;
            }
            dec += (x << 2) + 6;
        }
    }

    /// `doSmallFill`: the cells under the object's square, its radius at
    /// most half a cell. Each is a new intersection.
    fn small_fill(&mut self, object: usize, center: [f32; 2], radius: f32) {
        let radius = radius.min(self.cell_size * 0.5);
        let (x1, y1) = self.world_to_cell(center[0] - radius, center[1] - radius);
        let (x2, y2) = self.world_to_cell(center[0] + radius, center[1] + radius);
        for x in x1..=x2 {
            for y in y1..=y2 {
                if let Some(cell) = self.cell_at(x, y) {
                    let data = self.data[object].as_mut().expect("a registered object");
                    data.cells.push(cell);
                    self.cells[cell].cois.push(object);
                    self.note_occupancy(cell);
                }
            }
        }
    }

    /// The circle of cells `doShroudReveal` and the like draw, and its
    /// center.
    fn circle(&self, x: f32, y: f32, radius: f32) -> (DiscreteCircle, i32, i32, i32) {
        let (cx, cy) = self.world_to_cell(x, y);
        let r = self.world_to_cell_dist(radius).max(1);
        (DiscreteCircle::new(cx, cy, r), cx, cy, r)
    }

    /// Each cell on the grid of a scanline the circle draws.
    fn each_cell(
        &mut self,
        circle: &DiscreteCircle,
        mut f: impl FnMut(&mut PartitionCell, i32, i32),
    ) {
        let [count_x, count_y] = self.cell_count;
        circle.draw(|x1, x2, y| {
            if y < 0 || y >= count_y || x1 >= count_x || x2 < 0 {
                return;
            }
            for x in x1.max(0)..=x2.min(count_x - 1) {
                f(&mut self.cells[(y * count_x + x) as usize], x, y);
            }
        });
    }

    /// `doShroudReveal` and `undoShroudReveal`.
    pub(crate) fn shroud_reveal(&mut self, s: &SightingInfo, player_count: usize, add: bool) {
        let (circle, ..) = self.circle(s.location[0], s.location[1], s.how_far);
        for p in players_in(s.for_whom, player_count) {
            self.each_cell(&circle, |cell, _, _| {
                if add {
                    cell.add_looker(p)
                } else {
                    cell.remove_looker(p)
                }
            });
        }
    }

    /// `doShroudCover` and `undoShroudCover`.
    pub(crate) fn shroud_cover(&mut self, s: &SightingInfo, player_count: usize, add: bool) {
        let (circle, ..) = self.circle(s.location[0], s.location[1], s.how_far);
        for p in players_in(s.for_whom, player_count) {
            self.each_cell(&circle, |cell, _, _| {
                if add {
                    cell.add_shrouder(p)
                } else {
                    cell.remove_shrouder(p)
                }
            });
        }
    }

    /// `doThreatAffect`, `undoThreatAffect`, `doValueAffect` and
    /// `undoValueAffect`: the value falls off linearly to nothing a cell
    /// beyond the circle's radius.
    fn affect(&mut self, s: &SightingInfo, player_count: usize, threat: bool, add: bool) {
        let (circle, cx, cy, r) = self.circle(s.location[0], s.location[1], s.how_far);
        let (fx, fy, fr) = (cx as f32, cy as f32, (r + 1) as f32);
        for p in players_in(s.for_whom, player_count) {
            self.each_cell(&circle, |cell, x, y| {
                let (dx, dy) = (x as f32 - fx, y as f32 - fy);
                let distance = (dx * dx + dy * dy).sqrt();
                let mul = (1.0 - distance / fr).clamp(0.0, 1.0);
                let value = real_to_unsigned_int(s.data as f32 * mul);
                let total = if threat {
                    &mut cell.threat[p]
                } else {
                    &mut cell.cash[p]
                };
                *total = if add {
                    total.wrapping_add(value)
                } else {
                    total.wrapping_sub(value)
                };
            });
        }
    }

    /// `queueUndoShroudReveal`: the look lingers for the unlook
    /// persistence.
    fn queue_undo_shroud_reveal(&mut self, s: SightingInfo, now: u32) {
        self.pending_undo_shroud_reveals.push_back(SightingInfo {
            data: now.wrapping_add(self.unlook_persist_duration),
            ..s
        });
    }

    /// `processPendingUndoShroudRevealQueue`: the looks whose time has
    /// passed are undone, in the order queued.
    fn process_pending_undo_shroud_reveals(&mut self, now: u32, player_count: usize) {
        while let Some(s) = self.pending_undo_shroud_reveals.front().copied() {
            if s.data >= now {
                break;
            }
            self.shroud_reveal(&s, player_count, false);
            self.pending_undo_shroud_reveals.pop_front();
        }
    }

    /// `PartitionManager::xfer`: version 2 (`ea-PartitionManager.cpp:4590-4695`).
    /// The cell size and total cell count must match the manager, or the
    /// save is invalid. The cells follow in the port's x-major allocation
    /// order, then the pending undo-shroud queue. Loading marks the shroud
    /// stale; refreshing it for the local player belongs to the client,
    /// which is not ported.
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let mut version = 2;
        xfer.xfer_version(&mut version, 2)?;

        // The original compares the loaded cell size exactly, not within a
        // tolerance, and refuses the save.
        let mut cell_size = self.cell_size;
        xfer.xfer_real(&mut cell_size)?;
        if cell_size != self.cell_size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "partition cell size {cell_size} does not match the manager's {}",
                    self.cell_size
                ),
            ));
        }

        let mut total_cell_count = self.cells.len() as i32;
        xfer.xfer_int(&mut total_cell_count)?;
        if total_cell_count != self.cells.len() as i32 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "partition total cell count {total_cell_count} does not match the {} cells",
                    self.cells.len()
                ),
            ));
        }

        for cell in &mut self.cells {
            xfer.xfer_snapshot(cell)?;
        }

        if xfer.mode() == XferMode::Load {
            self.updated_since_last_reset = false;
            // `refreshShroudForLocalPlayer` updates the display and radar;
            // the caller must do it once the client is ported.
        }

        if version >= 2 {
            let mut queue_size = self.pending_undo_shroud_reveals.len() as i32;
            xfer.xfer_int(&mut queue_size)?;
            if xfer.mode() == XferMode::Load {
                self.pending_undo_shroud_reveals.clear();
                for _ in 0..queue_size {
                    let mut info = SightingInfo::default();
                    xfer.xfer_snapshot(&mut info)?;
                    self.pending_undo_shroud_reveals.push_back(info);
                }
            } else {
                // The original rotates each entry from the front to the back
                // while saving, ending where it started; iterating the deque
                // writes the same order without changing it.
                for info in &mut self.pending_undo_shroud_reveals {
                    xfer.xfer_snapshot(info)?;
                }
            }
        } else if xfer.mode() == XferMode::Load {
            // Version 1 files have no queue count and no entries.
            self.pending_undo_shroud_reveals.clear();
        }

        Ok(())
    }

    /// `PartitionManager::crc`: every cell in the original's allocation
    /// order, which is the port's x-major array. The cell coordinates come
    /// from the array index; the original stores them at initialization.
    pub fn crc(&self, crc: &mut XferCrc) {
        self.crc_with_debug(crc, None);
    }

    /// [`PartitionManager::crc`] with the debug trace's per-row shroud
    /// digests.
    ///
    /// The oracle build logs one line per run of `m_cellCountX` consecutive
    /// cells, each a fresh `XferCRC` over exactly the bytes
    /// [`PartitionCell::crc`] transfers, so the `--crc-dump` text can be
    /// diffed cell row by cell row. The lines sit between the `RandomSeed`
    /// line and `CRC after partition manager`, where `PartitionManager::crc`
    /// runs in `GameLogic::getCRC`.
    pub fn crc_with_debug(&self, crc: &mut XferCrc, mut debug: Option<&mut CrcDebug>) {
        let [count_x, count_y] = self.cell_count;
        assert_eq!(
            self.cells.len(),
            count_x as usize * count_y as usize,
            "partition cells do not match the cell count"
        );
        for (i, cell) in self.cells.iter().enumerate() {
            cell.crc(
                (i % count_x as usize) as i16,
                (i / count_x as usize) as i16,
                crc,
            );
        }
        if let Some(debug) = debug.as_mut() {
            if debug.partition_cells {
                for y in 0..count_y {
                    let first = y * count_x;
                    let mut row = XferCrc::new();
                    for x in 0..count_x {
                        let cell = &self.cells[(first + x) as usize];
                        cell.crc(x as i16, y as i16, &mut row);
                    }
                    debug.log(format!(
                        "PartitionManager cells {first}-{}: {:08X}",
                        first + count_x - 1,
                        row.crc()
                    ));
                }
            }
        }
    }
}

impl Snapshot for PartitionManager {
    fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        PartitionManager::xfer(self, xfer)
    }
}

/// The players, from the last in use down, whose bits are in the mask.
fn players_in(mask: PlayerMask, player_count: usize) -> impl Iterator<Item = usize> {
    (0..player_count).rev().filter(move |&p| mask & 1 << p != 0)
}

/// `DiscreteCircle`: a circle's scanlines from the center row up, each
/// drawn mirrored below too.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscreteCircle {
    /// `(x_start, x_end, y)`.
    pub edges: Vec<(i32, i32, i32)>,
    y_center: i32,
}

impl DiscreteCircle {
    /// The constructor: Bresenham's edges, keeping only the last of each
    /// row.
    pub fn new(x_center: i32, y_center: i32, radius: i32) -> Self {
        let mut edges: Vec<(i32, i32, i32)> = Vec::new();
        let (mut x, mut y) = (0, radius);
        let mut d = (1 - radius) << 1;
        while y >= 0 {
            edges.push((x_center - x, x_center + x, y_center + y));
            if d + y > 0 {
                y -= 1;
                d -= (y << 1) - 1;
            }
            if x > d {
                x += 1;
                d += (x << 1) + 1;
            }
        }
        let mut kept = Vec::with_capacity(edges.len());
        for (i, &edge) in edges.iter().enumerate() {
            if edges.get(i + 1).is_none_or(|next| next.2 != edge.2) {
                kept.push(edge);
            }
        }
        Self {
            edges: kept,
            y_center,
        }
    }

    /// `drawCircle`.
    pub fn draw(&self, mut f: impl FnMut(i32, i32, i32)) {
        for &(x1, x2, y) in &self.edges {
            f(x1, x2, y);
            if y != self.y_center {
                f(x1, x2, 2 * self.y_center - y);
            }
        }
    }
}

/// `PartitionData::calcMaxCoiForShape`: every shape falls through to the
/// box's count, the square of the cells across its diagonal, at least 4.
fn calc_max_coi(pm: &PartitionManager, major: f32, minor: f32) -> usize {
    let diagonal = (major * major + minor * minor).sqrt();
    let cells = pm.world_to_cell_dist(diagonal * 2.0) + 1;
    (cells * cells).max(4) as usize
}

/// `PartitionManager::registerObject` from `ThingFactory::newObject`:
/// the object joins the front of the module list with its intersections
/// allotted, and the front of the dirty list to have its cells found.
pub(crate) fn register_object(list: &mut ObjectList, object: usize) {
    let pm = &mut list.partition;
    if pm.data.len() <= object {
        pm.data.resize(object + 1, None);
    }
    if pm.data[object].is_some() {
        return;
    }
    let geometry = list.objects[object].geometry;
    pm.modules.push(object);
    pm.gco_flags.reset(object);
    pm.data[object] = Some(PartitionData {
        cells: Vec::new(),
        coi_array_count: calc_max_coi(pm, geometry.major_radius, geometry.minor_radius),
        dirty: DirtyStatus::NotDirty,
        last_cell: None,
        ever_seen_by_player: std::array::from_fn(|_| Cell::new(false)),
    });
    pm.make_dirty(object, true);
}

/// `PartitionManager::unRegisterObject` without a ghost object (only a
/// structure has one, and none is contained yet): the object leaves the
/// cells it touched, the dirty list and the module list, and its data
/// is deleted. While the contact list is processed, `detachFromObject`
/// first drops the object's remaining contacts
/// (`removeSpecificPartitionData`).
pub(crate) fn unregister_object(list: &mut ObjectList, object: usize) {
    let pm = &mut list.partition;
    if !pm.data.get(object).is_some_and(Option::is_some) {
        return;
    }
    if let Some(removed) = &mut pm.contact_list_removed {
        removed.push(object);
    }
    pm.remove_all_touched_cells(object);
    pm.dirty.retain(|&o| o != object);
    pm.modules.retain(|&o| o != object);
    pm.data[object] = None;
}

/// `TerrainLogic::setActiveBoundary`: the manager is made anew for the
/// boundary. What each player had seen of the cells both have is kept: the
/// fog, and the cells still clear with no object looking, which are those
/// permanently revealed. The radar, the ghost objects and the camera are the
/// client's, and the pathfinder keeps the largest boundary from its start.
pub(crate) fn set_active_boundary(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    new_boundary: i32,
) {
    let boundaries = ctx.terrain.map_or(&[][..], |t| &t.height_map.boundaries);
    let Some(&(x, y)) = usize::try_from(new_boundary)
        .ok()
        .and_then(|i| boundaries.get(i))
    else {
        return;
    };
    if new_boundary as usize == list.partition.active_boundary || x == 0 || y == 0 {
        return;
    }
    let count = ctx.players.player_count;
    list.partition
        .process_entire_pending_undo_shroud_reveals(count);
    let old_width = list.partition.cell_count[0] as usize;
    let snapshot = |pm: &PartitionManager, status: CellShroudStatus| -> Vec<Vec<bool>> {
        (0..count)
            .map(|p| {
                pm.cells
                    .iter()
                    .map(|cell| cell.shroud_status(p) == status)
                    .collect()
            })
            .collect()
    };
    let fogged = snapshot(&list.partition, CellShroudStatus::Fogged);
    list.partition.active_boundary = new_boundary as usize;
    // Newest first, as the original walks them.
    let objects: Vec<usize> = list
        .slot_list()
        .into_iter()
        .rev()
        .filter(|&o| list.objects[o].id != crate::object::INVALID_ID)
        .collect();
    // `unRegisterObject` deletes each object's data and a new
    // `PartitionData` starts every player's `m_everSeenByPlayer` false. The
    // original's ghost objects put the old status back after the reset with
    // `friend_setShroudednessPrevious`, so a player keeps a building it saw
    // in fog. Keep the flags across the rebuild.
    let ever_seen: Vec<[bool; MAX_PLAYER_COUNT]> = objects
        .iter()
        .map(|&object| {
            list.partition
                .data
                .get(object)
                .and_then(Option::as_ref)
                .map_or([false; MAX_PLAYER_COUNT], |data| {
                    std::array::from_fn(|player| data.ever_seen_by_player[player].get())
                })
        })
        .collect();
    for &object in &objects {
        unregister_object(list, object);
        list.objects[object].sightings = Sightings::default();
    }
    let revealed = snapshot(&list.partition, CellShroudStatus::Clear);
    let pm = &mut list.partition;
    pm.updated_since_last_reset = false;
    pm.pending_undo_shroud_reveals.clear();
    pm.init_cells(ctx.terrain);
    let (new_width, new_height) = (pm.cell_count[0] as usize, pm.cell_count[1] as usize);
    // restoreFoggedCells. The original's stop at the last row of a shorter
    // map leaves the whole restore, so only the first player keeps anything.
    let old_height = fogged.first().map_or(0, Vec::len) / old_width.max(1);
    let restore = |pm: &mut PartitionManager, to_fog: bool| {
        for p in 0..count {
            for y in 0..old_height {
                if y >= new_height {
                    return;
                }
                for x in 0..old_width.min(new_width) {
                    let i = y * old_width + x;
                    let (fog, clear) = (fogged[p][i], revealed[p][i]);
                    // Revealed overwrites fog in the store's one byte.
                    if (to_fog && fog && !clear) || (!to_fog && clear) {
                        let cell = &mut pm.cells[y * new_width + x];
                        cell.add_looker(p);
                        if to_fog {
                            cell.remove_looker(p);
                        }
                    }
                }
            }
        }
    };
    restore(&mut list.partition, false);
    for &object in &objects {
        register_object(list, object);
        crate::pathfind::add_object_to_pathfind_map(list, ctx, object);
        handle_partition_cell_maintenance(list, ctx, object);
        crate::object::set_off_map(list, ctx, object);
    }
    restore(&mut list.partition, true);
    // `restorePartitionData`'s `friend_setShroudednessPrevious`: after the
    // objects and cells are back, give each object back the memory the
    // reset dropped.
    for (i, &object) in objects.iter().enumerate() {
        let data = list.partition.data[object]
            .as_mut()
            .expect("a registered object");
        for (flag, seen) in data.ever_seen_by_player.iter().zip(ever_seen[i]) {
            flag.set(seen);
        }
    }
}

/// `PartitionManager::update`: each dirty object, from the front of the
/// list, has its cells updated if need be and, if it is not immobile,
/// its possible collisions found; then the contacts are processed and
/// the lingering looks whose time has come are undone.
pub fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    list.partition.updated_since_last_reset = true;
    let mut contacts = ContactList::default();
    while let Some(object) = list.partition.dirty.pop() {
        let data = list.partition.data[object]
            .as_mut()
            .expect("a registered object");
        let update_cells = data.dirty == DirtyStatus::NeedCellUpdateAndCollisionCheck;
        let collide = data.dirty != DirtyStatus::NotDirty;
        data.dirty = DirtyStatus::NotDirty;
        if update_cells {
            update_cells_touched(list, ctx, object);
        }
        let template = &ctx.things.templates[list.objects[object].template];
        if collide && !kind_of!(template, "IMMOBILE") {
            add_possible_collisions(list, object, &mut contacts);
        }
    }
    list.partition.contact_list_removed = Some(Vec::new());
    let processed = process_contacts(list, ctx, &contacts);
    list.partition.contact_list_removed = None;
    processed?;
    list.partition
        .process_pending_undo_shroud_reveals(ctx.frame, ctx.players.player_count);
    Ok(())
}

/// `PartitionContactList`: each pair of objects once, in the order
/// found; the original processes them newest first.
#[derive(Debug, Default)]
struct ContactList {
    contacts: Vec<(usize, usize)>,
    /// Only asked whether a pair is in it; the order is `contacts`'.
    seen: oxide_hour_data::hash::FastHashSet<(usize, usize)>,
}

impl ContactList {
    /// `addToContactList`.
    fn add(&mut self, a: usize, b: usize) {
        if a != b && self.seen.insert((a.min(b), a.max(b))) {
            self.contacts.push((a, b));
        }
    }
}

/// `PartitionContactList::processContactList`, newest first: a pair
/// whose geometries collide, neither with `NO_COLLISIONS`, collides each
/// way (the second only if neither is destroyed, with the normal
/// flipped), and each object that is not immobile is dirtied again for a
/// collision check next update. A pair with an object that left the
/// manager meanwhile, such as a unit that entered a container in an
/// earlier contact, was dropped from the list and is skipped.
fn process_contacts(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    contacts: &ContactList,
) -> io::Result<()> {
    for &(a, b) in contacts.contacts.iter().rev() {
        let removed = list
            .partition
            .contact_list_removed
            .as_deref()
            .unwrap_or(&[]);
        if removed.contains(&a) || removed.contains(&b) {
            continue;
        }
        let mut cinfo = CollideLocAndNormal::default();
        if !collides_with(list, ctx, a, b, &mut cinfo) {
            continue;
        }
        if (list.objects[a].status | list.objects[b].status) & OBJECT_STATUS_NO_COLLISIONS != 0 {
            continue;
        }
        on_collide(list, ctx, a, b, &cinfo)?;
        cinfo.normal = cinfo.normal.map(|c| -c);
        let destroyed =
            |list: &ObjectList, i: usize| list.objects[i].status & OBJECT_STATUS_DESTROYED != 0;
        if !destroyed(list, a) && !destroyed(list, b) {
            on_collide(list, ctx, b, a, &cinfo)?;
        }
        for object in [a, b] {
            let template = &ctx.things.templates[list.objects[object].template];
            let registered = list.partition.data.get(object).is_some_and(Option::is_some);
            if !destroyed(list, object) && registered && !kind_of!(template, "IMMOBILE") {
                list.partition.make_dirty(object, false);
            }
        }
    }
    Ok(())
}

/// `PartitionData::addPossibleCollisions`: every other object in each
/// cell the object shares.
fn add_possible_collisions(list: &ObjectList, object: usize, contacts: &mut ContactList) {
    let pm = &list.partition;
    let data = pm.data[object].as_ref().expect("a registered object");
    for &cell in &data.cells {
        let cois = &pm.cells[cell].cois;
        if cois.len() < 2 {
            continue;
        }
        for &other in cois.iter().rev() {
            contacts.add(object, other);
        }
    }
}

/// `PartitionData::updateCellsTouched`: the object's intersections are
/// found again for its geometry, and if the cell holding its position
/// changed, `Object::onPartitionCellChange` runs.
fn update_cells_touched(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let o = &list.objects[object];
    let (geometry, position, angle) = (o.geometry, o.position, o.orientation);
    let center = [position[0], position[1]];
    let pm = &mut list.partition;
    pm.remove_all_touched_cells(object);
    if geometry.is_small {
        pm.small_fill(object, center, geometry.major_radius);
    } else if GEOMETRY_NAMES[geometry.geometry_type] == "BOX" {
        let half = [geometry.major_radius, geometry.minor_radius];
        pm.rect_fill(object, center, half, angle);
    } else {
        pm.circle_fill(object, center, geometry.major_radius);
    }
    let (cx, cy) = pm.world_to_cell(center[0], center[1]);
    let current = pm.cell_at(cx, cy);
    let data = pm.data[object].as_mut().expect("a registered object");
    if current != data.last_cell {
        data.last_cell = current;
        handle_partition_cell_maintenance(list, ctx, object);
    }
}

/// `Object::onPartitionCellChange` and `handlePartitionCellMaintenance`:
/// the object's look and shroud, then its value and threat, are taken
/// back and made again where it is.
pub(crate) fn handle_partition_cell_maintenance(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) {
    let count = ctx.players.player_count;
    let frame = ctx.frame;
    let sightings = &mut list.objects[object].sightings;

    // unlook: the looks linger; the reveal to all goes only with a look.
    let look = std::mem::take(&mut sightings.look);
    let reveal_all = std::mem::take(&mut sightings.reveal_all_look);
    let shroud = std::mem::take(&mut sightings.shroud);
    let pm = &mut list.partition;
    if !look.is_invalid() {
        pm.queue_undo_shroud_reveal(look, frame);
        if !reveal_all.is_invalid() {
            pm.queue_undo_shroud_reveal(reveal_all, frame);
        }
    } else {
        list.objects[object].sightings.reveal_all_look = reveal_all;
    }
    if !shroud.is_invalid() {
        pm.shroud_cover(&shroud, count, false);
    }
    self_shroud(list, ctx, object);
    self_look(list, ctx, object);

    let value = std::mem::take(&mut list.objects[object].sightings.value);
    if !value.is_invalid() {
        list.partition.affect(&value, count, false, false);
    }
    add_value_or_threat(list, ctx, object, false);
    let threat = std::mem::take(&mut list.objects[object].sightings.threat);
    if !threat.is_invalid() {
        list.partition.affect(&threat, count, true, false);
    }
    add_value_or_threat(list, ctx, object, true);
}

/// The relationship of one player to another's default team
/// (`Player::getRelationship`): the teams' overrides come only from
/// scripts.
pub(crate) fn relationship_to_default_team(
    ctx: &NewObjectContext<'_>,
    from: usize,
    to: usize,
) -> Relationship {
    let players = &ctx.players.players;
    match players[to].default_team {
        Some(team) => {
            let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
            players[from]
                .relations
                .get(&owner)
                .copied()
                .unwrap_or(Relationship::Neutral)
        }
        None => Relationship::Neutral,
    }
}

/// Whether `Object::getShroudedStatus` is `OBJECTSHROUD_SHROUDED` for the
/// viewer's controlling player: every cell the object is on is shrouded, or
/// it is off the map, or the cells are at best fogged and a ghost object
/// (only what is immobile and not drawn by default has one) shows no such
/// thing in fog. A fogged enemy building stays fogged once the player has
/// seen it (`m_everSeenByPlayer`); a fogged enemy mine is always shrouded,
/// while the neutral test answers a neutral mine first.
pub fn is_shrouded_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    viewer: usize,
    object: usize,
) -> io::Result<bool> {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "ALWAYS_VISIBLE") {
        return Ok(false);
    }
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return Ok(false);
    };
    if !pm.updated_since_last_reset {
        return Ok(false);
    }
    let player = crate::upgrade::controlling_player(list, ctx, viewer);
    let ever_seen = &data.ever_seen_by_player[player];
    if data.cells.is_empty() {
        // Stuff off the map has no COIs: force it as never seen.
        ever_seen.set(false);
        return Ok(true);
    }
    let status = |cell: &usize| pm.cells[*cell].shroud_status(player);
    if data
        .cells
        .iter()
        .all(|c| status(c) == CellShroudStatus::Shrouded)
    {
        // Every cell is shrouded: force it as never seen.
        ever_seen.set(false);
        return Ok(true);
    }
    if data
        .cells
        .iter()
        .any(|c| status(c) == CellShroudStatus::Clear)
    {
        // Clear, or at least partly clear: the player has seen it.
        ever_seen.set(true);
        return Ok(false);
    }
    let immobile = kind_of!(thing, "IMMOBILE");
    let ghost = immobile
        && !thing
            .draw_modules
            .iter()
            .any(|d| d.name == b"W3DDefaultDraw");
    if !ghost {
        return Ok(false);
    }
    if crate::contain::relationship(list, ctx, viewer, object) == Relationship::Neutral {
        // Anything neutral that moves around is not rendered inside fog.
        return Ok(!immobile);
    }
    // An enemy unit is always shrouded unless it is a building the player
    // has already seen. A fogged enemy mine is always shrouded, seen or
    // not; the neutral branch above has already answered neutral mines.
    if kind_of!(thing, "MINE") {
        return Ok(true);
    }
    Ok(!(immobile && ever_seen.get()))
}

/// Whether `PartitionData::getShroudedStatus` finds the object touching
/// no cell (no COIs), `OBJECTSHROUD_SHROUDED` for every player: in the
/// partition, not `ALWAYS_VISIBLE`, the partition updated since its
/// reset, and no cells, as for what is off the map or was made since the
/// partition's last update.
pub(crate) fn is_off_partition_cells(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "ALWAYS_VISIBLE") {
        return false;
    }
    let pm = &list.partition;
    pm.updated_since_last_reset
        && pm
            .data
            .get(object)
            .and_then(Option::as_ref)
            .is_some_and(|d| d.cells.is_empty())
}

/// Whether `Object::getShroudedStatus` is `OBJECTSHROUD_CLEAR` for the
/// viewer's controlling player: always visible, out of the partition, or
/// every cell the object is on is clear. An object only partly clear is
/// `OBJECTSHROUD_PARTIAL_CLEAR`, and before the partition's first update
/// the status is invalid. The player has seen what is at least partly
/// clear, and never what is off the map or wholly shrouded.
pub(crate) fn is_clear_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    viewer: usize,
    object: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "ALWAYS_VISIBLE") {
        return true;
    }
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return true;
    };
    if !pm.updated_since_last_reset {
        return false;
    }
    let player = crate::upgrade::controlling_player(list, ctx, viewer);
    let ever_seen = &data.ever_seen_by_player[player];
    let status = |cell: &usize| pm.cells[*cell].shroud_status(player);
    if data.cells.is_empty()
        || data
            .cells
            .iter()
            .all(|c| status(c) == CellShroudStatus::Shrouded)
    {
        ever_seen.set(false);
        return false;
    }
    if data
        .cells
        .iter()
        .any(|c| status(c) == CellShroudStatus::Clear)
    {
        ever_seen.set(true);
    }
    data.cells
        .iter()
        .all(|c| status(c) == CellShroudStatus::Clear)
}

/// Whether `Object::getShroudedStatus` is `OBJECTSHROUD_FOGGED` or worse
/// for the viewer's controlling player: on the map, no cell the object is
/// on is clear.
pub(crate) fn is_fogged_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    viewer: usize,
    object: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "ALWAYS_VISIBLE") {
        return false;
    }
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return false;
    };
    if !pm.updated_since_last_reset {
        return false;
    }
    let player = crate::upgrade::controlling_player(list, ctx, viewer);
    !data
        .cells
        .iter()
        .any(|c| pm.cells[*c].shroud_status(player) == CellShroudStatus::Clear)
}

/// `Object::getShroudClearingRange`: a structure being built sees only
/// itself.
fn shroud_clearing_range(list: &ObjectList, object: usize) -> f32 {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        bounding_circle_radius(&o.geometry)
    } else {
        o.shroud_clearing_range
    }
}

/// Whether the object's contain module (its first) is garrisonable: a
/// garrison is, and an overlord redirecting to its first rider's contain
/// is as that one is.
pub fn is_garrisonable(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    let contain = o.modules.iter().find_map(|m| match m.kind {
        ModuleKind::Behavior(i) if nuggets[i].is_contain() => Some((m, i)),
        _ => None,
    });
    let Some((module, i)) = contain else {
        return false;
    };
    match &module.state {
        _ if nuggets[i].name == b"GarrisonContain" => true,
        ModuleState::Overlord(overlord) => {
            overlord.redirection_activated
                && overlord
                    .contained
                    .first()
                    .is_some_and(|&rider| is_garrisonable(list, ctx, rider))
        }
        _ => false,
    }
}

/// `Object::look`: a living object outside a non-garrisonable container
/// clears the shroud over its shroud clearing range for its allies (all
/// players if it reveals to all), and over the template's reveal to all
/// range for its enemies and neutrals unless it is built or hidden by
/// stealth. No one spies through its eyes as a game starts.
fn self_look(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_DESTROYED != 0 || o.effectively_dead {
        return;
    }
    if o.contained_by
        .is_some_and(|c| !is_garrisonable(list, ctx, c))
    {
        return;
    }
    let template = &ctx.things.templates[o.template];
    let controller = controlling_player(list, ctx, object);
    let count = ctx.players.player_count;
    let position = o.position;
    let status = o.status;
    let range = shroud_clearing_range(list, object);
    if range > 0.0 {
        let mask = if kind_of!(template, "REVEAL_TO_ALL") {
            PLAYERMASK_ALL
        } else {
            let allies = (0..count)
                .rev()
                .filter(|&p| {
                    relationship_to_default_team(ctx, controller, p) == Relationship::Allies
                })
                .fold(0, |mask, p| mask | 1 << p);
            // Other players can also be looking through our eyes.
            allies | o.vision_spied_mask
        };
        let look = SightingInfo {
            location: position,
            how_far: range,
            for_whom: mask,
            data: 0,
        };
        list.partition.shroud_reveal(&look, count, true);
        list.objects[object].sightings.look = look;
    }
    let reveal_all_range = template.shroud_reveal_to_all_range;
    if reveal_all_range > 0.0 && status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
        let hidden = status & OBJECT_STATUS_STEALTHED != 0
            && status & (OBJECT_STATUS_DETECTED | OBJECT_STATUS_DISGUISED) == 0;
        if !hidden {
            // getPlayersWithRelationship(ALLOW_ENEMIES | ALLOW_NEUTRAL).
            let mask = (0..count)
                .filter(|&p| {
                    p != controller
                        && relationship_to_default_team(ctx, controller, p) != Relationship::Allies
                })
                .fold(0, |mask, p| mask | 1 << p);
            let look = SightingInfo {
                location: position,
                how_far: reveal_all_range,
                for_whom: mask,
                data: 0,
            };
            list.partition.shroud_reveal(&look, count, true);
            list.objects[object].sightings.reveal_all_look = look;
        }
    }
}

/// `Object::shroud`: a built, living object with a shroud range shrouds
/// it for every player not its ally.
fn self_shroud(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || o.effectively_dead
        || o.shroud_range <= 0.0
    {
        return;
    }
    let controller = controlling_player(list, ctx, object);
    let count = ctx.players.player_count;
    let mask = (0..count)
        .rev()
        .filter(|&p| relationship_to_default_team(ctx, controller, p) != Relationship::Allies)
        .fold(0, |mask, p| mask | 1 << p);
    let shroud = SightingInfo {
        location: o.position,
        how_far: o.shroud_range,
        for_whom: mask,
        data: 0,
    };
    list.partition.shroud_cover(&shroud, count, true);
    list.objects[object].sightings.shroud = shroud;
}

/// `Object::addValue` and `addThreat`: a built, living object that sees
/// adds its template's build cost or threat over its vision range, for
/// its player. With no vision range the record is invalid, so it is
/// never taken back.
fn add_value_or_threat(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    threat: bool,
) {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || o.effectively_dead
        || shroud_clearing_range(list, object) <= 0.0
    {
        return;
    }
    let template = &ctx.things.templates[o.template];
    let controller = controlling_player(list, ctx, object);
    let s = SightingInfo {
        location: o.position,
        how_far: o.vision_range,
        for_whom: 1 << controller,
        data: u32::from(if threat {
            template.threat_value
        } else {
            template.build_cost
        }),
    };
    list.partition
        .affect(&s, ctx.players.player_count, threat, true);
    let sightings = &mut list.objects[object].sightings;
    if threat {
        sightings.threat = s;
    } else {
        sightings.value = s;
    }
}

/// `distCalcProc_BoundaryAndBoundary_2D`: the squared distance between
/// the objects' bounding circles across the ground, 0 if they overlap,
/// and whether it is below the limit.
pub(crate) fn boundary_distance_2d(
    list: &ObjectList,
    a: usize,
    b: usize,
    max_dist_sqr: f32,
) -> (bool, f32) {
    let (oa, ob) = (&list.objects[a], &list.objects[b]);
    let dx = ob.position[0] - oa.position[0];
    let dy = ob.position[1] - oa.position[1];
    let actual = dx * dx + dy * dy;
    let total = bounding_circle_radius(&oa.geometry) + bounding_circle_radius(&ob.geometry);
    let mut dist_sqr = actual;
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        dist_sqr = if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        };
    }
    (dist_sqr < max_dist_sqr, dist_sqr)
}

/// `distCalcProc_BoundaryAndBoundary_3D` from a position, which has no
/// geometry.
/// `getGoalDistanceSquared` with `distCalcProc_BoundaryAndBoundary_2D`: the
/// squared distance between the objects' bounding circles, were the first at
/// `pos`.
/// The squared distance, by boundaries in two dimensions, of an object from
/// a position.
pub(crate) fn boundary_distance_2d_to_position(list: &ObjectList, a: usize, pos: [f32; 3]) -> f32 {
    let o = &list.objects[a];
    let (dx, dy) = (o.position[0] - pos[0], o.position[1] - pos[1]);
    let actual = dx * dx + dy * dy;
    let total = bounding_circle_radius(&o.geometry);
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        }
    } else {
        actual
    }
}

pub(crate) fn boundary_distance_2d_at(list: &ObjectList, a: usize, pos: [f32; 3], b: usize) -> f32 {
    let ob = &list.objects[b];
    let dx = ob.position[0] - pos[0];
    let dy = ob.position[1] - pos[1];
    let actual = dx * dx + dy * dy;
    let total =
        bounding_circle_radius(&list.objects[a].geometry) + bounding_circle_radius(&ob.geometry);
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        }
    } else {
        actual
    }
}

pub(crate) fn boundary_distance_2d_from(
    list: &ObjectList,
    pos: [f32; 3],
    b: usize,
    max_dist_sqr: f32,
) -> (bool, f32) {
    let ob = &list.objects[b];
    let dx = ob.position[0] - pos[0];
    let dy = ob.position[1] - pos[1];
    let actual = dx * dx + dy * dy;
    let total = bounding_circle_radius(&ob.geometry);
    let mut dist_sqr = actual;
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        dist_sqr = if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        };
    }
    (dist_sqr < max_dist_sqr, dist_sqr)
}

pub(crate) fn boundary_distance_3d_from(
    list: &ObjectList,
    pos: [f32; 3],
    b: usize,
    max_dist_sqr: f32,
) -> (bool, f32) {
    let ob = &list.objects[b];
    let z_delta = if GEOMETRY_NAMES[ob.geometry.geometry_type] == "SPHERE" {
        0.0
    } else {
        ob.geometry.height * 0.5
    };
    let dx = ob.position[0] - pos[0];
    let dy = ob.position[1] - pos[1];
    let dz = (ob.position[2] + z_delta) - pos[2];
    let actual = dx * dx + dy * dy + dz * dz;
    let total = bounding_sphere_radius(&ob.geometry);
    let mut dist_sqr = actual;
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        dist_sqr = if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        };
    }
    (dist_sqr < max_dist_sqr, dist_sqr)
}

/// `distCalcProc_CenterAndCenter_2D`'s squared distance, as
/// `getDistanceSquared` measures it with no limit.
pub(crate) fn center_distance_sqr_2d(list: &ObjectList, a: usize, b: usize) -> f32 {
    let (pa, pb) = (list.objects[a].position, list.objects[b].position);
    let (dx, dy) = (pb[0] - pa[0], pb[1] - pa[1]);
    dx * dx + dy * dy
}

/// `distCalcProc_CenterAndCenter_3D` (0x51ac80), which every
/// `getDistanceSquared` and range query measuring `FROM_CENTER_3D` calls:
/// the squares summed z first, `(dz² + dy²) + dx²`, not the source's
/// `x² + y² + z²`; the grouping decides the low bit.
pub(crate) fn center_distance_sqr_3d_between(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    (dz * dz + dy * dy) + dx * dx
}

/// `DistanceCalculationType`, as far as the queries below measure.
#[derive(Clone, Copy)]
pub(crate) enum DistanceCalc {
    BoundingSphere2d,
    BoundingSphere3d,
    /// `FROM_CENTER_2D`, from a position.
    Center2d,
    /// `FROM_CENTER_3D`.
    Center3d,
}

/// `getClosestObjects` from an object: the cells are searched radius by
/// radius from the object's, each cell's objects front first and each
/// object once, and an object within range the filters allow is taken.
/// Into an iterator (`all`) every such object goes, in the order found;
/// otherwise one nearer than the best so far (at first the range)
/// becomes the best, and once one is found the search ends with its
/// radius, so the last one taken is the closest.
fn closest_objects(
    list: &ObjectList,
    object: usize,
    max_dist: f32,
    dc: DistanceCalc,
    all: bool,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    let pos = list.objects[object].position;
    closest_objects_from(list, Some(object), pos, max_dist, dc, all, allow)
}

/// [`closest_objects`] from an object or (with none) a position.
fn closest_objects_from(
    list: &ObjectList,
    object: Option<usize>,
    pos: [f32; 3],
    max_dist: f32,
    dc: DistanceCalc,
    all: bool,
    mut allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    let pm = &list.partition;
    let mut found = Vec::new();
    pm.gco_flags.begin();
    // A partition not yet initialized has no cells to search.
    if pm.radius_vec.is_empty() {
        return Ok(found);
    }
    pm.gco_flags.cover(list.objects.len());
    let measure = Measure::new(list, object, pos, dc);
    let (center_x, center_y) = pm.world_to_cell(pos[0], pos[1]);
    let mut max_radius = pm.max_gco_radius;
    if max_dist < HUGE_DIST {
        max_radius = max_radius.min(pm.world_to_cell_dist(max_dist));
    }
    let mut scan = Scan {
        found: &mut found,
        closest_dist_sqr: max_dist * max_dist,
        limit: max_radius,
        all,
    };
    if pm.offset_order.fits(pm) {
        // The occupied cells, radius band by radius band, in the order
        // the offsets below would reach them.
        // A search for the closest goes out a band at a time, as it may
        // stop at the first radius with a find.
        let (mut scratch, mut cells) = (Vec::new(), Vec::new());
        let mut low = 0;
        'bands: while low <= scan.limit {
            let high = if all {
                scan.limit
            } else {
                (low * 2 + 3).min(scan.limit)
            };
            pm.offset_order.occupied_cells(
                pm,
                [center_x, center_y],
                [low, high],
                &mut scratch,
                &mut cells,
            );
            for &(radius, cell) in &cells {
                if radius > scan.limit {
                    break 'bands;
                }
                scan.cell(list, object, cell as usize, radius, &measure, &mut allow)?;
            }
            low = high + 1;
        }
    } else {
        let mut radius = 0;
        while radius <= scan.limit {
            for &[x, y] in &pm.radius_vec[radius as usize] {
                let Some(cell) = pm.cell_at(center_x + x, center_y + y) else {
                    continue;
                };
                if pm.may_be_occupied(cell) {
                    scan.cell(list, object, cell, radius, &measure, &mut allow)?;
                }
            }
            radius += 1;
        }
    }
    Ok(found)
}

/// What a search has found so far, and how far it still looks.
struct Scan<'a> {
    found: &'a mut Vec<usize>,
    /// The best distance so far, at first the range's.
    closest_dist_sqr: f32,
    /// The last radius searched: once one is found, its own.
    limit: i32,
    all: bool,
}

impl Scan<'_> {
    /// One cell's objects, front first, each object once: one within
    /// range the filters allow is taken.
    fn cell(
        &mut self,
        list: &ObjectList,
        object: Option<usize>,
        cell: usize,
        radius: i32,
        measure: &Measure,
        allow: &mut impl FnMut(usize) -> io::Result<bool>,
    ) -> io::Result<()> {
        let pm = &list.partition;
        for &other in pm.cells[cell].cois.iter().rev() {
            if Some(other) == object || !pm.gco_flags.visit(other) {
                continue;
            }
            let dist_sqr = measure.dist_sqr(&list.objects[other]);
            // Not `>=`: a NaN distance is not within range.
            let within = dist_sqr < self.closest_dist_sqr;
            if !within || !allow(other)? {
                continue;
            }
            if !self.all {
                if self.found.is_empty() {
                    self.limit = radius;
                }
                self.closest_dist_sqr = dist_sqr;
            }
            self.found.push(other);
        }
        Ok(())
    }
}

/// Port-only: the radius of each offset of [`PartitionManager::radius_vec`].
/// A search reads the offsets radius by radius, and each radius's row by
/// row, x rising: [`PartitionManager::calc_radius_vec`] files them so. A
/// search can then visit only the occupied cells, read off the occupancy
/// bits row by row and put in that same order, instead of walking every
/// offset: the cells it passes over are empty or off the grid, where the
/// walk finds nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OffsetOrder {
    /// The cell grid the table is for.
    dims: [i32; 2],
    /// By offset, at `(x + dims[0] - 1) + (y + dims[1] - 1) * (2 * dims[0] - 1)`:
    /// its radius, `u16::MAX` for one no radius lists.
    radius: Vec<u16>,
    /// By radius, the farthest along either axis an offset of that radius
    /// or a smaller one reaches.
    reach: Vec<i32>,
}

impl OffsetOrder {
    fn new(dims: [i32; 2], radius_vec: &[Vec<[i32; 2]>]) -> Self {
        let width = (2 * dims[0] - 1).max(0);
        let size = (width * (2 * dims[1] - 1).max(0)) as usize;
        if radius_vec.len() >= usize::from(u16::MAX) {
            return Self::default();
        }
        let mut radius = vec![u16::MAX; size];
        let mut reach = Vec::with_capacity(radius_vec.len());
        let mut farthest = 0;
        let mut last = None;
        for (r, offsets) in radius_vec.iter().enumerate() {
            for &[x, y] in offsets {
                let at = (x + dims[0] - 1) + (y + dims[1] - 1) * width;
                // Within a radius the offsets come row by row, x rising,
                // which is the order of their table places.
                debug_assert!(last.is_none_or(|(lr, la)| lr < r || la < at));
                last = Some((r, at));
                radius[at as usize] = r as u16;
                farthest = farthest.max(x.abs()).max(y.abs());
            }
            reach.push(farthest);
        }
        Self {
            dims,
            radius,
            reach,
        }
    }

    /// Whether the table is for the manager's grid and offsets.
    fn fits(&self, pm: &PartitionManager) -> bool {
        self.dims == pm.cell_count
            && !self.reach.is_empty()
            && self.reach.len() == pm.radius_vec.len()
            && pm.occupied.len() == pm.cells.len().div_ceil(64)
    }

    /// Into `cells`, in the search's order: each occupied cell whose offset
    /// from `center` has a radius from `low` to `high`, with its radius.
    /// `scratch` holds them on the way, row by row.
    fn occupied_cells(
        &self,
        pm: &PartitionManager,
        center: [i32; 2],
        [low, high]: [i32; 2],
        scratch: &mut Vec<(u16, u32)>,
        cells: &mut Vec<(i32, u32)>,
    ) {
        scratch.clear();
        cells.clear();
        let [count_x, count_y] = self.dims;
        let reach = self.reach[high as usize];
        let (x0, x1) = (
            (center[0] - reach).max(0),
            (center[0] + reach).min(count_x - 1),
        );
        let (y0, y1) = (
            (center[1] - reach).max(0),
            (center[1] + reach).min(count_y - 1),
        );
        if x0 > x1 || y0 > y1 {
            return;
        }
        let width = 2 * count_x - 1;
        let (low16, high16) = (low as u16, high as u16);
        for y in y0..=y1 {
            let oy = y - center[1] + count_y - 1;
            if oy < 0 || oy >= 2 * count_y - 1 {
                continue;
            }
            let row = (y * count_x) as usize;
            let (first, last) = (row + x0 as usize, row + x1 as usize);
            for word in first / 64..=last / 64 {
                let mut bits = pm.occupied[word];
                if word == first / 64 {
                    bits &= u64::MAX << (first % 64);
                }
                if word == last / 64 {
                    bits &= u64::MAX >> (63 - last % 64);
                }
                while bits != 0 {
                    let cell = word * 64 + bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let ox = (cell - row) as i32 - center[0] + count_x - 1;
                    if ox < 0 || ox >= width {
                        continue;
                    }
                    let radius = self.radius[(ox + oy * width) as usize];
                    if radius != u16::MAX && (low16..=high16).contains(&radius) {
                        scratch.push((radius, cell as u32));
                    }
                }
            }
        }
        // Read row by row, each radius's cells are already in order: a
        // stable counting sort by radius gives the search's.
        let span = usize::from(high16 - low16) + 1;
        let mut starts = vec![0usize; span + 1];
        for &(radius, _) in scratch.iter() {
            starts[usize::from(radius - low16) + 1] += 1;
        }
        for i in 1..=span {
            starts[i] += starts[i - 1];
        }
        cells.resize(scratch.len(), (0, 0));
        for &(radius, cell) in scratch.iter() {
            let slot = &mut starts[usize::from(radius - low16)];
            cells[*slot] = (i32::from(radius), cell);
            *slot += 1;
        }
    }
}

/// A search's distance measure, with what it needs of the searcher worked
/// out once (the filters only read the list, so its position and geometry
/// do not change during the search). The sums are the same, in the same
/// order, as [`boundary_distance_2d`], [`boundary_distance_2d_from`],
/// [`boundary_distance_3d_from`], the center distances and
/// `distCalcProc_BoundaryAndBoundary_3D`: the squared distance between
/// the bounding spheres, each centered its `getZDeltaToCenterPosition`
/// above its position, 0 if they overlap.
enum Measure {
    /// `pos`, and the searcher's bounding circle radius, or none from a
    /// position.
    Boundary2d {
        pos: [f32; 3],
        own: Option<f32>,
    },
    /// `pos` with the searcher's center height (`pos[2]` from a
    /// position), and its bounding sphere radius, or none.
    Boundary3d {
        pos: [f32; 3],
        center_z: f32,
        own: Option<f32>,
    },
    Center2d {
        pos: [f32; 3],
    },
    Center3d {
        pos: [f32; 3],
    },
}

/// `getZDeltaToCenterPosition`: the height of a geometry's center above
/// its position.
fn center_lift(geometry: &oxide_hour_data::thing::GeometryInfo) -> f32 {
    if GEOMETRY_NAMES[geometry.geometry_type] == "SPHERE" {
        0.0
    } else {
        geometry.height * 0.5
    }
}

/// The boundary distances' shrinking of a center distance by the radii:
/// 0 when the shapes meet.
fn shrink(actual: f32, total: f32) -> f32 {
    if total > 0.0 {
        let shrunken = actual.sqrt() - total;
        if shrunken <= 0.0 {
            0.0
        } else {
            shrunken * shrunken
        }
    } else {
        actual
    }
}

impl Measure {
    fn new(list: &ObjectList, object: Option<usize>, pos: [f32; 3], dc: DistanceCalc) -> Self {
        let own = object.map(|o| &list.objects[o].geometry);
        match dc {
            DistanceCalc::BoundingSphere2d => Measure::Boundary2d {
                pos,
                own: own.map(bounding_circle_radius),
            },
            DistanceCalc::BoundingSphere3d => Measure::Boundary3d {
                pos,
                center_z: own.map_or(pos[2], |g| pos[2] + center_lift(g)),
                own: own.map(bounding_sphere_radius),
            },
            DistanceCalc::Center2d => Measure::Center2d { pos },
            DistanceCalc::Center3d => Measure::Center3d { pos },
        }
    }

    #[inline]
    fn dist_sqr(&self, other: &crate::object::Object) -> f32 {
        let o = other.position;
        match *self {
            Measure::Boundary2d { pos, own } => {
                let (dx, dy) = (o[0] - pos[0], o[1] - pos[1]);
                let actual = dx * dx + dy * dy;
                let theirs = bounding_circle_radius(&other.geometry);
                shrink(actual, own.map_or(theirs, |own| own + theirs))
            }
            Measure::Boundary3d { pos, center_z, own } => {
                let (dx, dy) = (o[0] - pos[0], o[1] - pos[1]);
                let dz = (o[2] + center_lift(&other.geometry)) - center_z;
                let actual = dx * dx + dy * dy + dz * dz;
                let theirs = bounding_sphere_radius(&other.geometry);
                shrink(actual, own.map_or(theirs, |own| own + theirs))
            }
            Measure::Center2d { pos } => {
                let (dx, dy) = (o[0] - pos[0], o[1] - pos[1]);
                dx * dx + dy * dy
            }
            Measure::Center3d { pos } => center_distance_sqr_3d_between(pos, o),
        }
    }
}

/// `getClosestObject` from an object, measured `FROM_BOUNDINGSPHERE_2D`.
pub(crate) fn closest_object(
    list: &ObjectList,
    object: usize,
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Option<usize>> {
    let found = closest_objects(
        list,
        object,
        max_dist,
        DistanceCalc::BoundingSphere2d,
        false,
        allow,
    )?;
    Ok(found.last().copied())
}

/// `getClosestObject` from a position, measured `FROM_CENTER_2D`.
pub(crate) fn closest_object_to_position(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Option<usize>> {
    let found = closest_objects_from(
        list,
        None,
        pos,
        max_dist,
        DistanceCalc::Center2d,
        false,
        allow,
    )?;
    Ok(found.last().copied())
}

/// `getClosestObject` from a position, `FROM_BOUNDINGSPHERE_2D`.
pub(crate) fn closest_object_to_position_by_sphere(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Option<usize>> {
    let found = closest_objects_from(
        list,
        None,
        pos,
        max_dist,
        DistanceCalc::BoundingSphere2d,
        false,
        allow,
    )?;
    Ok(found.last().copied())
}

/// The `ITER_FASTEST` order of the objects a search finds:
/// `SimpleObjectIterator::insert` prepends each one (`:73-86`) and
/// `first()` reads from that head (`ObjectIter.h:127-131`), so the
/// iterator yields the search's discovery order reversed.
fn iterator_order(found: Vec<usize>) -> Vec<usize> {
    let mut found = found;
    found.reverse();
    found
}

/// `iterateObjectsInRange` from an object: the objects within range the
/// filters allow, in `ITER_FASTEST` order: the reverse of the order the
/// search finds them.
pub(crate) fn objects_in_range(
    list: &ObjectList,
    object: usize,
    max_dist: f32,
    dc: DistanceCalc,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    Ok(iterator_order(closest_objects(
        list, object, max_dist, dc, true, allow,
    )?))
}

/// `getClosestObject` from an object, measured `FROM_CENTER_2D`.
pub(crate) fn closest_object_by_center(
    list: &ObjectList,
    object: usize,
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Option<usize>> {
    // The search keeps going within the first find's radius and each
    // nearer object replaces the best, so the closest is the last taken.
    let found = closest_objects(list, object, max_dist, DistanceCalc::Center2d, false, allow)?;
    Ok(found.last().copied())
}

/// `getClosestObject` from an object, measured `FROM_CENTER_3D`.
pub(crate) fn closest_object_center_3d(
    list: &ObjectList,
    object: usize,
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Option<usize>> {
    let found = closest_objects(list, object, max_dist, DistanceCalc::Center3d, false, allow)?;
    Ok(found.last().copied())
}

/// `iterateObjectsInRange` from a position, measured `FROM_CENTER_2D`:
/// the objects within range the filters allow, in `ITER_FASTEST` order.
pub(crate) fn objects_in_range_of_position(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    Ok(iterator_order(closest_objects_from(
        list,
        None,
        pos,
        max_dist,
        DistanceCalc::Center2d,
        true,
        allow,
    )?))
}

/// `iterateObjectsInRange` from a position, measured
/// `FROM_BOUNDINGSPHERE_2D`, in `ITER_FASTEST` order.
pub(crate) fn objects_in_range_of_position_2d(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    Ok(iterator_order(closest_objects_from(
        list,
        None,
        pos,
        max_dist,
        DistanceCalc::BoundingSphere2d,
        true,
        allow,
    )?))
}

/// `iterateObjectsInRange` from a position, `FROM_CENTER_2D`,
/// `ITER_SORTED_NEAR_TO_FAR`: the search's `ITER_FASTEST` order sorted by
/// distance with the original's stable mergesort (`SimpleObjectIterator.cpp
/// :153-232`, `<=` at `:201`), so equal distances keep the reversed
/// discovery order.
pub(crate) fn objects_near_to_far_by_center(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    let mut found = objects_in_range_of_position(list, pos, max_dist, allow)?;
    let dist_sqr = |object: usize| {
        let o = list.objects[object].position;
        (o[0] - pos[0]).powi(2) + (o[1] - pos[1]).powi(2)
    };
    found.sort_by(|&a, &b| dist_sqr(a).total_cmp(&dist_sqr(b)));
    Ok(found)
}

/// `iterateObjectsInRange` from a position, `FROM_CENTER_3D`,
/// `ITER_SORTED_NEAR_TO_FAR`, with the original's stable ties.
pub(crate) fn objects_near_to_far_by_center_3d(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    let mut found = closest_objects_from(
        list,
        None,
        pos,
        max_dist,
        DistanceCalc::Center3d,
        true,
        allow,
    )?;
    found.reverse();
    let dist_sqr = |object: usize| {
        let o = list.objects[object].position;
        (o[0] - pos[0]).powi(2) + (o[1] - pos[1]).powi(2) + (o[2] - pos[2]).powi(2)
    };
    found.sort_by(|&a, &b| dist_sqr(a).total_cmp(&dist_sqr(b)));
    Ok(found)
}

/// `iterateObjectsInRange` from a position, measured
/// `FROM_BOUNDINGSPHERE_2D`, `ITER_SORTED_NEAR_TO_FAR`: the objects within
/// range the filters allow, sorted by the squared boundary distance the
/// search measured.
pub(crate) fn objects_near_to_far_by_sphere(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    let mut found = objects_in_range_of_position_2d(list, pos, max_dist, allow)?;
    found.sort_by(|&a, &b| {
        boundary_distance_2d_to_position(list, a, pos)
            .total_cmp(&boundary_distance_2d_to_position(list, b, pos))
    });
    Ok(found)
}

/// `getClosestObject` from a position, measured
/// `FROM_BOUNDINGSPHERE_2D`.
pub(crate) fn closest_object_to_position_2d(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Option<usize>> {
    let found = closest_objects_from(
        list,
        None,
        pos,
        max_dist,
        DistanceCalc::BoundingSphere2d,
        false,
        allow,
    )?;
    Ok(found.last().copied())
}

/// `iterateObjectsInRange` from a position, measured
/// `FROM_BOUNDINGSPHERE_3D`, in `ITER_FASTEST` order.
pub(crate) fn objects_in_range_of_position_3d(
    list: &ObjectList,
    pos: [f32; 3],
    max_dist: f32,
    allow: impl FnMut(usize) -> io::Result<bool>,
) -> io::Result<Vec<usize>> {
    Ok(iterator_order(closest_objects_from(
        list,
        None,
        pos,
        max_dist,
        DistanceCalc::BoundingSphere3d,
        true,
        allow,
    )?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid of `dims` cells of size 10, each occupied with odds of one in
    /// `sparse`, from a little generator seeded with `seed`.
    fn order_grid(dims: [i32; 2], sparse: u32, seed: u32) -> PartitionManager {
        let mut pm = PartitionManager {
            cell_size: 10.0,
            cell_size_inv: 0.1,
            cell_count: dims,
            cells: vec![PartitionCell::new(0.0, 0.0); (dims[0] * dims[1]) as usize],
            ..PartitionManager::default()
        };
        let mut state = seed;
        for (i, cell) in pm.cells.iter_mut().enumerate() {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (state >> 16).is_multiple_of(sparse) {
                cell.cois.push(i);
            }
        }
        pm.rebuild_occupied();
        pm.calc_radius_vec();
        pm
    }

    /// The occupied cells the offsets' walk reaches out to `limit`, with
    /// their radii, in its order.
    fn walked(pm: &PartitionManager, center: [i32; 2], limit: i32) -> Vec<(i32, u32)> {
        let mut out = Vec::new();
        for radius in 0..=limit {
            for &[x, y] in &pm.radius_vec[radius as usize] {
                if let Some(cell) = pm.cell_at(center[0] + x, center[1] + y) {
                    if pm.may_be_occupied(cell) {
                        out.push((radius, cell as u32));
                    }
                }
            }
        }
        out
    }

    /// The same from [`OffsetOrder`], a band at a time as a search for the
    /// closest reads them, or all at once.
    fn ordered(
        pm: &PartitionManager,
        center: [i32; 2],
        limit: i32,
        banded: bool,
    ) -> Vec<(i32, u32)> {
        let (mut scratch, mut cells, mut out) = (Vec::new(), Vec::new(), Vec::new());
        let mut low = 0;
        while low <= limit {
            let high = if banded {
                (low * 2 + 3).min(limit)
            } else {
                limit
            };
            pm.offset_order
                .occupied_cells(pm, center, [low, high], &mut scratch, &mut cells);
            out.extend_from_slice(&cells);
            low = high + 1;
        }
        out
    }

    #[test]
    fn the_occupied_cells_come_in_the_offsets_walk_order() {
        for (dims, sparse, seed) in [
            ([37, 23], 3, 1),
            ([37, 23], 40, 2),
            ([70, 5], 2, 3),
            ([5, 70], 7, 4),
            ([1, 1], 1, 5),
            ([130, 97], 25, 6),
            ([64, 64], 1, 7),
        ] {
            let pm = order_grid(dims, sparse, seed);
            assert!(pm.offset_order.fits(&pm));
            let [cx, cy] = dims;
            for center in [
                [0, 0],
                [cx / 2, cy / 2],
                [cx - 1, cy - 1],
                [cx / 3, cy - 1],
                [-3, cy / 2],
                [cx + 4, -2],
                [cx / 2, cy + 1],
            ] {
                for limit in [-1, 0, 1, 2, 3, 4, 7, 12, 30, pm.max_gco_radius] {
                    let limit = limit.min(pm.max_gco_radius);
                    let walk = walked(&pm, center, limit);
                    assert_eq!(
                        ordered(&pm, center, limit, true),
                        walk,
                        "{dims:?} {center:?} {limit}"
                    );
                    assert_eq!(
                        ordered(&pm, center, limit, false),
                        walk,
                        "{dims:?} {center:?} {limit}"
                    );
                }
            }
        }
    }

    #[test]
    fn center_distance_3d_sums_the_squares_z_first() {
        // Retail's `(dz² + dy²) + dx²` (0x51ac80); the source's
        // `x² + y² + z²` gives 0x4AF6D445. In the ShockWave w1 replay an A10's
        // dive distance at frame 12992 was one ulp off this way, which moved
        // its strafe point and the Vulcan shell's orientation.
        let a = [2606.3718, 3154.8933, 375.43835];
        let b = [113.38991, 3343.0603, 1731.0682];
        assert_eq!(center_distance_sqr_3d_between(a, b).to_bits(), 0x4AF6_D444);
        assert_eq!(center_distance_sqr_3d_between(b, a).to_bits(), 0x4AF6_D444);
    }

    #[test]
    fn a_search_inside_a_filter_hides_what_it_met_from_the_outer_one() {
        // Stock crafted n1, frame 11240: terrorist 2021's hunt scan asked
        // PossibleToAttack about a structure, whose contact-weapon range
        // test ran `iteratePotentialCollisions` (11 units round the
        // terrorist). That search counted the shared `theIterFlag` up and
        // marked the unit 2769 beside it; the scan then skipped 2769 as
        // done and took supply truck 695, far away.
        let flags = GcoFlags::default();
        flags.begin();
        assert!(flags.visit(610));
        flags.begin(); // the filter's own search
        assert!(flags.visit(2769));
        assert!(flags.visit(610));
        // Back in the outer search, under the inner search's flag.
        assert!(!flags.visit(2769));
        assert!(!flags.visit(610));
        flags.begin();
        assert!(flags.visit(2769));
        // A new object's data starts with a done flag of 0.
        flags.reset(2769);
        assert!(flags.visit(2769));
    }

    #[test]
    fn real_to_int_ceil_keeps_the_almost_one_rounding() {
        // `fast_float_ceil` adds the largest float below one and truncates;
        // exact positive values in this range round to the next integer.
        assert_eq!(real_to_int_ceil(20.0), 21);
        assert_eq!(real_to_int_ceil(0.0), 0);
        assert_eq!(real_to_int_ceil(30.0), 31);
    }
}
