// Based on EA's AIPathfind.cpp and .h, AIUpdate.cpp, Locomotor.cpp,
// GameLogic.cpp, W3DTerrainLogic.cpp, InactiveBody.cpp and Thing.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The pathfinder's ground cells: `Pathfinder::newMap` classifies them
//! from the terrain, then each structure placed marks the cells under it
//! as obstacles and closes off the pinched cells around it. A new game
//! asks them which locomotor an AI module starts with. The cells' zones
//! are in [`zone`], and the search for a path in [`search`]. Removing a
//! wall piece takes its cells and what stood on them down; other
//! obstacles' layers are not ported. Units claim the cells around their
//! goals, as idle units do once their AI first updates, and stand on the
//! cells around their positions.
pub mod destination;
pub mod follow;
pub mod layer;
pub mod path;
pub mod search;
pub mod zone;

use crate::game_logic::is_kind_of;
use crate::logic_crc::CrcDebug;
use crate::minefield::bounding_circle_radius;
use crate::module::{AiState, ModuleState};
use crate::object::{
    layer_for_destination, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
    LAYER_WALL,
};
use crate::partition::{real_to_int_ceil, real_to_int_floor};
use crate::physics::{is_doing_ground_movement, DISABLED_UNMANNED};
use crate::terrain::{ground_height, Bridge, Terrain};
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use iron_dunes_formats::ini::XferCrc;
use iron_dunes_map::map_object::MAP_XY_FACTOR;
use std::io;
use zone::{ZoneManager, UNINITIALIZED_ZONE};

/// `PATHFIND_CELL_SIZE_F`.
pub const PATHFIND_CELL_SIZE_F: f32 = 10.0;

/// `1/PATHFIND_CELL_SIZE_F`: the compiler folds the pathfinder's constant
/// divides by the cell size into a multiply by `0x948c0c` (`0x3DCCCCCD`).
pub(crate) const INV_PATHFIND_CELL_SIZE_F: f32 = 0.1;

/// `CELL_INFOS_TO_ALLOCATE`: the pool of `PathfindCellInfo`s, which
/// obstacle cells hold one of.
pub const CELL_INFOS_TO_ALLOCATE: usize = 30_000;

/// `s_infoArray` and `s_firstFree`: which cell each pooled
/// `PathfindCellInfo` belongs to, and the free ones. A cell's live info is
/// kept in the cell; a free slot keeps what its info held when it was
/// released (`releaseACellInfo` changes nothing but the free list's link,
/// `m_pathParent`), since a stale link may still reach it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InfoPool {
    /// `m_cell` of each slot: the cell that last took it.
    pub cell: Vec<Link>,
    /// `m_isFree` of each slot.
    pub free: Vec<bool>,
    /// A free slot's info as it was released.
    pub released: Vec<CellInfo>,
    /// `s_firstFree`.
    pub first_free: Link,
    /// Each slot's free-list link, apart from the infos.
    pub next_free: NextFree,
}

/// Each slot's free-list link (its released info's `m_pathParent`), kept
/// apart from the infos so that a take follows the free list through a
/// small array, not the infos' scattered memory (port-only). Derived:
/// rebuilt from the released infos whenever it does not cover them,
/// emptied by a snapshot's save or load, and two pools compare equal
/// whatever it holds.
#[derive(Clone, Default)]
pub struct NextFree(pub(crate) Vec<Link>);

impl PartialEq for NextFree {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for NextFree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NextFree")
    }
}

impl InfoPool {
    /// `allocateCellInfos`: every slot free, each linking the next.
    fn ready(&mut self) {
        if !self.cell.is_empty() {
            return;
        }
        let n = CELL_INFOS_TO_ALLOCATE;
        self.cell = vec![Link::NONE; n];
        self.free = vec![true; n];
        self.released = (0..n)
            .map(|i| CellInfo {
                slot: i as u16,
                path_parent: if i + 1 < n {
                    Link::to(i + 1)
                } else {
                    Link::NONE
                },
                ..CellInfo::default()
            })
            .collect();
        self.first_free = Link::to(0);
    }

    /// `getACellInfo`: the first free slot, for `cell`.
    pub fn take(&mut self, cell: usize) -> Option<CellInfo> {
        self.ready();
        let slot = self.first_free.get()?;
        if self.next_free.0.len() != self.released.len() {
            self.next_free.0 = self.released.iter().map(|i| i.path_parent).collect();
        }
        let next = self.next_free.0[slot];
        debug_assert_eq!(
            next, self.released[slot].path_parent,
            "the free list's next"
        );
        self.first_free = next;
        self.free[slot] = false;
        self.cell[slot] = Link::to(cell);
        Some(CellInfo {
            slot: slot as u16,
            ..CellInfo::default()
        })
    }

    /// `releaseACellInfo`: the slot heads the free list, keeping the
    /// rest of what it held.
    fn give_back(&mut self, mut info: CellInfo) {
        let slot = usize::from(info.slot);
        info.path_parent = self.first_free;
        if let Some(link) = self.next_free.0.get_mut(slot) {
            *link = info.path_parent;
        }
        self.released[slot] = info;
        self.free[slot] = true;
        self.first_free = Link::to(slot);
    }
}

/// `BODY_RUBBLE`.
const BODY_RUBBLE: u8 = 3;

/// `PathfindCell::CellType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum CellType {
    #[default]
    Clear = 0,
    Water = 1,
    Cliff = 2,
    Rubble = 3,
    Obstacle = 4,
    BridgeImpassable = 5,
    Impassable = 6,
}

/// A cell link of [`CellInfo`]'s lists and path: the linked cell's index,
/// or none. Port-only representation of an `Option<usize>` in four bytes
/// (a saved index is 32 bits anyway), which keeps the map's cells smaller
/// for the searches that walk them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link(u32);

impl Default for Link {
    fn default() -> Self {
        Self::NONE
    }
}

impl Link {
    pub const NONE: Self = Self(u32::MAX);

    /// A map has far fewer cells than 32 bits count.
    #[inline]
    pub fn to(at: usize) -> Self {
        debug_assert!(at < u32::MAX as usize, "cell index {at}");
        Self(at as u32)
    }

    #[inline]
    pub fn get(self) -> Option<usize> {
        (self.0 != u32::MAX).then_some(self.0 as usize)
    }

    #[inline]
    pub fn is_some(self) -> bool {
        self.0 != u32::MAX
    }
}

impl From<Option<usize>> for Link {
    #[inline]
    fn from(at: Option<usize>) -> Self {
        at.map_or(Self::NONE, Self::to)
    }
}

/// Saved as the `Option<usize>` it stands for.
impl crate::sx::Sx for Link {
    fn sx(&mut self, x: &mut dyn iron_dunes_core::xfer::Xfer) -> std::io::Result<()> {
        let mut at = self.get();
        crate::sx::Sx::sx(&mut at, x)?;
        *self = Self::from(at);
        Ok(())
    }
}

impl crate::sx::Blank for Link {
    fn blank() -> Self {
        Self::NONE
    }
}

/// `PathfindCellInfo`: an obstacle's, the units' goals and positions,
/// and a search's lists and costs. The lists and the path's parent link
/// infos by their slot in the pool ([`InfoPool`]), as the original's
/// `PathfindCellInfo` pointers do, so a link left behind by a search that
/// ran out of infos reaches whatever the slot holds now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellInfo {
    /// The info's slot in the pool (`this - s_infoArray`).
    pub slot: u16,
    pub obstacle: ObjectId,
    pub obstacle_is_fence: bool,
    /// `CAN_SEE_THROUGH_STRUCTURE`.
    pub obstacle_is_transparent: bool,
    pub goal_unit: ObjectId,
    pub pos_unit: ObjectId,
    pub goal_aircraft: ObjectId,
    pub next_open: Link,
    pub prev_open: Link,
    pub path_parent: Link,
    /// `m_costSoFar` and `m_totalCost` are `UnsignedShort`: a search's
    /// costs are summed wide but stored wrapped to 16 bits, so a cell
    /// past 65535 sorts to the front of the open list.
    pub cost_so_far: u16,
    pub total_cost: u16,
    pub open: bool,
    pub closed: bool,
    pub blocked_by_ally: bool,
}

/// `PathfindCell::CellFlags`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum CellFlags {
    #[default]
    NoUnits = 0x00,
    UnitGoal = 0x01,
    UnitPresentMoving = 0x02,
    UnitPresentFixed = 0x03,
    UnitGoalOtherMoving = 0x05,
}

/// `PathfindCell`, as far as the map's classification and the units'
/// goals go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PathfindCell {
    pub kind: CellType,
    pub pinched: bool,
    pub flags: CellFlags,
    pub aircraft_goal: bool,
    /// `m_zone`.
    pub zone: u16,
    /// `m_connectsToLayer`: the layer a cell at a bridge's end leads to
    /// (`LAYER_INVALID` for none).
    pub connect_layer: u8,
    /// The cell's info, from the pool.
    pub info: Option<CellInfo>,
    /// The cell's own obstacle and `m_blockedByAlly`.
    pub own: CellOwn,
    /// A search's `checkForMovement` answer for the cell (ground cells
    /// only; see [`search::MovementMemo`]).
    pub(crate) movement: MovementSlot,
}

/// A ground cell's remembered `checkForMovement` answer and the search
/// generation it was given in (0 for none). Derived data of one search:
/// never saved, and two cells compare equal whatever it holds.
#[derive(Clone, Copy, Default)]
pub(crate) struct MovementSlot {
    pub(crate) stamp: u32,
    pub(crate) passes: bool,
    /// The search's line-walk verdict for the cell, given in the same
    /// generation (see [`search::LINE_UNKNOWN`]).
    pub(crate) line: u8,
    pub(crate) movement: search::Movement,
}

impl PartialEq for MovementSlot {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for MovementSlot {}

impl std::fmt::Debug for MovementSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MovementSlot")
    }
}

impl PathfindCell {
    /// `getGoalUnit`.
    pub fn goal_unit(&self) -> ObjectId {
        self.info.map_or(INVALID_ID, |i| i.goal_unit)
    }

    /// `getObstacleID`: the cell's own with the crash-fixed pathfinding
    /// (`fixed`), else its info's.
    pub fn obstacle_id(&self, fixed: bool) -> ObjectId {
        if fixed {
            return self.own.obstacle();
        }
        self.info.map_or(INVALID_ID, |i| i.obstacle)
    }

    /// `isObstacleFence`, as [`Self::obstacle_id`] chooses.
    pub fn is_obstacle_fence(&self, fixed: bool) -> bool {
        if fixed {
            return self.own.is_fence();
        }
        self.info.is_some_and(|i| i.obstacle_is_fence)
    }

    /// `isObstacleTransparent`, as [`Self::obstacle_id`] chooses.
    pub fn is_obstacle_transparent(&self, fixed: bool) -> bool {
        if fixed {
            return self.own.is_transparent();
        }
        self.info.is_some_and(|i| i.obstacle_is_transparent)
    }

    /// `isObstructionInvalid`: an obstacle that got no info, which the
    /// failover's cleanup clears.
    fn is_obstruction_invalid(&self) -> bool {
        self.own.obstacle() != INVALID_ID
            && self.info.is_none()
            && matches!(self.kind, CellType::Obstacle | CellType::Impassable)
    }

    /// `clearObstruction`.
    fn clear_obstruction(&mut self) {
        self.kind = CellType::Clear;
        self.own.set_obstacle(INVALID_ID, false, false);
    }
}

/// The cell's own `m_obstacleID`, `m_obstacleIsFence`,
/// `m_obstacleIsTransparent` and `m_blockedByAlly`. The community build
/// (`RETAIL_COMPATIBLE_PATHFINDING_ALLOCATION`) keeps an obstacle in the
/// cell's info as retail does, but also always in the cell, info or not,
/// so the crash-fixed pathfinding it switches to can read them from the
/// cell (community `PathfindCell.cpp:340-480`). Kept in bytes so the cell
/// stays 64 bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CellOwn {
    obstacle: [u8; 4],
    bits: u8,
}

const OWN_FENCE: u8 = 1;
const OWN_TRANSPARENT: u8 = 2;
const OWN_BLOCKED_BY_ALLY: u8 = 4;

impl CellOwn {
    pub fn obstacle(&self) -> ObjectId {
        ObjectId::from_le_bytes(self.obstacle)
    }

    pub fn is_fence(&self) -> bool {
        self.bits & OWN_FENCE != 0
    }

    pub fn is_transparent(&self) -> bool {
        self.bits & OWN_TRANSPARENT != 0
    }

    pub fn blocked_by_ally(&self) -> bool {
        self.bits & OWN_BLOCKED_BY_ALLY != 0
    }

    pub(crate) fn set_obstacle(&mut self, id: ObjectId, fence: bool, transparent: bool) {
        self.obstacle = id.to_le_bytes();
        self.bits &= OWN_BLOCKED_BY_ALLY;
        if fence {
            self.bits |= OWN_FENCE;
        }
        if transparent {
            self.bits |= OWN_TRANSPARENT;
        }
    }

    pub(crate) fn set_blocked_by_ally(&mut self, blocked: bool) {
        self.bits &= !OWN_BLOCKED_BY_ALLY;
        if blocked {
            self.bits |= OWN_BLOCKED_BY_ALLY;
        }
    }

    /// The bytes a snapshot keeps.
    pub(crate) fn bytes(&mut self) -> (&mut [u8; 4], &mut u8) {
        (&mut self.obstacle, &mut self.bits)
    }
}

/// `s_useFixedPathfinding` and `s_forceCleanCells`: the community build's
/// switch from retail's pathfinding to its crash-fixed one, the first
/// time a search reaches a state where retail would dereference a cell
/// without an info. The switch is never undone until the next map
/// (`Pathfinder::reset`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Failover {
    /// `s_useFixedPathfinding`.
    pub use_fixed: bool,
    /// `s_forceCleanCells`: a released list found a cell without an
    /// info, and the cells are to be cleaned once the list is let go.
    pub force_clean: bool,
    /// The cleanup ran this frame, and the frame's end announces it.
    /// Never set between frames.
    pub announce: bool,
}

/// The last cell of each cost on the sorted open list, and the cost each
/// cell went on it at. `putOnSortedOpenList` walks the list to the first
/// cell that costs more and puts the new cell before it, so the list stays
/// in order of cost and, within a cost, of arrival: the new cell follows
/// the last cell of the greatest cost not above its own, which this finds
/// without the walk. Derived data, so two pathfinders compare equal
/// whatever it holds.
///
/// The runs describe the list only while it holds just the cells put on
/// it since the last clear. A search that ran out of cell infos leaves
/// its lists' cells flagged and linked, and removing such a cell from a
/// later search's open list joins its old neighbours to that list, as
/// `removeFromOpenList` does; from then until the next clear the list's
/// place for a cell is found by the original's walk.
#[derive(Clone, Default)]
pub struct OpenRuns {
    /// Each cost's last cell (`NO_CELL` for none), by cost.
    last: Vec<u32>,
    /// One bit for each cost that has cells on the list.
    present: Vec<u64>,
    /// The cost each cell went on the list at, by cell.
    key: Vec<u16>,
    /// The clear each cell last went on the list after, by cell.
    epoch: Vec<u32>,
    /// The clears so far.
    clears: u32,
    /// Some cell left the list that was not put on it since the last
    /// clear, so the runs no longer describe it.
    stale: bool,
    /// How many costs have cells on the list.
    costs: usize,
    /// How many cells are on the list.
    len: usize,
}

const NO_CELL: u32 = u32::MAX;

impl PartialEq for OpenRuns {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for OpenRuns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OpenRuns")
    }
}

impl OpenRuns {
    /// No cells on the list.
    pub(crate) fn clear(&mut self) {
        self.clears = self.clears.wrapping_add(1);
        self.stale = false;
        self.len = 0;
        if self.costs == 0 {
            return;
        }
        self.costs = 0;
        for (word, bits) in self.present.iter_mut().enumerate() {
            let mut b = *bits;
            while b != 0 {
                let bit = b.trailing_zeros() as usize;
                self.last[word * 64 + bit] = NO_CELL;
                b &= b - 1;
            }
            *bits = 0;
        }
    }

    /// The cell a new one costing `cost` follows: the last cell of the
    /// greatest cost not above it, none for the head of the list.
    pub(crate) fn after(&self, cost: u16) -> Option<usize> {
        if self.present.is_empty() {
            return None;
        }
        let mut word = usize::from(cost) / 64;
        let mut bits = self.present[word] & (u64::MAX >> (63 - usize::from(cost) % 64));
        loop {
            if bits != 0 {
                let k = word * 64 + 63 - bits.leading_zeros() as usize;
                return Some(self.last[k] as usize);
            }
            if word == 0 {
                return None;
            }
            word -= 1;
            bits = self.present[word];
        }
    }

    /// Whether the runs no longer describe the list (see the type).
    pub(crate) fn stale(&self) -> bool {
        self.stale
    }

    /// The cells on the list, while the runs describe it.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Whether `at` went on the list since the last clear.
    pub(crate) fn current(&self, at: usize) -> bool {
        self.epoch.get(at) == Some(&self.clears.wrapping_add(1))
    }

    /// The runs no longer describe the list.
    pub(crate) fn mark_stale(&mut self) {
        self.stale = true;
    }

    /// `at` is now the last cell costing `cost`.
    pub(crate) fn insert(&mut self, at: usize, cost: u16) {
        if self.last.is_empty() {
            self.last = vec![NO_CELL; 1 << 16];
            self.present = vec![0; (1 << 16) / 64];
        }
        if self.key.len() <= at {
            self.key.resize(at + 1, 0);
            self.epoch.resize(at + 1, 0);
        }
        self.key[at] = cost;
        self.epoch[at] = self.clears.wrapping_add(1);
        self.len += 1;
        let k = usize::from(cost);
        self.last[k] = at as u32;
        let bit = 1 << (k % 64);
        if self.present[k / 64] & bit == 0 {
            self.present[k / 64] |= bit;
            self.costs += 1;
        }
    }

    /// `at` leaves the list, `prev` the cell before it there.
    pub(crate) fn remove(&mut self, at: usize, prev: Option<usize>) {
        if self.stale {
            return;
        }
        if self.epoch.get(at) != Some(&self.clears.wrapping_add(1)) {
            self.stale = true;
            return;
        }
        self.len -= 1;
        let cost = self.key[at];
        let k = usize::from(cost);
        if self.last.get(k) != Some(&(at as u32)) {
            return;
        }
        match prev.filter(|&p| self.key.get(p) == Some(&cost)) {
            Some(p) => self.last[k] = p as u32,
            None => {
                self.last[k] = NO_CELL;
                self.present[k / 64] &= !(1 << (k % 64));
                self.costs -= 1;
            }
        }
    }
}

/// The pathfinder's ground layer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pathfinder {
    /// `m_extent.hi`, inclusive; the low corner is the origin.
    pub extent_hi: [i32; 2],
    /// `m_map`, a column of `extent_hi[1] + 1` cells for each x.
    pub cells: Vec<PathfindCell>,
    /// `m_isMapReady`.
    pub map_ready: bool,
    /// Why `newMap` could not classify the cells, which are then unknown.
    pub unknown: Option<String>,
    /// The cell infos in use.
    pub infos_in_use: usize,
    /// `PathfindCellInfo`'s pool.
    pub pool: InfoPool,
    /// `m_zoneManager`.
    pub zones: ZoneManager,
    /// `m_logicalExtent`'s low and high cells, which each update of the
    /// queue that finds paths sets from the terrain's extent; zero until
    /// then.
    pub logical_extent: [[i32; 2]; 2],
    /// `m_queuedPathfindRequests`, from head to tail: the live requests
    /// occupy ring slots `queue_head`, `queue_head + 1`, ... modulo 512. A
    /// slot taken from the head is cleared to `INVALID_ID`, so every other
    /// slot is invalid.
    pub queue: Vec<ObjectId>,
    /// `m_queuePRHead`: the ring slot of the first live request. Taken
    /// requests leave it, so the value counts dequeues modulo 512 and is
    /// snapshotted even when the queue is empty.
    pub queue_head: i32,
    /// A search's `m_openList` and `m_closedList` heads, and whether it
    /// is tunneling out of cells the unit cannot stand on.
    pub open_list: Option<usize>,
    pub closed_list: Option<usize>,
    /// Where each cost's cells end on the open list, so a cell is put in
    /// its sorted place without walking the list.
    pub open_runs: OpenRuns,
    /// The search's `checkForMovement` answers, by ground cell.
    pub movement_memo: search::MovementMemo,
    pub is_tunneling: bool,
    /// `m_moveAlliesDepth`: how deep `moveAllies` has called itself.
    pub move_allies_depth: i32,
    /// The start of `getMoveAwayFromPath`, a cell whose info holds the
    /// indexes of the cell the search starts from, which for a unit
    /// between cells is not its own.
    pub start_alias: Option<(usize, [i32; 2])>,
    /// `m_ignoreObstacleID`, which `computePath` sets to the unit's
    /// ignored obstacle for its search.
    pub ignore_obstacle: ObjectId,
    /// `m_cumulativeCellsAllocated`: the cells the searches gave back
    /// this frame.
    pub cumulative_cells_allocated: i32,
    /// `m_wallPieces`.
    pub wall_pieces: Vec<crate::object::ObjectId>,
    /// `m_wallHeight`.
    pub wall_height: f32,
    /// `m_layers`, by `PathfindLayerEnum`.
    pub layers: [layer::PathfindLayer; layer::LAYER_LAST + 1],
    /// Whether the crash-fixed pathfinding has taken over.
    pub failover: Failover,
}

/// `PATHFIND_QUEUE_LEN`: the ring of requests holds one fewer.
pub const PATHFIND_QUEUE_LEN: usize = 512;

/// `MAX_WALL_PIECES`.
const MAX_WALL_PIECES: usize = 128;

/// What an object's footprint needs.
struct Footprint {
    id: ObjectId,
    position: [f32; 3],
    angle: f32,
    geometry_type: &'static str,
    major_radius: f32,
    minor_radius: f32,
    is_rubble: bool,
    is_transparent: bool,
}

/// `validLocomotorSurfacesForCellType`.
pub fn valid_surfaces_for_cell_type(kind: CellType) -> u32 {
    let air = surface!("AIR");
    match kind {
        CellType::Obstacle | CellType::Impassable | CellType::BridgeImpassable => air,
        CellType::Clear => surface!("GROUND") | air,
        CellType::Water => surface!("WATER") | air,
        CellType::Rubble => surface!("RUBBLE") | air,
        CellType::Cliff => surface!("CLIFF") | air,
    }
}

impl Pathfinder {
    /// `getCell` on the ground layer: none outside the extent.
    pub fn cell(&self, x: i32, y: i32) -> Option<&PathfindCell> {
        let [hx, hy] = self.extent_hi;
        (x >= 0 && x <= hx && y >= 0 && y <= hy).then(|| &self.cells[self.at(x, y)])
    }

    fn at(&self, x: i32, y: i32) -> usize {
        (x * (self.extent_hi[1] + 1) + y) as usize
    }

    fn get(&mut self, x: i32, y: i32) -> &mut PathfindCell {
        let at = self.at(x, y);
        &mut self.cells[at]
    }

    /// `Pathfinder::getCell` by layer: which layer's cell holds a place on
    /// the map: the layer's own, unless it has none there or is
    /// impassable, then the ground's.
    fn cell_layer(&self, layer: u8, x: i32, y: i32) -> Option<u8> {
        self.cell(x, y)?;
        if layer > LAYER_GROUND && self.layers[layer as usize].holds_cell(x, y) {
            return Some(layer);
        }
        Some(LAYER_GROUND)
    }

    /// `getCell`: the cell at a place of a layer, its own or the ground's.
    pub(crate) fn cell_on(&self, layer: u8, x: i32, y: i32) -> Option<&PathfindCell> {
        let on = self.cell_layer(layer, x, y)?;
        if on == LAYER_GROUND {
            return self.cell(x, y);
        }
        let layer = &self.layers[on as usize];
        Some(&layer.cells[layer.at(x - layer.origin[0], y - layer.origin[1])])
    }

    /// The cell at a place of a layer that [`Self::cell_layer`] found.
    fn get_on(&mut self, on: u8, x: i32, y: i32) -> &mut PathfindCell {
        if on == LAYER_GROUND {
            return self.get(x, y);
        }
        let layer = &mut self.layers[on as usize];
        let at = layer.at(x - layer.origin[0], y - layer.origin[1]);
        &mut layer.cells[at]
    }

    /// The surfaces `chooseBestLocomotorForPosition` accepts at a point of
    /// the object's layer: `getCell(layer, x, y)` is the layer's own cell
    /// where it has one, so a unit on a bridge reads the bridge's cell, not
    /// the impassable ground beneath (`AIPathfind.cpp:1038-1048`). A cell
    /// off the map counts as clear. `None` before the map is classified,
    /// where the original reads no map at all, or when its cells are
    /// unknown.
    pub fn valid_surfaces_at(&self, layer: u8, x: f32, y: f32) -> Option<u32> {
        if !self.map_ready {
            return None;
        }
        let x = real_to_int_floor(x * INV_PATHFIND_CELL_SIZE_F);
        let y = real_to_int_floor(y * INV_PATHFIND_CELL_SIZE_F);
        let kind = self
            .cell_on(layer, x, y)
            .map_or(CellType::Clear, |c| c.kind);
        Some(valid_surfaces_for_cell_type(kind))
    }

    /// `allocateInfo`: false when the pool is empty.
    fn allocate_info(&mut self, x: i32, y: i32) -> bool {
        self.allocate_info_on(LAYER_GROUND, x, y)
    }

    fn allocate_info_on(&mut self, on: u8, x: i32, y: i32) -> bool {
        if self.get_on(on, x, y).info.is_some() {
            return true;
        }
        // The pool is empty exactly when every info is in use; tests set
        // the count to stand for a nearly empty pool.
        if self.infos_in_use == CELL_INFOS_TO_ALLOCATE {
            return false;
        }
        let cell = self.unified(on, x, y);
        let Some(info) = self.pool.take(cell) else {
            return false;
        };
        self.infos_in_use += 1;
        self.get_on(on, x, y).info = Some(info);
        true
    }

    /// The search's index of the cell at a place of a layer that
    /// [`Self::cell_layer`] found.
    fn unified(&self, on: u8, x: i32, y: i32) -> usize {
        if on == LAYER_GROUND {
            return self.at(x, y);
        }
        let before: usize = self.layers[..on as usize]
            .iter()
            .map(|l| l.cells.len())
            .sum();
        let layer = &self.layers[on as usize];
        self.cells.len() + before + layer.at(x - layer.origin[0], y - layer.origin[1])
    }

    /// `releaseInfo`: not while the cell is an obstacle, holds units or
    /// an aircraft's goal, nor while it is on a search's list.
    fn release_info(&mut self, x: i32, y: i32) {
        self.release_info_on(LAYER_GROUND, x, y);
    }

    fn release_info_on(&mut self, on: u8, x: i32, y: i32) {
        let fixed = self.failover.use_fixed;
        let cell = self.get_on(on, x, y);
        // The crash-fixed pathfinding lets go of the parent first, so a
        // start left holding its info links no stale parent.
        if fixed {
            if let Some(info) = &mut cell.info {
                info.path_parent = Link::NONE;
            }
        }
        if cell.kind == CellType::Obstacle || cell.flags != CellFlags::NoUnits || cell.aircraft_goal
        {
            return;
        }
        if cell
            .info
            .is_some_and(|i| i.prev_open.is_some() || i.next_open.is_some() || i.open || i.closed)
        {
            return;
        }
        if let Some(info) = cell.info.take() {
            self.infos_in_use -= 1;
            self.pool.give_back(info);
        }
    }

    /// `PathfindCell::setTypeAsObstacle`: only a clear or impassable cell
    /// takes an obstacle; rubble makes it rubble. The cell keeps the
    /// obstacle itself, and outside the crash-fixed pathfinding in an info
    /// too: with no cell info left, the cell is an obstacle all the same,
    /// but the call fails.
    fn set_type_as_obstacle(
        &mut self,
        x: i32,
        y: i32,
        obstacle: &Footprint,
        is_fence: bool,
    ) -> bool {
        let fixed = self.failover.use_fixed;
        let cell = self.get(x, y);
        if cell.kind != CellType::Clear && cell.kind != CellType::Impassable {
            return false;
        }
        if obstacle.is_rubble {
            cell.kind = CellType::Rubble;
            cell.own.set_obstacle(INVALID_ID, false, false);
            if fixed {
                return true;
            }
            if let Some(info) = &mut cell.info {
                info.obstacle = INVALID_ID;
                self.release_info(x, y);
            }
            return true;
        }
        cell.kind = CellType::Obstacle;
        cell.own
            .set_obstacle(obstacle.id, is_fence, obstacle.is_transparent);
        if fixed {
            return true;
        }
        if !self.allocate_info(x, y) {
            return false;
        }
        let info = self.get(x, y).info.as_mut().expect("an allocated info");
        info.obstacle = obstacle.id;
        info.obstacle_is_fence = is_fence;
        info.obstacle_is_transparent = obstacle.is_transparent;
        true
    }

    /// `setTypeAsObstacle`, a cell it changes losing its zone.
    fn mark_obstacle(&mut self, x: i32, y: i32, obstacle: &Footprint, is_fence: bool) -> bool {
        let changed = self.set_type_as_obstacle(x, y, obstacle, is_fence);
        if changed {
            self.get(x, y).zone = UNINITIALIZED_ZONE;
        }
        changed
    }

    /// `PathfindCell::removeObstacle`: rubble clears; a cell holding the
    /// obstacle clears, giving up its info if nothing else needs it, and
    /// its zone is to be filled again. The crash-fixed pathfinding asks
    /// the cell's own obstacle, the retail one the info's.
    fn remove_obstacle(&mut self, x: i32, y: i32, id: ObjectId) -> bool {
        let fixed = self.failover.use_fixed;
        let cell = self.get(x, y);
        if cell.kind == CellType::Rubble {
            cell.kind = CellType::Clear;
        }
        if fixed {
            if cell.own.obstacle() != id {
                return false;
            }
            cell.kind = CellType::Clear;
            cell.own.set_obstacle(INVALID_ID, false, false);
            cell.zone = UNINITIALIZED_ZONE;
            return true;
        }
        let Some(info) = &mut cell.info else {
            return false;
        };
        if info.obstacle != id {
            return false;
        }
        cell.kind = CellType::Clear;
        info.obstacle = INVALID_ID;
        self.release_info(x, y);
        let cell = self.get(x, y);
        cell.own.set_obstacle(INVALID_ID, false, false);
        cell.zone = UNINITIALIZED_ZONE;
        true
    }

    /// `PathfindCell::setType`: a cell holding an obstacle stays one.
    fn set_type(&mut self, x: i32, y: i32, kind: CellType) {
        let fixed = self.failover.use_fixed;
        let cell = self.get(x, y);
        cell.kind = if (fixed && cell.own.obstacle() != INVALID_ID)
            || cell.info.is_some_and(|i| i.obstacle != INVALID_ID)
        {
            CellType::Obstacle
        } else {
            kind
        };
    }

    /// `PathfindCell::setGoalUnit`: a unit's goal joins the cell's info,
    /// or leaves it. Out of infos, the goal is dropped, after the
    /// original's "fatal error" assertion.
    fn set_goal_unit(&mut self, x: i32, y: i32, unit: ObjectId) {
        self.set_goal_unit_on(LAYER_GROUND, x, y, unit);
    }

    fn set_goal_unit_on(&mut self, on: u8, x: i32, y: i32, unit: ObjectId) {
        if unit == INVALID_ID {
            let cell = self.get_on(on, x, y);
            let Some(info) = &mut cell.info else {
                return;
            };
            info.goal_unit = INVALID_ID;
            if info.pos_unit == INVALID_ID {
                cell.flags = CellFlags::NoUnits;
                self.release_info_on(on, x, y);
            } else {
                cell.flags = CellFlags::UnitPresentMoving;
            }
            return;
        }
        if !self.allocate_info_on(on, x, y) {
            return;
        }
        let cell = self.get_on(on, x, y);
        let info = cell.info.as_mut().expect("an allocated info");
        info.goal_unit = unit;
        cell.flags = if unit == info.pos_unit {
            CellFlags::UnitPresentFixed
        } else if info.pos_unit == INVALID_ID {
            CellFlags::UnitGoal
        } else {
            CellFlags::UnitGoalOtherMoving
        };
    }

    /// `PathfindCell::setPosUnit`: a unit standing on the cell joins its
    /// info, unless one already stands on its own goal there, or leaves
    /// it. Out of infos, the position is dropped, as for goals.
    fn set_pos_unit(&mut self, x: i32, y: i32, unit: ObjectId) {
        self.set_pos_unit_on(LAYER_GROUND, x, y, unit);
    }

    fn set_pos_unit_on(&mut self, on: u8, x: i32, y: i32, unit: ObjectId) {
        if unit == INVALID_ID {
            let cell = self.get_on(on, x, y);
            let Some(info) = &mut cell.info else {
                return;
            };
            info.pos_unit = INVALID_ID;
            if info.goal_unit == INVALID_ID {
                cell.flags = CellFlags::NoUnits;
                self.release_info_on(on, x, y);
            } else {
                cell.flags = CellFlags::UnitGoal;
            }
            return;
        }
        if !self.allocate_info_on(on, x, y) {
            return;
        }
        let cell = self.get_on(on, x, y);
        let info = cell.info.as_mut().expect("an allocated info");
        if info.goal_unit != INVALID_ID && info.goal_unit == info.pos_unit {
            return;
        }
        info.pos_unit = unit;
        if unit == info.goal_unit {
            cell.flags = CellFlags::UnitPresentFixed;
        } else if info.goal_unit == INVALID_ID {
            cell.flags = CellFlags::UnitPresentMoving;
        } else {
            cell.flags = CellFlags::UnitGoalOtherMoving;
        }
    }

    /// `PathfindCell::setGoalAircraft`.
    fn set_goal_aircraft(&mut self, x: i32, y: i32, unit: ObjectId) {
        if unit == INVALID_ID {
            let cell = self.get(x, y);
            if let Some(info) = &mut cell.info {
                info.goal_aircraft = INVALID_ID;
                cell.aircraft_goal = false;
                self.release_info(x, y);
            }
            return;
        }
        if !self.allocate_info(x, y) {
            return;
        }
        let cell = self.get(x, y);
        cell.info.as_mut().expect("an allocated info").goal_aircraft = unit;
        cell.aircraft_goal = true;
    }

    /// `classifyMapCell`: a cliff where the cell's top left corner is a
    /// cliff cell, water if any corner is under water.
    fn classify_map_cell(&mut self, terrain: &Terrain<'_>, i: i32, j: i32) -> io::Result<()> {
        let has_obstacle = self.get(i, j).kind == CellType::Obstacle;
        let top = j as f32 * PATHFIND_CELL_SIZE_F;
        let bottom = top + PATHFIND_CELL_SIZE_F;
        let left = i as f32 * PATHFIND_CELL_SIZE_F;
        let right = left + PATHFIND_CELL_SIZE_F;
        self.get(i, j).pinched = false;
        let mut kind = CellType::Clear;
        if terrain.is_cliff_cell(left, top) {
            kind = CellType::Cliff;
        }
        for (x, y) in [(left, top), (left, bottom), (right, bottom), (right, top)] {
            if terrain.is_underwater(x, y)? {
                kind = CellType::Water;
            }
        }
        if has_obstacle {
            kind = CellType::Obstacle;
        }
        self.set_type(i, j, kind);
        self.release_info(i, j);
        Ok(())
    }

    /// Each in-extent neighbor of a cell (and the cell itself), as the
    /// original's loops bound them.
    fn neighbors(&self, i: i32, j: i32) -> impl Iterator<Item = (i32, i32)> {
        let [hx, hy] = self.extent_hi;
        (i - 1..i + 2)
            .filter(move |&k| k >= 0 && k <= hx)
            .flat_map(move |k| {
                (j - 1..j + 2)
                    .filter(move |&l| l >= 0 && l <= hy)
                    .map(move |l| (k, l))
            })
    }

    /// Marks the clear neighbors of each cell whose type has the cliff
    /// bit (as the original tests it) pinched.
    fn pinch_around_cliffs(&mut self) {
        let [hx, hy] = self.extent_hi;
        for j in 0..=hy {
            for i in 0..=hx {
                if self.get(i, j).kind as u8 & CellType::Cliff as u8 == 0 {
                    continue;
                }
                let around: Vec<_> = self.neighbors(i, j).collect();
                for (k, l) in around {
                    let cell = self.get(k, l);
                    if cell.kind == CellType::Clear {
                        cell.pinched = true;
                    }
                }
            }
        }
    }

    /// `classifyMap`: each cell from the terrain, then cliffs grow by a
    /// cell and get a border of pinched cells; then the bridges' layers'
    /// cells, the walls' layer's, and the zones.
    fn classify_map(
        &mut self,
        terrain: &Terrain<'_>,
        bridges: &[Bridge],
        walls: &[layer::WallPiece],
    ) -> io::Result<()> {
        let [hx, hy] = self.extent_hi;
        for j in 0..=hy {
            for i in 0..=hx {
                self.classify_map_cell(terrain, i, j)?;
            }
        }
        self.pinch_around_cliffs();
        for j in 0..=hy {
            for i in 0..=hx {
                let cell = self.get(i, j);
                if cell.pinched && cell.kind == CellType::Clear {
                    self.set_type(i, j, CellType::Cliff);
                }
            }
        }
        self.pinch_around_cliffs();
        self.classify_layers(bridges, terrain)?;
        if !self.layers[crate::object::LAYER_WALL as usize].is_unused() {
            self.classify_wall_cells(walls);
        }
        self.calculate_zones();
        Ok(())
    }

    /// `changeBridgeState`: a change makes the layer's cells over again, and
    /// the zones dirty.
    pub(crate) fn change_bridge_state(
        &mut self,
        layer: u8,
        repaired: bool,
        bridges: &[crate::terrain::Bridge],
        terrain: &Terrain<'_>,
        frame: u32,
    ) -> io::Result<()> {
        let index = usize::from(layer);
        if self.layers[index].is_unused() || self.layers[index].destroyed == !repaired {
            return Ok(());
        }
        self.layers[index].destroyed = !repaired;
        self.classify_layer(index, bridges, terrain)?;
        self.zones.mark_zones_dirty(frame);
        Ok(())
    }

    /// `classifyFence`: the fence's line, a cell's tenth wide, stepped
    /// in half cells, inserted or removed. The last row and column of
    /// cells never take it.
    /// If it changes any, the zones are dirty and refilled from the
    /// fence's cell on. The bounds' high corner is never set; it is taken
    /// to be the stack's value off the destroy list, as the community's
    /// retail-compatible build finds it, past the map.
    fn classify_fence(
        &mut self,
        obstacle: &Footprint,
        width: f32,
        x_offset: f32,
        frame: u32,
        insert: bool,
    ) {
        let half_y = PATHFIND_CELL_SIZE_F / 10.0;
        let (c, s) = (
            iron_dunes_core::fast_math::x87_cos(obstacle.angle),
            iron_dunes_core::fast_math::x87_sin(obstacle.angle),
        );
        let [x, y, _] = obstacle.position;
        let top_left = [x - x_offset * c - half_y * s, y + half_y * c - x_offset * s];
        let (touched, changed) =
            self.step_rect(obstacle, width / 2.0, half_y, top_left, true, insert);
        if !changed {
            return;
        }
        let mut lo = [
            real_to_int_floor((x + 0.5) * INV_PATHFIND_CELL_SIZE_F),
            real_to_int_floor((y + 0.5) * INV_PATHFIND_CELL_SIZE_F),
        ];
        for (cx, cy) in touched {
            lo = [lo[0].min(cx), lo[1].min(cy)];
        }
        self.zones.mark_zones_dirty(frame);
        self.update_zones_for_modify(lo, [1_000_000; 2]);
    }

    /// A rectangle's rows and columns of half-cell steps from its top
    /// left corner, each step's cell taking the obstacle (or, removing,
    /// giving it up: `PathfindCell::removeObstacle`); returns the
    /// cells within the extent but the last row and column, and whether
    /// any changed.
    fn step_rect(
        &mut self,
        obstacle: &Footprint,
        half_x: f32,
        half_y: f32,
        top_left: [f32; 2],
        is_fence: bool,
        insert: bool,
    ) -> (Vec<(i32, i32)>, bool) {
        let c = iron_dunes_core::fast_math::x87_cos(obstacle.angle);
        let step = PATHFIND_CELL_SIZE_F * 0.5;
        // `classifyFence` (`0x4fa296`-`0x4fa2a7`) and
        // `internal_classifyObjectFootprint` (`0x4fa9fa`-`0x4faa26`) store
        // the cosine but multiply the step by the sine still on the x87
        // stack, which precision control leaves unrounded.
        let s_step = iron_dunes_core::fast_math::x87_mul_ext(
            step,
            iron_dunes_core::fast_math::x87_sin_cos_ext(obstacle.angle).0,
        );
        let (ydx, ydy, xdx, xdy) = (s_step, -c * step, c * step, s_step);
        let steps_x = real_to_int_ceil(2.0 * half_x / step);
        let steps_y = real_to_int_ceil(2.0 * half_y / step);
        let [mut row_x, mut row_y] = top_left;
        let [hx, hy] = self.extent_hi;
        let (mut touched, mut changed) = (Vec::new(), false);
        for _ in 0..steps_y {
            let (mut x, mut y) = (row_x, row_y);
            for _ in 0..steps_x {
                let cx = real_to_int_floor((x + 0.5) * INV_PATHFIND_CELL_SIZE_F);
                let cy = real_to_int_floor((y + 0.5) * INV_PATHFIND_CELL_SIZE_F);
                if cx >= 0 && cy >= 0 && cx < hx && cy < hy {
                    changed |= if insert {
                        self.mark_obstacle(cx, cy, obstacle, is_fence)
                    } else {
                        self.remove_obstacle(cx, cy, obstacle.id)
                    };
                    touched.push((cx, cy));
                }
                x += xdx;
                y += xdy;
            }
            row_x += ydx;
            row_y += ydy;
        }
        (touched, changed)
    }

    /// `internal_classifyObjectFootprint`: the cells under a box (stepped
    /// in half cells) or a circle become obstacles, or give up the
    /// object; removing, the impassable cells within two cells clear.
    /// Then, within two cells, clear cells with too few clear neighbors
    /// become impassable and clear cells beside an obstacle are pinched.
    /// As in `classifyFence`, the last row and column never take an
    /// obstacle. The zones are dirty, and the changed cells' zones are
    /// refilled.
    fn internal_classify_footprint(&mut self, obstacle: &Footprint, frame: u32, insert: bool) {
        self.zones.mark_zones_dirty(frame);
        let pos = obstacle.position;
        let start = [
            real_to_int_floor((pos[0] + 0.5) * INV_PATHFIND_CELL_SIZE_F),
            real_to_int_floor((pos[1] + 0.5) * INV_PATHFIND_CELL_SIZE_F),
        ];
        let [hx, hy] = self.extent_hi;
        let touched = match obstacle.geometry_type {
            "BOX" => {
                let (half_x, half_y) = (obstacle.major_radius, obstacle.minor_radius);
                let (c, s) = (
                    iron_dunes_core::fast_math::x87_cos(obstacle.angle),
                    iron_dunes_core::fast_math::x87_sin(obstacle.angle),
                );
                let top_left = [
                    pos[0] - half_x * c - half_y * s,
                    pos[1] + half_y * c - half_x * s,
                ];
                self.step_rect(obstacle, half_x, half_y, top_left, false, insert)
                    .0
            }
            // Spheres too: "not quite right, but close enough".
            _ => {
                let radius = obstacle.major_radius;
                let top_left = [
                    real_to_int_floor(0.5 + (pos[0] - radius) * INV_PATHFIND_CELL_SIZE_F) - 1,
                    real_to_int_floor(0.5 + (pos[1] - radius) * INV_PATHFIND_CELL_SIZE_F) - 1,
                ];
                let center = [
                    pos[0] * INV_PATHFIND_CELL_SIZE_F,
                    pos[1] * INV_PATHFIND_CELL_SIZE_F,
                ];
                let size = radius * INV_PATHFIND_CELL_SIZE_F + 0.4;
                let r2 = size * size;
                // An int plus floats, truncated back to an int.
                let bottom_right = top_left.map(|v| (v as f32 + 2.0 * size + 2.0) as i32);
                let mut touched = Vec::new();
                for j in top_left[1]..bottom_right[1] {
                    for i in top_left[0]..bottom_right[0] {
                        let dx = i as f32 + 0.5 - center[0];
                        let dy = j as f32 + 0.5 - center[1];
                        if dx * dx + dy * dy <= r2 && i >= 0 && j >= 0 && i < hx && j < hy {
                            if insert {
                                self.mark_obstacle(i, j, obstacle, false);
                            } else {
                                self.remove_obstacle(i, j, obstacle.id);
                            }
                            touched.push((i, j));
                        }
                    }
                }
                touched
            }
        };
        let (mut lo, mut hi) = (start, start);
        for (x, y) in touched {
            lo = [lo[0].min(x), lo[1].min(y)];
            hi = [hi[0].max(x), hi[1].max(y)];
        }
        self.update_zones_for_modify(lo, hi);
        // The bounds grow by two cells, clamped to the extent.
        let lo = [(lo[0] - 2).max(0), (lo[1] - 2).max(0)];
        let hi = [(hi[0] + 2).min(hx), (hi[1] + 2).min(hy)];

        if !insert {
            for j in lo[1]..=hi[1] {
                for i in lo[0]..=hi[0] {
                    if self.get(i, j).kind == CellType::Impassable {
                        self.set_type(i, j, CellType::Clear);
                    }
                }
            }
        }
        // Pinched cells are closed off.
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                self.get(i, j).pinched = false;
                if self.get(i, j).kind != CellType::Clear {
                    continue;
                }
                let (mut total, mut orthogonal) = (0, 0);
                for (k, l) in self.neighbors(i, j) {
                    if (k, l) == (i, j) || self.cells[self.at(k, l)].kind != CellType::Clear {
                        continue;
                    }
                    total += 1;
                    if k == i || l == j {
                        orthogonal += 1;
                    }
                }
                if orthogonal < 2 || total < 4 {
                    self.get(i, j).pinched = true;
                }
            }
        }
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                let cell = self.get(i, j);
                if cell.pinched && cell.kind == CellType::Clear {
                    self.set_type(i, j, CellType::Impassable);
                    self.get(i, j).pinched = false;
                }
            }
        }
        // MARK_BORDER_PINCHED: clear cells beside an obstacle.
        for j in lo[1]..=hi[1] {
            for i in lo[0]..=hi[0] {
                if self.get(i, j).kind != CellType::Clear {
                    continue;
                }
                let beside = self.neighbors(i, j).any(|(k, l)| {
                    (k == i) != (l == j) && self.cells[self.at(k, l)].kind == CellType::Obstacle
                });
                if beside {
                    self.get(i, j).pinched = true;
                }
            }
        }
    }

    /// `Pathfinder::crc`: add the pathfinder state the original snapshots,
    /// field by field and in its order, to `crc`, and return the running
    /// `XferCRC`.
    ///
    /// The original's fixed arrays are flattened here. Its queue is a ring
    /// of [`PATHFIND_QUEUE_LEN`] slots with `m_queuePRHead` and
    /// `m_queuePRTail` indexes; [`Self::queue`] is the same ring's live
    /// requests from head to tail and [`Self::queue_head`] is the head. A
    /// taken request's slot is cleared to `INVALID_ID`, so writing the live
    /// requests at `queue_head`, `queue_head + 1`, ... modulo 512 and every
    /// other slot as invalid reproduces retail's array after any dequeue.
    /// The tail follows from the head and length. The queue never holds 512
    /// entries through [`queue_for_path`].
    ///
    /// The wall loop keeps retail 1.04's quirk: `&m_wallPieces[MAX_WALL_PIECES]`
    /// aliases `m_numWallPieces`, so the original adds the count 128 times,
    /// not the array's entries. The community tree preserves this under
    /// `RETAIL_COMPATIBLE_CRC`, and so does this method. A non-empty wall list
    /// therefore affects this digest only through its length.
    pub fn crc(&self, crc: &mut XferCrc) -> u32 {
        self.crc_with_debug(crc, None)
    }

    /// [`Pathfinder::crc`] with the community build's field-by-field lines
    /// (`reference/community-AIPathfind.cpp:7440-7493`).
    pub fn crc_with_debug(&self, crc: &mut XferCrc, mut debug: Option<&mut CrcDebug>) -> u32 {
        if let Some(debug) = debug.as_deref_mut() {
            let frame = debug.frame;
            debug.log(format!("Pathfinder::crc() on frame {frame}"));
            debug.log(format!("beginning CRC: {:08X}", crc.crc()));
        }

        // `m_extent` is an `IRegion2D`: low, then high, x before y. The low
        // corner is the origin.
        for value in [0, 0, self.extent_hi[0], self.extent_hi[1]] {
            crc.xfer(&value.to_le_bytes());
        }
        log_pathfinder_field(&mut debug, "m_extent", crc);
        crc.xfer(&[u8::from(self.map_ready)]);
        log_pathfinder_field(&mut debug, "m_isMapReady", crc);
        crc.xfer(&[u8::from(self.is_tunneling)]);
        log_pathfinder_field(&mut debug, "m_isTunneling", crc);
        crc.xfer(&0i32.to_le_bytes());
        crc.xfer(&self.ignore_obstacle.to_le_bytes());
        log_pathfinder_field(&mut debug, "m_ignoreObstacleID", crc);
        // Retail hashes the whole 512-slot ring, including the cleared slots
        // before the head and after the tail.
        let ring_len = PATHFIND_QUEUE_LEN as i32;
        let head = self.queue_head.rem_euclid(ring_len);
        for slot in 0..PATHFIND_QUEUE_LEN {
            let offset = (slot as i32 - head).rem_euclid(ring_len) as usize;
            let id = self.queue.get(offset).copied().unwrap_or(INVALID_ID);
            crc.xfer(&id.to_le_bytes());
        }
        log_pathfinder_field(&mut debug, "m_queuedPathfindRequests", crc);
        crc.xfer(&head.to_le_bytes());
        log_pathfinder_field(&mut debug, "m_queuePRHead", crc);
        crc.xfer(&((head + self.queue.len() as i32) % ring_len).to_le_bytes());
        log_pathfinder_field(&mut debug, "m_queuePRTail", crc);
        let wall_pieces = self.wall_pieces.len() as i32;
        crc.xfer(&wall_pieces.to_le_bytes());
        log_pathfinder_field(&mut debug, "m_numWallPieces", crc);
        // Retail reads `m_wallPieces[MAX_WALL_PIECES]`, which is
        // `m_numWallPieces`, once per loop iteration.
        for _ in 0..MAX_WALL_PIECES {
            crc.xfer(&wall_pieces.to_le_bytes());
        }
        log_pathfinder_field(&mut debug, "m_wallPieces", crc);
        crc.xfer(&self.wall_height.to_bits().to_le_bytes());
        log_pathfinder_field(&mut debug, "m_wallHeight", crc);
        crc.xfer(&self.cumulative_cells_allocated.to_le_bytes());
        log_pathfinder_field(&mut debug, "m_cumulativeCellsAllocated", crc);
        crc.crc()
    }
}

fn log_pathfinder_field(debug: &mut Option<&mut CrcDebug>, name: &str, crc: &XferCrc) {
    if let Some(debug) = debug.as_deref_mut() {
        debug.log(format!("{name}: {:08X}", crc.crc()));
    }
}

/// `Pathfinder::newMap` for a new game: the cells the terrain's largest
/// boundary covers (`getMaximumPathfindExtent`), and the cells of the
/// layers the bridges took and of the walls' layer, classified and
/// zoned, then the footprints of the objects already made, newest first
/// as the object list holds them. On a map whose cells cannot be
/// classified, the reason is kept and the cells stay unknown.
pub fn new_map(list: &mut ObjectList, ctx: &NewObjectContext<'_>) {
    let extent = maximum_pathfind_extent(ctx);
    let hi = extent.map(|v| real_to_int_floor(v * INV_PATHFIND_CELL_SIZE_F) - 1);
    let walls: Vec<_> = list
        .pathfinder
        .wall_pieces
        .iter()
        .filter_map(|&id| list.find(id))
        .map(|o| layer::WallPiece::new(&list.objects[o]))
        .collect();
    let pathfinder = &mut list.pathfinder;
    // The layers keep the bridges the terrain logic gave them, and the
    // walls their pieces, which the first pass over the objects added.
    let kept = std::mem::take(&mut pathfinder.layers);
    let wall_pieces = std::mem::take(&mut pathfinder.wall_pieces);
    *pathfinder = Pathfinder {
        extent_hi: hi,
        wall_pieces,
        wall_height: ctx.ai_data.wall_height,
        cells: vec![PathfindCell::default(); ((hi[0] + 1).max(0) * (hi[1] + 1).max(0)) as usize],
        layers: kept,
        ..Pathfinder::default()
    };
    pathfinder.allocate_layers(&list.bridges);
    pathfinder.allocate_wall_layer(&walls);
    match ctx.terrain {
        None => pathfinder.calculate_zones(),
        Some(terrain) => {
            if let Err(e) = pathfinder.classify_map(terrain, &list.bridges, &walls) {
                *pathfinder = Pathfinder {
                    unknown: Some(e.to_string()),
                    ..Pathfinder::default()
                };
                return;
            }
        }
    }
    for at in (0..list.registered.len()).rev() {
        classify_object_footprint(list, ctx, list.registered[at]);
    }
    list.pathfinder.map_ready = true;
}

/// `Pathfinder::forceMapRecalculation`: `classifyMap` over the cells the
/// map already has, keeping their obstacles, then the layers, the walls
/// and the zones.
pub(crate) fn force_map_recalculation(list: &mut ObjectList, ctx: &NewObjectContext<'_>) {
    let Some(terrain) = ctx.terrain else {
        return;
    };
    if list.pathfinder.cells.is_empty() {
        return;
    }
    let walls: Vec<_> = list
        .pathfinder
        .wall_pieces
        .iter()
        .filter_map(|&id| list.find(id))
        .map(|o| layer::WallPiece::new(&list.objects[o]))
        .collect();
    if let Err(e) = list.pathfinder.classify_map(terrain, &list.bridges, &walls) {
        list.pathfinder = Pathfinder {
            unknown: Some(e.to_string()),
            ..Pathfinder::default()
        };
    }
}

/// `Pathfinder::findBrokenBridge` for a repair: the bridge whose repair
/// would join the two points for these surfaces, if the terrain does not
/// already. The zones are compared as terrain and back through the
/// surfaces, so an obstacle at either end does not hide a joined terrain;
/// then a destroyed layer joins the two zones if the ground cells its entry
/// points lead to are in both. `None` means no destroyed bridge joins them;
/// `Some(INVALID_ID)` means one does but has no bridge object, as the
/// original returns true with an invalid id; otherwise it is the bridge's
/// object.
pub fn find_broken_bridge_for_repair(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    surfaces: u32,
    from: [f32; 3],
    to: [f32; 3],
) -> io::Result<Option<ObjectId>> {
    let destination_layer = layer_for_destination(list, ctx, to)?;
    let from_layer = layer_for_destination(list, ctx, from)?;
    let (from_cell, _) = destination::world_to_cell(list, from);
    let (to_cell, _) = destination::world_to_cell(list, to);
    let parent = *list
        .pathfinder
        .cell_on(from_layer, from_cell[0], from_cell[1])
        .expect("a clipped cell");
    let goal = *list
        .pathfinder
        .cell_on(destination_layer, to_cell[0], to_cell[1])
        .expect("a clipped cell");

    let zones = &list.pathfinder.zones;
    let mut zone1 = zones.effective_zone(surfaces, false, parent.zone);
    let mut zone2 = zones.effective_zone(surfaces, false, goal.zone);
    zone1 = zones.effective_terrain_zone(zone1);
    zone2 = zones.effective_terrain_zone(zone2);
    zone1 = zones.effective_zone(surfaces, false, zone1);
    zone2 = zones.effective_zone(surfaces, false, zone2);

    // If the terrain is connected using this locomotor set, we can path
    // somehow.
    if zone1 == zone2 {
        return Ok(None);
    }

    for index in 0..=layer::LAYER_LAST {
        let layer = &list.pathfinder.layers[index];
        if layer.destroyed && layer_connects_zones(list, surfaces, zone1, zone2, layer) {
            // `getBridgeID` reads the layer's bridge object id, which is
            // invalid when the bridge has no object.
            let bridge = layer
                .bridge
                .and_then(|bridge| list.bridges[bridge].object)
                .unwrap_or(INVALID_ID);
            return Ok(Some(bridge));
        }
    }
    Ok(None)
}

/// `Pathfinder::findBrokenBridge`, for callers that only want a bridge
/// object: a destroyed connecting layer with no bridge object reads as no
/// bridge, while [`find_broken_bridge_for_repair`] distinguishes it with
/// `INVALID_ID`.
pub fn find_broken_bridge(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    surfaces: u32,
    from: [f32; 3],
    to: [f32; 3],
) -> io::Result<Option<ObjectId>> {
    Ok(
        find_broken_bridge_for_repair(list, ctx, surfaces, from, to)?
            .filter(|&bridge| bridge != INVALID_ID),
    )
}

/// `PathfindLayer::connectsZones`: whether the layer's ground-connected
/// cells lead to both zones, the cells' zones compared for a crusher and
/// then as terrain.
fn layer_connects_zones(
    list: &ObjectList,
    surfaces: u32,
    zone1: u16,
    zone2: u16,
    layer: &layer::PathfindLayer,
) -> bool {
    if !layer.destroyed {
        return false;
    }
    let mut found1 = false;
    let mut found2 = false;
    let [width, height] = layer.size;
    for i in 0..width {
        for j in 0..height {
            let cell = &layer.cells[layer.at(i, j)];
            if cell.connect_layer != LAYER_GROUND {
                continue;
            }
            let Some(ground) = list
                .pathfinder
                .cell(i + layer.origin[0], j + layer.origin[1])
            else {
                continue;
            };
            let zone = list
                .pathfinder
                .zones
                .effective_zone(surfaces, true, ground.zone);
            let zone = list.pathfinder.zones.effective_terrain_zone(zone);
            if zone == zone1 {
                found1 = true;
            }
            if zone == zone2 {
                found2 = true;
            }
        }
    }
    found1 && found2
}

/// `Pathfinder::processPathfindQueue`: once the zones' frame has come,
/// they are calculated again, and no paths are found that frame.
/// Otherwise the logical extent is taken from the terrain's
/// (`W3DTerrainLogic::getExtent`: the active boundary, which a script's
/// `MAP_SWITCH_BORDER` may change, in whole cells, less one at the top),
/// and the
/// queued units find their paths, from the head, until the searches
/// have given back `PATHFIND_CELLS_PER_FRAME` cells.
pub fn process_pathfind_queue(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    frame: u32,
) -> io::Result<()> {
    let pathfinder = &mut list.pathfinder;
    if !pathfinder.map_ready {
        return Ok(());
    }
    if pathfinder.zones.need_to_calculate_zones(frame) {
        pathfinder.calculate_zones();
        return Ok(());
    }
    let hi = crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
    let pathfinder = &mut list.pathfinder;
    pathfinder.logical_extent = [
        [0, 0],
        hi.map(|v| real_to_int_floor(v * INV_PATHFIND_CELL_SIZE_F) - 1),
    ];
    pathfinder.cumulative_cells_allocated = 0;
    while list.pathfinder.cumulative_cells_allocated < search::PATHFIND_CELLS_PER_FRAME {
        let Some(id) = list.pathfinder.take_request() else {
            break;
        };
        if let Some(object) = list.find(id) {
            if let Some(module) = ai_module(list, object) {
                let cells = list.pathfinder.cumulative_cells_allocated;
                let started = crate::frame_profile::enabled().then(std::time::Instant::now);
                crate::ai::moving::do_pathfind(list, ctx, object, module)?;
                if let Some(started) = started {
                    let used = list.pathfinder.cumulative_cells_allocated - cells;
                    let name = list
                        .find(id)
                        .map(|o| {
                            String::from_utf8_lossy(
                                &ctx.things.templates[list.objects[o].template].name,
                            )
                            .into_owned()
                        })
                        .unwrap_or_default();
                    crate::frame_profile::module(|| format!("path:{name}#{id}:{used}c"), started);
                }
                if crate::trace::wants(frame, id) {
                    let nodes: Vec<[f32; 3]> = list
                        .find(id)
                        .and_then(|o| ai_module(list, o).map(|m| (o, m)))
                        .and_then(|(o, m)| crate::ai::ai(list, o, m).path.as_ref())
                        .map(|p| {
                            std::iter::successors(p.head, |&i| p.nodes[i].next)
                                .map(|i| p.nodes[i].position)
                                .collect()
                        })
                        .unwrap_or_default();
                    crate::trace_obj!(
                        frame,
                        id,
                        "path cells {} nodes {:?}",
                        list.pathfinder.cumulative_cells_allocated - cells,
                        nodes
                    );
                }
            }
        }
    }
    Ok(())
}

impl Pathfinder {
    /// `Pathfinder::processPathfindQueue`'s take from the queue's head:
    /// return the head request, clear its ring slot (which the flattened
    /// [`Self::queue`] does by dropping its front) and advance the head.
    /// Returns `None` when the head has met the tail.
    pub fn take_request(&mut self) -> Option<ObjectId> {
        let id = self.queue.first().copied()?;
        self.queue.remove(0);
        self.queue_head = (self.queue_head + 1).rem_euclid(PATHFIND_QUEUE_LEN as i32);
        Some(id)
    }
}

/// `TerrainLogic::getMaximumPathfindExtent`'s high corner: the terrain's
/// largest boundary; the low corner is the origin.
pub(crate) fn maximum_pathfind_extent(ctx: &NewObjectContext<'_>) -> [f32; 2] {
    let mut extent = [0.0f32; 2];
    if let Some(terrain) = ctx.terrain {
        for &(x, y) in &terrain.height_map.boundaries {
            extent[0] = extent[0].max(x as f32 * MAP_XY_FACTOR);
            extent[1] = extent[1].max(y as f32 * MAP_XY_FACTOR);
        }
    }
    extent
}

/// `Pathfinder::queueForPath`: an object not already queued joins the
/// queue's tail, if there is room.
pub(crate) fn queue_for_path(list: &mut ObjectList, id: ObjectId) -> bool {
    let queue = &mut list.pathfinder.queue;
    if queue.contains(&id) {
        return true;
    }
    if queue.len() + 1 >= PATHFIND_QUEUE_LEN {
        return false;
    }
    queue.push(id);
    true
}

/// `addObjectToPathfindMap` (`classifyObjectFootprint`, inserting): a
/// fence that is not a defensive wall marks its line, and an immobile,
/// not small structure no more than a cell above the ground (or a blast
/// crater) its footprint. Mines, projectiles and bridge towers mark
/// nothing. The height is above the ground, where every object's layer
/// still is.
pub fn add_object_to_pathfind_map(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) {
    if list.pathfinder.map_ready {
        classify_object_footprint(list, ctx, object);
    }
}

fn object_footprint(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Footprint {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let is_rubble = o.body.is_some_and(|b| {
        matches!(&o.modules[b].state, ModuleState::ActiveBody(body) if body.damage_state == BODY_RUBBLE)
    });
    Footprint {
        id: o.id,
        position: o.position,
        angle: o.orientation,
        geometry_type: GEOMETRY_NAMES[o.geometry.geometry_type],
        major_radius: o.geometry.major_radius,
        minor_radius: o.geometry.minor_radius,
        is_rubble,
        is_transparent: kind_of!(thing, "CAN_SEE_THROUGH_STRUCTURE"),
    }
}

/// `obj->getHeightAboveTerrain()` in `classifyObjectFootprint`: the height
/// cached until the object moves (note 284), so a structure whose ground a
/// later `flattenTerrain` lowered keeps the height it was first measured at.
fn height_above_terrain(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> f32 {
    crate::ai::height_above_terrain(list, ctx, object).unwrap_or_else(|_| {
        let [x, y, z] = list.objects[object].position;
        z - ground_height(ctx.terrain, x, y)
    })
}

fn classify_object_footprint(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let kind = |name| is_kind_of(thing, name);
    if kind("MINE") || kind("PROJECTILE") || kind("BRIDGE_TOWER") {
        return;
    }
    let footprint = object_footprint(list, ctx, object);
    if thing.fence_width > 0.0 && !kind("DEFENSIVE_WALL") {
        let (width, offset) = (thing.fence_width, thing.fence_x_offset);
        list.pathfinder
            .classify_fence(&footprint, width, offset, ctx.frame, true);
        return;
    }
    let mobile = !kind("IMMOBILE") && o.disabled_mask == 0;
    if !kind("STRUCTURE") || mobile || o.geometry.is_small {
        return;
    }
    if height_above_terrain(list, ctx, object) > PATHFIND_CELL_SIZE_F && !kind("BLAST_CRATER") {
        return;
    }
    list.pathfinder
        .internal_classify_footprint(&footprint, ctx.frame, true);
}

/// `createAWallFromMyFootprint` or `removeWallFromMyFootprint`: an object
/// that moves treated for a time as an obstacle.
pub(crate) fn wall_from_footprint(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    on: bool,
) {
    let footprint = object_footprint(list, ctx, object);
    list.pathfinder
        .internal_classify_footprint(&footprint, ctx.frame, on);
}

/// `removeObjectFromPathfindMap` (`classifyObjectFootprint`, removing):
/// mines, projectiles and bridge towers were never added; a fence that
/// is not a defensive wall gives up its line. Any other object leaves
/// as a unit (`removeUnitFromPathfindMap`), a wall piece also leaves the
/// wall list and takes what stood on it down, and a structure gives up
/// its footprint. Blast craters stay.
pub fn remove_object_from_pathfind_map(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let kind = |name| is_kind_of(thing, name);
    if kind("MINE") || kind("PROJECTILE") || kind("BRIDGE_TOWER") {
        return Ok(());
    }
    if thing.fence_width > 0.0 && !kind("DEFENSIVE_WALL") {
        let footprint = object_footprint(list, ctx, object);
        let (width, offset) = (thing.fence_width, thing.fence_x_offset);
        list.pathfinder
            .classify_fence(&footprint, width, offset, ctx.frame, false);
        return Ok(());
    }
    if kind("BLAST_CRATER") {
        return Ok(());
    }
    let wall_piece = kind("WALK_ON_TOP_OF_WALL");
    remove_unit_from_pathfind_map(list, ctx, object)?;
    if wall_piece {
        remove_wall_piece_from_pathfind_map(list, ctx, object)?;
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let mobile = !kind_of!(thing, "IMMOBILE") && o.disabled_mask == 0;
    if kind_of!(thing, "STRUCTURE")
        && !mobile
        && !o.geometry.is_small
        && height_above_terrain(list, ctx, object) <= PATHFIND_CELL_SIZE_F
    {
        let footprint = object_footprint(list, ctx, object);
        list.pathfinder
            .internal_classify_footprint(&footprint, ctx.frame, false);
    }
    Ok(())
}

/// The `WALK_ON_TOP_OF_WALL` branch of `removeObjectFromPathfindMap`: the
/// piece leaves the wall list, whoever stood on the wall over the removed
/// piece falls to its death, and the walls' cells are made again from the
/// pieces left.
fn remove_wall_piece_from_pathfind_map(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    if list.pathfinder.layers[LAYER_WALL as usize].is_unused() {
        return Ok(());
    }
    let id = list.objects[object].id;
    list.pathfinder.remove_wall_piece(id);
    // `isPointOnWall(&curID, 1, ...)`: the removed piece alone decides who
    // was standing on it, not the pieces still in the wall list.
    let piece = layer::WallPiece::new(&list.objects[object]);
    let victims: Vec<usize> = list
        .slot_list()
        .into_iter()
        .rev()
        .filter(|&other| {
            list.is_live(other)
                && list.objects[other].layer == LAYER_WALL
                && piece.holds(
                    list.objects[other].position[0],
                    list.objects[other].position[1],
                )
        })
        .collect();
    let falling = DAMAGE_TYPE_NAMES
        .iter()
        .position(|name| *name == "FALLING")
        .expect("a damage type");
    let splatted = DEATH_NAMES
        .iter()
        .position(|name| *name == "SPLATTED")
        .expect("a death type");
    for other in victims {
        let info = crate::body::DamageInfo {
            damage_type: falling,
            death_type: splatted,
            source: Some(other),
            amount: crate::collide::HUGE_DAMAGE_AMOUNT,
            kill: false,
            status_type: 0,
        };
        crate::body::attempt_damage(list, ctx, other, &info)?;
    }
    // recalc the wall: `classifyWallCells(m_wallPieces, m_numWallPieces)`.
    let walls: Vec<_> = list
        .pathfinder
        .wall_pieces
        .iter()
        .filter_map(|&id| list.find(id))
        .map(|o| layer::WallPiece::new(&list.objects[o]))
        .collect();
    list.pathfinder.classify_wall_cells(&walls);
    Ok(())
}

/// The object's AI module (`getAIUpdateInterface`), the last one made.
pub fn ai_module(list: &ObjectList, object: usize) -> Option<usize> {
    let object = &list.objects[object];
    match object.ai_modules {
        crate::object::AiModules::None => None,
        crate::object::AiModules::One(m) => Some(m),
        crate::object::AiModules::Several => object
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_))),
    }
}

fn ai_state(list: &mut ObjectList, object: usize, module: usize) -> &mut AiState {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

/// `getRadiusAndCenter`: how many cells around its goal cell a unit
/// claims, at most 2, and whether it sits in the middle of a cell (an
/// odd number of cells across) or on a corner.
pub fn radius_and_center(geometry: &GeometryInfo) -> (i32, bool) {
    let mut diameter = 2.0 * bounding_circle_radius(geometry);
    if diameter > PATHFIND_CELL_SIZE_F && diameter < 2.0 * PATHFIND_CELL_SIZE_F {
        diameter = 2.0 * PATHFIND_CELL_SIZE_F;
    }
    let mut radius = real_to_int_floor(diameter * INV_PATHFIND_CELL_SIZE_F + 0.3);
    if radius == 0 {
        radius += 1;
    }
    let mut center = radius & 1 != 0;
    radius /= 2;
    if radius > 2 {
        radius = 2;
        center = true;
    }
    (radius, center)
}

/// The goal cell of a point: the cell holding it for a unit in the
/// middle of cells, the nearest corner otherwise.
fn goal_cell(pos: [f32; 3], center: bool) -> [i32; 2] {
    let offset = if center { 0.0 } else { 0.5 };
    [
        real_to_int_floor(offset + pos[0] * INV_PATHFIND_CELL_SIZE_F),
        real_to_int_floor(offset + pos[1] * INV_PATHFIND_CELL_SIZE_F),
    ]
}

/// The cells a unit with a goal cell claims.
fn claimed(cell: [i32; 2], radius: i32, center: bool) -> impl Iterator<Item = (i32, i32)> {
    let above = radius + i32::from(center);
    (cell[0] - radius..cell[0] + above)
        .flat_map(move |i| (cell[1] - radius..cell[1] + above).map(move |j| (i, j)))
}

/// `Pathfinder::updateGoal`: a mobile AI unit moving on the ground claims
/// the cells around the goal's cell, after giving up its old ones, unless
/// the cell and layer are the same; others take an aircraft goal. On a
/// layer, it claims that layer's cells, and the ground's too at a
/// bridge's end.
pub fn update_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
    layer: u8,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if kind_of!(thing, "IMMOBILE") {
        return Ok(());
    }
    let Some(module) = ai_module(list, object) else {
        return Ok(());
    };
    let ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    if !is_doing_ground_movement(list, ctx, object, ai)? {
        let unmanned_helicopter =
            kind_of!(thing, "PRODUCED_AT_HELIPAD") && o.disabled_mask & DISABLED_UNMANNED != 0;
        if !unmanned_helicopter {
            return update_aircraft_goal(list, ctx, object, pos);
        }
    }
    let layer_changed = ai.destination_layer != Some(layer);
    let (do_layer, do_ground) = cells_to_do(list, object, layer)?;
    let ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let (radius, center) = radius_and_center(&o.geometry);
    let new_cell = goal_cell(pos, center);
    if !layer_changed && new_cell == ai.pathfind_goal_cell {
        return Ok(());
    }
    remove_goal(list, ctx, object)?;
    let id = list.objects[object].id;
    let ai = ai_state(list, object, module);
    ai.destination_layer = Some(layer);
    ai.pathfind_goal_cell = new_cell;
    for (i, j) in claimed(new_cell, radius, center) {
        let Some(on) = list.pathfinder.cell_layer(layer, i, j) else {
            continue;
        };
        if do_layer {
            list.pathfinder.set_goal_unit_on(on, i, j, id);
        }
        if do_ground {
            list.pathfinder.set_goal_unit(i, j, id);
        }
    }
    Ok(())
}

/// Whether a unit on the layer takes the layer's cells, and the ground's
/// (`updateGoal` and `updatePos`): the ground's only on the ground, the
/// layer's otherwise, and both where it touches a bridge's end
/// (`TerrainLogic::objectInteractsWithBridgeEnd`: the first bridge of
/// that layer, a cell's half more than the unit's minor radius around
/// it, and near the bridge's height).
fn cells_to_do(list: &ObjectList, object: usize, layer: u8) -> io::Result<(bool, bool)> {
    if layer == LAYER_GROUND {
        return Ok((false, true));
    }
    let o = &list.objects[object];
    let Some(bridge) = list.bridges.iter().rev().find(|b| b.layer == layer) else {
        return Ok((true, false));
    };
    let [x, y, z] = o.position;
    let radius = o.geometry.minor_radius + PATHFIND_CELL_SIZE_F / 2.0;
    let bounds = [[x - radius, y - radius], [x + radius, y + radius]];
    if !bridge.is_cell_on_end(bounds) {
        return Ok((true, false));
    }
    let delta = (z - bridge.bridge_height(x, y)?).abs();
    Ok((true, delta <= layer::LAYER_Z_CLOSE_ENOUGH_F))
}

/// `Pathfinder::updateAircraftGoal`: an aircraft that adjusts its
/// destination (one hovering or on wings) claims its goal's cells. It
/// first gives up any old goal; with no current locomotor,
/// `isAircraftThatAdjustsDestination` is false, so it claims nothing.
fn update_aircraft_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
) -> io::Result<()> {
    remove_goal(list, ctx, object)?;
    let module = ai_module(list, object).expect("an AI module");
    let o = &list.objects[object];
    let ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    if is_doing_ground_movement(list, ctx, object, ai)? {
        return Ok(());
    }
    if !destination::is_aircraft_that_adjusts_destination(ctx, ai) {
        return Ok(());
    }
    let (radius, center) = radius_and_center(&o.geometry);
    let new_cell = goal_cell(pos, center);
    if new_cell == ai.pathfind_goal_cell {
        return Ok(());
    }
    let id = o.id;
    ai_state(list, object, module).pathfind_goal_cell = new_cell;
    for (i, j) in claimed(new_cell, radius, center) {
        if list.pathfinder.cell(i, j).is_some() {
            list.pathfinder.set_goal_aircraft(i, j, id);
        }
    }
    Ok(())
}

/// `Pathfinder::removeGoal`: a mobile AI unit gives up the cells it
/// claimed, at least those one cell around its goal.
pub(crate) fn remove_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "IMMOBILE") {
        return Ok(());
    }
    let Some(module) = ai_module(list, object) else {
        return Ok(());
    };
    let (mut radius, center) = radius_and_center(&o.geometry);
    if radius == 0 {
        radius += 1;
    }
    let id = o.id;
    let ai = ai_state(list, object, module);
    let goal = ai.pathfind_goal_cell;
    if goal == [-1, -1] {
        return Ok(());
    }
    ai.pathfind_goal_cell = [-1, -1];
    if goal[0] < 0 || goal[1] < 0 {
        return Ok(());
    }
    let destination = ai.destination_layer.unwrap_or(LAYER_GROUND);
    for (i, j) in claimed(goal, radius, center) {
        let Some(cell) = list.pathfinder.cell(i, j) else {
            continue;
        };
        let (unit, aircraft) = cell.info.map_or((INVALID_ID, INVALID_ID), |info| {
            (info.goal_unit, info.goal_aircraft)
        });
        if unit == id {
            list.pathfinder.set_goal_unit(i, j, INVALID_ID);
        }
        if aircraft == id {
            list.pathfinder.set_goal_aircraft(i, j, INVALID_ID);
        }
        if destination != LAYER_GROUND {
            let pf = &mut list.pathfinder;
            let on = pf.cell_layer(destination, i, j).expect("a cell on the map");
            let on_layer = pf
                .get_on(on, i, j)
                .info
                .is_some_and(|info| info.goal_unit == id);
            if on_layer {
                pf.set_goal_unit_on(on, i, j, INVALID_ID);
            }
        }
    }
    Ok(())
}

/// `Pathfinder::updatePos`: a mobile AI unit moving on the ground stands
/// on the cells around the one holding it (in the middle of cells) or the
/// nearest corner, leaving those it stood on when the cell changes; one
/// not moving on the ground leaves its cells. On a layer, it stands on
/// that layer's cells, and the ground's too at a bridge's end.
pub fn update_pos(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
) -> io::Result<()> {
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "IMMOBILE") || !list.pathfinder.map_ready {
        return Ok(());
    }
    let Some(module) = ai_module(list, object) else {
        return Ok(());
    };
    let ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let current = ai.pathfind_cur_cell;
    if !is_doing_ground_movement(list, ctx, object, ai)? {
        if current[0] >= 0 && current[1] >= 0 {
            remove_pos(list, ctx, object)?;
        }
        return Ok(());
    }
    let layer = o.layer;
    let (radius, center) = radius_and_center(&o.geometry);
    let new_cell = goal_cell(pos, center);
    if new_cell == current {
        return Ok(());
    }
    let (do_layer, do_ground) = cells_to_do(list, object, layer)?;
    let id = o.id;
    ai_state(list, object, module).pathfind_cur_cell = new_cell;
    if current[0] >= 0 && current[1] >= 0 {
        leave_cells(list, current, radius, center, id, layer);
    }
    for (i, j) in claimed(new_cell, radius, center) {
        let Some(on) = list.pathfinder.cell_layer(layer, i, j) else {
            continue;
        };
        if do_layer {
            list.pathfinder.set_pos_unit_on(on, i, j, id);
        }
        if do_ground {
            list.pathfinder.set_pos_unit(i, j, id);
        }
    }
    Ok(())
}

/// The unit leaves the cells around `cell` it stands on, of its layer and
/// the ground.
fn leave_cells(
    list: &mut ObjectList,
    cell: [i32; 2],
    radius: i32,
    center: bool,
    id: ObjectId,
    layer: u8,
) {
    for (i, j) in claimed(cell, radius, center) {
        let Some(on) = list.pathfinder.cell_layer(layer, i, j) else {
            continue;
        };
        for on in [on, LAYER_GROUND] {
            let pf = &mut list.pathfinder;
            let standing = pf
                .get_on(on, i, j)
                .info
                .is_some_and(|info| info.pos_unit == id);
            if standing {
                pf.set_pos_unit_on(on, i, j, INVALID_ID);
            }
        }
    }
}

/// `Pathfinder::removePos`: a mobile AI unit leaves the cells it stands
/// on.
pub fn remove_pos(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "IMMOBILE") || !list.pathfinder.map_ready {
        return Ok(());
    }
    let Some(module) = ai_module(list, object) else {
        return Ok(());
    };
    let (radius, center) = radius_and_center(&o.geometry);
    let (id, layer) = (o.id, o.layer);
    let ai = ai_state(list, object, module);
    let current = ai.pathfind_cur_cell;
    ai.pathfind_cur_cell = [-1, -1];
    if current[0] < 0 || current[1] < 0 {
        return Ok(());
    }
    leave_cells(list, current, radius, center, id, layer);
    Ok(())
}

/// `Pathfinder::removeUnitFromPathfindMap`: the unit's position, then
/// its goal.
pub fn remove_unit_from_pathfind_map(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    remove_pos(list, ctx, object)?;
    remove_goal(list, ctx, object)
}

/// `Pathfinder::goalPosition`: where an AI unit's goal cell puts it, in
/// the middle of the cell or near its corner, on the ground.
pub(crate) fn goal_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<[f32; 3]> {
    let module = ai_module(list, object)?;
    let o = &list.objects[object];
    let ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let (_, center) = radius_and_center(&o.geometry);
    let [x, y] = ai.pathfind_goal_cell;
    if x < 0 || y < 0 {
        return None;
    }
    destination::adjust_coord_to_cell(list, ctx, [x, y], center, LAYER_GROUND).ok()
}

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

#[cfg(test)]
mod link_tests {
    use super::Link;
    use crate::sx::Sx;
    use iron_dunes_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;

    fn saved<T: Sx>(mut value: T) -> Vec<u8> {
        let mut x = XferSave::new(Cursor::new(Vec::new()));
        value.sx(&mut x).expect("saved");
        x.into_inner().into_inner()
    }

    /// A link saves as the `Option<usize>` it stands for and loads back.
    #[test]
    fn a_link_saves_as_its_option_and_loads_back() {
        for at in [
            None,
            Some(0),
            Some(1),
            Some(123_456),
            Some(u32::MAX as usize - 1),
        ] {
            let link = Link::from(at);
            assert_eq!(link.get(), at);
            assert_eq!(link.is_some(), at.is_some());
            let bytes = saved(link);
            assert_eq!(bytes, saved(at));
            let mut loaded = Link::NONE;
            loaded
                .sx(&mut XferLoad::new(Cursor::new(bytes)))
                .expect("loaded");
            assert_eq!(loaded, link);
        }
        assert_eq!(std::mem::size_of::<Link>(), 4);
    }

    /// A cell keeps its search's movement answer in 64 bytes, so a
    /// search reads both from the same place.
    #[test]
    fn a_cell_and_its_movement_answer_take_64_bytes() {
        assert_eq!(std::mem::size_of::<super::PathfindCell>(), 64);
    }

    /// `getACellInfo` takes the free list's head, and `releaseACellInfo`
    /// puts a slot back at its head, whatever the pool read ahead of the
    /// next take.
    #[test]
    fn the_pool_takes_the_last_released_slot_first() {
        let mut pool = super::InfoPool::default();
        let a = pool.take(10).expect("a slot");
        let b = pool.take(11).expect("a slot");
        let c = pool.take(12).expect("a slot");
        assert_eq!((a.slot, b.slot, c.slot), (0, 1, 2));
        pool.give_back(a);
        pool.give_back(c);
        assert_eq!(pool.take(13).expect("a slot").slot, 2);
        assert_eq!(pool.take(14).expect("a slot").slot, 0);
        assert_eq!(pool.take(15).expect("a slot").slot, 3);
        assert_eq!(pool.cell[3], super::Link::to(15));
        assert!(!pool.free[0] && !pool.free[2] && pool.free[4]);
    }
}
