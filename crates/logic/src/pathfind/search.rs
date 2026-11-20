// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Pathfinder::findPath`: an A* search over the zone blocks (`findHierarchicalPath`) marks the blocks a path may
//! cross cheaply, then an A* search over the cells finds the path, which
//! is built back from the goal and optimized by line of sight. The
//! searches take their cells' infos from the same pool as obstacles and
//! units, and give them back as they end.
use super::destination::{
    adjust_coord_to_cell, can_crush_or_squish, check_destination, check_for_adjust,
    client_safe_quick_does_path_exist, is_obstacle_present, known_zones, valid_movement_position,
    world_to_cell,
};
use super::layer::LAYER_INVALID;
use super::path::Path;
use super::zone::ZONE_BLOCK_SIZE;
use super::{
    ai_module, radius_and_center, valid_surfaces_for_cell_type, CellFlags, CellType, Link,
    PathfindCell, Pathfinder, INV_PATHFIND_CELL_SIZE_F, PATHFIND_CELL_SIZE_F,
};
use crate::ai::attack::{
    attack_distance_to_position, goal_pos_within_attack_range_to_position,
    is_attack_view_blocked_at, is_attack_view_blocked_at_position,
};
use crate::ai::chase::{
    attack_distance, is_goal_pos_within_attack_range, is_significantly_above_terrain,
};
use crate::contain::relationship;
use crate::module::{AiStateId, ModuleState};
use crate::object::{
    layer_for_destination, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
    LAYER_WALL,
};
use crate::partition::{closest_object_to_position_by_sphere, real_to_int_floor};
use crate::player::{PlayerType, Relationship};
use crate::terrain::{ground_height, line_in_region};
use crate::upgrade::controlling_player;
use iron_dunes_data::weapon::WeaponTemplate;
use std::io;

/// `COST_ORTHOGONAL` and `COST_DIAGONAL`.
const COST_ORTHOGONAL: u32 = 10;
const COST_DIAGONAL: u32 = 14;

/// `PATHFIND_CELLS_PER_FRAME`: the cells the queue's searches may give
/// back in a frame before it waits for the next.
pub const PATHFIND_CELLS_PER_FRAME: i32 = 5000;

/// The neighbors `examineNeighboringCells` tries, orthogonal first.
const DELTA: [[i32; 2]; 8] = [
    [1, 0],
    [0, 1],
    [-1, 0],
    [0, -1],
    [1, 1],
    [-1, 1],
    [-1, -1],
    [1, -1],
];

/// The `checkForMovement` answers of one search, by ground cell: within a
/// search they cannot change, since it moves no unit and marks no cell's
/// units, and the examined cells and the lines to the goal ask of the same
/// cells many times over. A new generation starts with each search's open
/// list; each ground cell holds its answer and the generation it was given
/// in ([`super::MovementSlot`]), beside what the search reads of the cell
/// anyway. Derived data, so two pathfinders compare equal whatever it holds.
///
/// The same generation also keeps each ground cell's line-walk verdict
/// ([`examine_cell_on_line`]'s checks that depend only on the cell, the
/// searcher and the pathfinder's settings), valid while those settings
/// stay as they were when the generation's first verdict was given.
#[derive(Clone, Default)]
pub struct MovementMemo {
    generation: u32,
    /// What this generation's line verdicts were given under.
    line_key: Option<LineKey>,
    /// The key changed within the generation: no verdict is used again.
    line_mixed: bool,
    /// Counts changes to the zone blocks' passable marks, which the
    /// verdicts read.
    passable_epoch: u32,
    /// [`clear_cell_for_diameter`]'s answers for ground cells during one
    /// [`find_ground_path`].
    clear: ClearMemo,
}

/// [`clear_cell_for_diameter`]'s answers for the ground cells inside the
/// map during one [`find_ground_path`] (port-only). The search changes no
/// cell's kind, flags or standing unit, and no object, so a cell's answer
/// for a diameter and crusher holds until the search ends.
#[derive(Clone, Default)]
struct ClearMemo {
    /// The running search's stamp; 0 when none runs.
    stamp: u32,
    /// The last stamp given out.
    last: u32,
    /// By ground cell: the stamp, the diameter, the crusher and the answer
    /// (`stamp << 32 | diameter << 16 | crusher << 15 | answer`).
    answers: Vec<std::cell::Cell<u64>>,
}

impl ClearMemo {
    fn begin(&mut self, cells: usize) {
        self.last = self.last.wrapping_add(1);
        if self.last == 0 || self.answers.len() != cells {
            self.last = 1;
            self.answers.clear();
            self.answers.resize(cells, std::cell::Cell::new(0));
        }
        self.stamp = self.last;
    }

    /// The key of an answer, if the memo keeps it.
    fn key(&self, diameter: i32, crusher: bool) -> Option<u64> {
        (self.stamp != 0 && (0..0x8000).contains(&diameter)).then(|| {
            u64::from(self.stamp) << 32 | (diameter as u64) << 16 | u64::from(crusher) << 15
        })
    }
}

/// The searcher's and pathfinder's settings a line verdict reads.
#[derive(Clone, Copy, PartialEq, Eq)]
struct LineKey {
    surfaces: u32,
    crusher: bool,
    is_human: bool,
    ignore_obstacle: ObjectId,
    fixed: bool,
    passable_epoch: u32,
}

/// [`super::MovementSlot::line`]: no verdict in this generation.
pub(crate) const LINE_UNKNOWN: u8 = 0;
/// The cell passes the line walk's checks.
const LINE_PASS: u8 = 1;
/// The cell stops the line walk.
const LINE_STOP: u8 = 2;

impl PartialEq for MovementMemo {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for MovementMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MovementMemo")
    }
}

impl MovementMemo {
    /// Forget the last search's answers: true when the generations ran
    /// out and the cells' stamps must be cleared.
    fn next_search(&mut self) -> bool {
        self.line_key = None;
        self.line_mixed = false;
        self.generation = self.generation.wrapping_add(1);
        if self.generation == 0 {
            self.generation = 1;
            return true;
        }
        false
    }

    /// Whether this generation's line verdicts were given under `key`
    /// (the first asked sets it); a different key ends their use for the
    /// rest of the generation.
    fn line_usable(&mut self, key: LineKey) -> bool {
        if self.line_mixed || self.generation == 0 {
            return false;
        }
        match self.line_key {
            None => {
                self.line_key = Some(key);
                true
            }
            Some(k) if k == key => true,
            Some(_) => {
                self.line_mixed = true;
                false
            }
        }
    }
}

/// `TCheckMovementInfo`'s output.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Movement {
    /// `allyFixedCount`: at most the cells a unit's radius covers, and
    /// only its sign is asked, so 16 bits keep the cell at 64 bytes.
    ally_fixed_count: u16,
    enemy_fixed: bool,
    ally_moving: bool,
    ally_goal: bool,
}

/// What a search knows of the unit it is for.
struct Searcher {
    object: usize,
    /// The AI's ignored obstacle (`getIgnoredObstacleID`).
    ignore: ObjectId,
    surfaces: u32,
    crusher: bool,
    is_human: bool,
    radius: i32,
    center: bool,
    /// Whether the unit is `KINDOF_INFANTRY`, which `checkForMovement`
    /// asks of it for each cell.
    infantry: bool,
}

/// Whether an object's template is `KINDOF_INFANTRY`.
fn is_infantry(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "INFANTRY"
    )
}

impl Pathfinder {
    /// A search's cell on a layer but the ground, by what follows the
    /// ground's cells: its layer and its index in that layer's cells.
    fn layer_cell(&self, at: usize) -> (usize, usize) {
        let mut offset = at - self.cells.len();
        for (l, layer) in self.layers.iter().enumerate() {
            if offset < layer.cells.len() {
                return (l, offset);
            }
            offset -= layer.cells.len();
        }
        unreachable!("a layer's cell");
    }

    /// `PathfindCell::getLayer`.
    fn layer_of(&self, at: usize) -> u8 {
        if at < self.cells.len() {
            return LAYER_GROUND;
        }
        self.layer_cell(at).0 as u8
    }

    fn c(&self, at: usize) -> &PathfindCell {
        if at < self.cells.len() {
            return &self.cells[at];
        }
        let (l, i) = self.layer_cell(at);
        &self.layers[l].cells[i]
    }

    fn c_mut(&mut self, at: usize) -> &mut PathfindCell {
        if at < self.cells.len() {
            return &mut self.cells[at];
        }
        let (l, i) = self.layer_cell(at);
        &mut self.layers[l].cells[i]
    }

    /// `Pathfinder::getCell`: the search's handle for the cell at a place
    /// of a layer, which is the ground's where the layer has none.
    fn on(&self, layer: u8, x: i32, y: i32) -> Option<usize> {
        let on = self.cell_layer(layer, x, y)?;
        if on == LAYER_GROUND {
            return Some(self.at(x, y));
        }
        let before: usize = self.layers[..on as usize]
            .iter()
            .map(|l| l.cells.len())
            .sum();
        let layer = &self.layers[on as usize];
        Some(self.cells.len() + before + layer.at(x - layer.origin[0], y - layer.origin[1]))
    }

    /// The indexes of a search's cell (`getXIndex` and `getYIndex`, from
    /// its info).
    fn xy(&self, at: usize) -> [i32; 2] {
        if let Some((alias, xy)) = self.start_alias {
            if alias == at {
                return xy;
            }
        }
        if at >= self.cells.len() {
            let (l, i) = self.layer_cell(at);
            let layer = &self.layers[l];
            let column = layer.size[1] as usize;
            return [
                layer.origin[0] + (i / column) as i32,
                layer.origin[1] + (i % column) as i32,
            ];
        }
        let column = (self.extent_hi[1] + 1) as usize;
        [(at / column) as i32, (at % column) as i32]
    }

    /// [`Self::xy`] of a cell the caller found at `known` (by
    /// [`Self::on`]), without dividing its index back: the place itself,
    /// unless the cell is the start's alias.
    #[inline]
    fn xy_at(&self, at: usize, known: [i32; 2]) -> [i32; 2] {
        if let Some((alias, xy)) = self.start_alias {
            if alias == at {
                return xy;
            }
        }
        debug_assert_eq!(known, self.xy(at), "a cell's known place");
        known
    }

    /// The index of a cell on the map.
    fn index(&self, x: i32, y: i32) -> Option<usize> {
        self.cell(x, y).map(|_| self.at(x, y))
    }

    fn info(&self, at: usize) -> &super::CellInfo {
        self.c(at).info.as_ref().expect("a cell's info")
    }

    fn info_mut(&mut self, at: usize) -> &mut super::CellInfo {
        self.c_mut(at).info.as_mut().expect("a cell's info")
    }

    /// The slot of a cell's info, as a link to it.
    fn link(&self, at: usize) -> Link {
        Link::to(usize::from(self.info(at).slot))
    }

    /// `m_cell` of a slot: the cell that last took it, none once the
    /// open list's walk cut a dangling link to it.
    fn slot_cell(&self, slot: usize) -> Option<usize> {
        self.pool.cell[slot].get()
    }

    /// Whether a slot holds the info of a cell this search put on its
    /// open list.
    fn slot_listed(&self, slot: usize) -> bool {
        !self.pool.free[slot]
            && self
                .slot_cell(slot)
                .is_some_and(|at| self.open_runs.current(at))
    }

    /// The info in a slot: its cell's, or what it held when released.
    fn slot_info_mut(&mut self, slot: usize) -> &mut super::CellInfo {
        if self.pool.free[slot] {
            return &mut self.pool.released[slot];
        }
        let at = self.slot_cell(slot).expect("a held slot's cell");
        let info = self.info_mut(at);
        debug_assert_eq!(usize::from(info.slot), slot, "a slot's cell holds it");
        info
    }

    /// `getNextOpen`: the cell of the info the cell's info links next.
    fn next_open(&self, at: usize) -> Option<usize> {
        self.info(at)
            .next_open
            .get()
            .and_then(|s| self.slot_cell(s))
    }

    /// `getParentCell`: the cell of the info the cell's info names its
    /// parent, none when the cell has no info.
    fn parent_of(&self, at: usize) -> Option<usize> {
        self.c(at)
            .info
            .and_then(|i| i.path_parent.get())
            .and_then(|s| self.slot_cell(s))
    }

    /// Whether a cell is on the open or closed list.
    fn on_list(&self, at: usize) -> bool {
        self.c(at).info.is_some_and(|i| i.open || i.closed)
    }

    fn allocate(&mut self, at: usize) -> bool {
        let xy = self.xy(at);
        self.allocate_xy(at, xy)
    }

    /// [`Self::allocate`] of a cell whose [`Self::xy`] is `xy`.
    fn allocate_xy(&mut self, at: usize, [x, y]: [i32; 2]) -> bool {
        self.allocate_info_on(self.layer_of(at), x, y)
    }

    fn release(&mut self, at: usize) {
        let [x, y] = self.xy(at);
        self.release_info_on(self.layer_of(at), x, y);
    }

    /// `PathfindZoneManager::isPassable`: whether a cell's block is
    /// marked passable.
    fn is_passable(&self, x: i32, y: i32) -> bool {
        let zones = &self.zones;
        let [bx, by] = [x / ZONE_BLOCK_SIZE, y / ZONE_BLOCK_SIZE];
        if bx < 0 || bx >= zones.block_extent[0] || by < 0 || by >= zones.block_extent[1] {
            return false;
        }
        !zones.blocks[(bx * zones.block_extent[1] + by) as usize].not_passable
    }

    /// `PathfindZoneManager::setPassable`.
    fn set_passable(&mut self, x: i32, y: i32, passable: bool) {
        self.movement_memo.passable_epoch = self.movement_memo.passable_epoch.wrapping_add(1);
        let zones = &mut self.zones;
        let [bx, by] = [x / ZONE_BLOCK_SIZE, y / ZONE_BLOCK_SIZE];
        if bx < 0 || bx >= zones.block_extent[0] || by < 0 || by >= zones.block_extent[1] {
            return;
        }
        zones.blocks[(bx * zones.block_extent[1] + by) as usize].not_passable = !passable;
    }

    /// `clearPassableFlags` and `setAllPassable`.
    fn set_all_passable(&mut self, passable: bool) {
        self.movement_memo.passable_epoch = self.movement_memo.passable_epoch.wrapping_add(1);
        for block in &mut self.zones.blocks {
            block.not_passable = !passable;
        }
    }

    /// `PathfindZoneManager::getBlockZone`: a cell's zone within its
    /// block.
    fn block_zone(&self, surfaces: u32, crusher: bool, x: i32, y: i32) -> u16 {
        let zones = &self.zones;
        let [bx, by] = [x / ZONE_BLOCK_SIZE, y / ZONE_BLOCK_SIZE];
        if bx < 0 || bx >= zones.block_extent[0] || by < 0 || by >= zones.block_extent[1] {
            return 0;
        }
        let block = &zones.blocks[(bx * zones.block_extent[1] + by) as usize];
        let zone = block.effective_zone(surfaces, crusher, self.cells[self.at(x, y)].zone);
        if zone as usize >= zones.max_zone {
            return super::zone::UNINITIALIZED_ZONE;
        }
        zone
    }

    /// `PathfindCell::startPathfind`: the first cell of a search, on the
    /// open list, costing what it is from the goal.
    fn start_pathfind(&mut self, at: usize, goal: Option<usize>) {
        let fixed = self.failover.use_fixed;
        let total = goal.map_or(0, |goal| self.cost_to_goal(at, goal));
        let info = self.info_mut(at);
        info.next_open = Link::NONE;
        info.prev_open = Link::NONE;
        info.path_parent = Link::NONE;
        info.cost_so_far = 0;
        info.total_cost = total as u16;
        // The crash-fixed pathfinding puts the cell on its list after.
        info.open = !fixed;
        info.closed = false;
    }

    /// Whether this generation's line verdicts may be read for a walk of
    /// the searcher's ([`MovementMemo::line_usable`]).
    fn line_memo_usable(&mut self, s: &Searcher) -> bool {
        let key = LineKey {
            surfaces: s.surfaces,
            crusher: s.crusher,
            is_human: s.is_human,
            ignore_obstacle: self.ignore_obstacle,
            fixed: self.failover.use_fixed,
            passable_epoch: self.movement_memo.passable_epoch,
        };
        self.movement_memo.line_usable(key)
    }

    /// [`examine_cell_on_line`] of a ground walk's step from `from` to
    /// `at` when the line verdicts may be read: `Some(true)` to stop where
    /// the cell's verdict is to stop, `Some(false)` to go on where it
    /// passes and the cell is already on a list at no more than the
    /// step's cost (its blocked-by-ally mark cleared), and none where the
    /// step needs the full examination.
    #[inline]
    fn line_step_known(&mut self, from: usize, at: usize) -> Option<bool> {
        let slot = &self.cells[at].movement;
        if slot.stamp != self.movement_memo.generation {
            return None;
        }
        match slot.line {
            LINE_STOP => return Some(true),
            LINE_PASS => {}
            _ => return None,
        }
        if self.start_alias.is_some_and(|(alias, _)| alias == at) {
            return None;
        }
        let from_cost = self.cells[from].info.as_ref()?.cost_so_far;
        let new_cost = (f32::from(from_cost) + 0.5 * COST_ORTHOGONAL as f32) as u32;
        let fixed = self.failover.use_fixed;
        let PathfindCell { info, own, .. } = &mut self.cells[at];
        let info = info
            .as_mut()
            .filter(|i| (i.open || i.closed) && u32::from(i.cost_so_far) <= new_cost)?;
        if fixed {
            own.set_blocked_by_ally(false);
        } else {
            info.blocked_by_ally = false;
        }
        Some(false)
    }

    /// `putOnSortedOpenList`: before the first cell that costs more.
    /// The open list's place for the cell, as the walk finds it.
    fn put_on_sorted_open_list(&mut self, at: usize) {
        let cost = self.info(at).total_cost;
        let me = self.link(at);
        // A head without an info, where both builds would crash reading
        // its cost, is taken for an empty list (port-only).
        let head = self.open_list.filter(|&h| self.c(h).info.is_some());
        match head {
            None => {
                self.open_runs.clear();
                self.open_list = Some(at);
                let info = self.info_mut(at);
                info.prev_open = Link::NONE;
                info.next_open = Link::NONE;
            }
            Some(list) => {
                // The runs place a cell as the walk does while they
                // describe the list and the walk cannot reach its cap.
                // The crash-fixed pathfinding's insertion sorts
                // (`forwardInsertionSort` and `reverseInsertionSort`,
                // community `PathfindCell.cpp:544-636`) place a cell after
                // the last that costs no more, as the runs do, and have no
                // cap.
                let fixed = self.failover.use_fixed;
                let walk = self.open_runs.stale()
                    || (!fixed && self.open_runs.len() >= PATHFIND_CELLS_PER_FRAME as usize);
                let (last, c) = if walk {
                    self.walk_open_list(cost, !fixed)
                } else {
                    let last = self.open_runs.after(cost);
                    let c = match last {
                        Some(last) => self.next_open(last),
                        None => Some(list),
                    };
                    #[cfg(debug_assertions)]
                    assert_eq!(
                        (last, c),
                        self.walk_open_list(cost, !fixed),
                        "the open list's runs"
                    );
                    (last, c)
                };
                match c {
                    // Insert just before `c`, by its info's links.
                    Some(c) => {
                        let prev = self.info(c).prev_open;
                        match prev.get() {
                            Some(p) => self.slot_info_mut(p).next_open = me,
                            None => self.open_list = Some(at),
                        }
                        self.info_mut(at).prev_open = prev;
                        self.info_mut(c).prev_open = me;
                        let c_link = self.link(c);
                        self.info_mut(at).next_open = c_link;
                    }
                    // Append after the last cell.
                    None => {
                        let last = last.expect("a cell before the end");
                        self.info_mut(last).next_open = me;
                        let last_link = self.link(last);
                        let info = self.info_mut(at);
                        info.prev_open = last_link;
                        info.next_open = Link::NONE;
                    }
                }
            }
        }
        self.open_runs.insert(at, cost);
        let info = self.info_mut(at);
        info.open = true;
        info.closed = false;
    }

    /// The oracle's walk (`forwardInsertionSortRetailCompatible`,
    /// community `PathfindCell.cpp:484-540`): the last cell on the open
    /// list that costs no more than `cost` (none for the head), and the
    /// cell after it (none for the end). It stops after
    /// `PATHFIND_CELLS_PER_FRAME` cells, and cuts a link to an info whose
    /// cell has none, which retail would follow into a crash. Without
    /// `retail`, the crash-fixed pathfinding's walk: no cap and no cut.
    fn walk_open_list(&mut self, cost: u16, retail: bool) -> (Option<usize>, Option<usize>) {
        let (mut c, mut last, mut count) = (self.open_list, None, 0);
        while let Some(ci) = c {
            // Past the head, a cell without an info is reached only by a
            // crash-fixed list with a stale link, whose walk would crash:
            // the port ends the list there.
            let Some(info) = self.c(ci).info else {
                c = None;
                break;
            };
            if (retail && count >= PATHFIND_CELLS_PER_FRAME) || info.total_cost > cost {
                break;
            }
            if let Some(next) = self.info(ci).next_open.get().filter(|_| retail) {
                let dangling = self.pool.cell[next]
                    .get()
                    .is_none_or(|n| self.c(n).info.is_none());
                if dangling {
                    self.pool.cell[next] = Link::NONE;
                    self.info_mut(ci).next_open = Link::NONE;
                }
            }
            count += 1;
            last = Some(ci);
            c = self.next_open(ci);
        }
        (last, c)
    }

    /// A search's open list of just `at`.
    fn open_with(&mut self, at: usize) {
        if self.movement_memo.next_search() {
            for cell in &mut self.cells {
                cell.movement.stamp = 0;
            }
        }
        // `m_openList.reset(parentCell)`, or with the crash-fixed
        // pathfinding `m_openList.reset()` and `putOnSortedOpenList`.
        if self.failover.use_fixed {
            self.open_list = None;
            self.put_on_sorted_open_list(at);
            return;
        }
        self.open_runs.clear();
        self.open_list = Some(at);
        let cost = self.info(at).total_cost;
        self.open_runs.insert(at, cost);
    }

    /// Unlinks a cell from the open or closed list, returning the list.
    fn unlink(&mut self, at: usize, list: Option<usize>) -> Option<usize> {
        let (prev, next) = (self.info(at).prev_open, self.info(at).next_open);
        if let Some(n) = next.get() {
            self.slot_info_mut(n).prev_open = prev;
        }
        let list = match prev.get() {
            Some(p) => {
                self.slot_info_mut(p).next_open = next;
                list
            }
            None => self.next_open(at),
        };
        let info = self.info_mut(at);
        info.next_open = Link::NONE;
        info.prev_open = Link::NONE;
        list
    }

    /// `removeFromOpenList`.
    fn remove_from_open_list(&mut self, at: usize) {
        let info = *self.info(at);
        // A neighbour's slot that no longer holds a cell of this search's
        // list (a search out of infos left it linked) takes the write the
        // original's pointer does, and the runs no longer describe the
        // list.
        let foreign = |s: Link| s.get().is_some_and(|s| !self.slot_listed(s));
        if foreign(info.prev_open) || foreign(info.next_open) {
            self.open_runs.mark_stale();
        }
        let prev = info.prev_open.get().and_then(|s| self.slot_cell(s));
        self.open_runs.remove(at, prev);
        self.open_list = self.unlink(at, self.open_list);
        self.info_mut(at).open = false;
    }

    /// A search's next cell: the open list's head, off the list. A head
    /// without an info, which a dangling link left there and both builds
    /// would crash reading, ends the search after the switch to the
    /// crash-fixed pathfinding (port-only: the community build catches a
    /// head without an info only before `checkPathCost`'s insertion).
    fn pop_open(&mut self) -> Option<usize> {
        let head = self.open_list?;
        if self.c(head).info.is_none() {
            if !self.failover.use_fixed {
                self.switch_to_fixed();
            } else {
                self.open_list = None;
                self.open_runs.clear();
            }
            return None;
        }
        self.remove_from_open_list(head);
        Some(head)
    }

    /// `removeFromClosedList`.
    fn remove_from_closed_list(&mut self, at: usize) {
        self.closed_list = self.unlink(at, self.closed_list);
        self.info_mut(at).closed = false;
    }

    /// `putOnClosedList`: at the head, if not on it already.
    fn put_on_closed_list(&mut self, at: usize) {
        if self.info(at).closed {
            return;
        }
        let list = self.closed_list;
        let me = self.link(at);
        let head = list.map(|head| self.link(head));
        let info = self.info_mut(at);
        info.closed = true;
        info.prev_open = Link::NONE;
        info.next_open = head.unwrap_or(Link::NONE);
        // The oracle skips a head without an info, where retail would
        // crash (community `PathfindCell.cpp:760-776`).
        if let Some(info) = list.and_then(|head| self.c_mut(head).info.as_mut()) {
            info.prev_open = me;
        }
        self.closed_list = Some(at);
    }

    /// `releaseOpenList` (`open`) and `releaseClosedList`: each cell
    /// leaves the list, losing the one list's flag, and gives back its
    /// info if it can. The count of cells.
    ///
    /// A cell on the list without an info, where retail dereferences
    /// null, switches to the crash-fixed pathfinding and stops the walk,
    /// the cells to be cleaned once the list is let go (community
    /// `PathfindCell.cpp:686-740`). Once switched, the community build
    /// would dereference it; the port stops the walk there too.
    fn release_list(&mut self, mut list: Option<usize>, open: bool) -> i32 {
        let mut count = 0;
        while let Some(at) = list {
            count += 1;
            if self.c(at).info.is_none() {
                if !self.failover.use_fixed {
                    self.failover.use_fixed = true;
                    self.failover.force_clean = true;
                }
                return count;
            }
            list = self.next_open(at);
            let info = self.info_mut(at);
            info.next_open = Link::NONE;
            info.prev_open = Link::NONE;
            if open {
                info.open = false;
            } else {
                info.closed = false;
            }
            self.release(at);
        }
        count
    }

    /// `cleanOpenAndClosedLists`: the cells given back count toward the
    /// frame's. A list that switched to the crash-fixed pathfinding has
    /// the cells cleaned once it is let go.
    fn clean_open_and_closed_lists(&mut self) {
        let mut count = 0;
        if let Some(open) = self.open_list.take() {
            self.open_runs.clear();
            count += self.release_list(Some(open), true);
        }
        if self.failover.force_clean {
            self.force_clean_cells();
            self.failover.force_clean = false;
        }
        if let Some(closed) = self.closed_list.take() {
            count += self.release_list(Some(closed), false);
        }
        if self.failover.force_clean {
            self.force_clean_cells();
            self.failover.force_clean = false;
        }
        self.cumulative_cells_allocated += count;
    }

    /// The end of a search that keeps no cell of its own: retail gives
    /// back the goal's info and cleans the lists; the crash-fixed
    /// pathfinding cleans the lists, then gives back the last cell the
    /// search took (`parentCell`) and the goal's.
    fn end_search(&mut self, parent: usize, goal: usize) {
        if !self.failover.use_fixed {
            self.release(goal);
            self.clean_open_and_closed_lists();
        } else {
            self.clean_open_and_closed_lists();
            self.release(parent);
            self.release(goal);
        }
    }

    /// A hierarchical search out of infos for a bridge's cells, where
    /// retail goes on into a crash: the switch to the crash-fixed
    /// pathfinding, whose own search lets go of its lists and the goal's
    /// info (community `AIPathfind.cpp:3860-3871`).
    fn out_of_hierarchical_infos(&mut self, goal: usize) {
        if !self.failover.use_fixed {
            self.switch_to_fixed();
        } else {
            self.clean_open_and_closed_lists();
            self.release(goal);
        }
    }

    /// The end of a search that found its path at `parent`: retail gives
    /// back its info and cleans the lists; the crash-fixed pathfinding
    /// cleans the lists first.
    fn end_found_search(&mut self, parent: usize) {
        if !self.failover.use_fixed {
            self.release(parent);
            self.clean_open_and_closed_lists();
        } else {
            self.clean_open_and_closed_lists();
            self.release(parent);
        }
    }

    /// `s_useFixedPathfinding = true` and `forceCleanCells`, where a
    /// search finds retail would go on into a crash.
    fn switch_to_fixed(&mut self) {
        self.failover.use_fixed = true;
        self.force_clean_cells();
    }

    /// `Pathfinder::forceCleanCells` (community `AIPathfind.cpp:116-145`):
    /// every info but the pool's last leaves its lists
    /// (`forceCleanPathFindCellInfos`), the lists empty, and each ground
    /// cell, row by row, loses an obstacle that got no info and gives back
    /// its info if it can. The frame's end announces it.
    fn force_clean_cells(&mut self) {
        self.failover.announce = true;
        let slots = self.pool.cell.len().saturating_sub(1);
        for slot in 0..slots {
            let info = self.slot_info_mut(slot);
            info.next_open = Link::NONE;
            info.prev_open = Link::NONE;
            info.open = false;
            info.closed = false;
        }
        self.open_list = None;
        self.closed_list = None;
        self.open_runs.clear();
        let [hx, hy] = self.extent_hi;
        for j in 0..=hy {
            for i in 0..=hx {
                let at = self.at(i, j);
                let cell = &mut self.cells[at];
                if cell.is_obstruction_invalid() {
                    cell.clear_obstruction();
                }
                // By place, not by `release`: a search's start alias
                // would name another cell.
                if cell.info.is_some() {
                    self.release_info_on(LAYER_GROUND, i, j);
                }
            }
        }
    }

    /// `isBlockedByAlly`: the cell's own with the crash-fixed
    /// pathfinding, else its info's.
    fn is_blocked_by_ally(&self, at: usize) -> bool {
        if self.failover.use_fixed {
            return self.c(at).own.blocked_by_ally();
        }
        self.info(at).blocked_by_ally
    }

    /// `setBlockedByAlly`, where [`Self::is_blocked_by_ally`] reads.
    fn set_blocked_by_ally(&mut self, at: usize, blocked: bool) {
        if self.failover.use_fixed {
            self.c_mut(at).own.set_blocked_by_ally(blocked);
            return;
        }
        self.info_mut(at).blocked_by_ally = blocked;
    }

    /// `costToGoal`: ten a cell along the longer axis, five along the
    /// shorter.
    fn cost_to_goal(&self, at: usize, goal: usize) -> u32 {
        cost_to_goal_xy(self.xy(at), self.xy(goal))
    }

    /// `costToHierGoal`: ten a cell in a straight line, rounded.
    fn cost_to_hier_goal(&self, at: usize, goal: usize) -> u32 {
        let ([x, y], [gx, gy]) = (self.xy(at), self.xy(goal));
        let (dx, dy) = (x - gx, y - gy);
        let distance = f64::from(dx * dx + dy * dy).sqrt();
        real_to_int_floor((10.0 * distance + 0.5) as f32) as u32
    }

    /// `PathfindCell::costSoFar`: the parent's cost and a step, more
    /// into a pinched cell, and more for each turn from the parent's own
    /// step.
    fn cost_so_far(&self, at: usize, parent: usize) -> u32 {
        let prev = self.prev_of(parent);
        self.cost_so_far_xy(at, self.xy(at), parent, self.xy(parent), prev)
    }

    /// The place of a parent's own parent for [`Self::cost_so_far`], none
    /// for none or for one without an info, whose turn the community build
    /// does not count, as retail would crash reading its place (community
    /// `PathfindCell.cpp:913-920`).
    fn prev_of(&self, parent: usize) -> Option<[i32; 2]> {
        self.parent_of(parent)
            .filter(|&p| self.c(p).info.is_some())
            .map(|p| self.xy(p))
    }

    /// [`Self::cost_so_far`] with the [`Self::xy`] of the cell, of its
    /// parent and of the parent's own parent (if it has one) known.
    fn cost_so_far_xy(
        &self,
        at: usize,
        [x, y]: [i32; 2],
        parent: usize,
        [px, py]: [i32; 2],
        prev: Option<[i32; 2]>,
    ) -> u32 {
        let prev_dir = [px - x, py - y];
        let parent_cost = u32::from(self.info(parent).cost_so_far);
        let mut cost = if prev_dir[0] == 0 || prev_dir[1] == 0 {
            parent_cost + COST_ORTHOGONAL
        } else {
            parent_cost + COST_DIAGONAL
        };
        if self.c(at).pinched {
            cost += COST_DIAGONAL;
        }
        let mut turns = 0;
        if let Some([qx, qy]) = prev {
            let dir = [qx - px, qy - py];
            if dir != prev_dir {
                let dot = dir[0] * prev_dir[0] + dir[1] * prev_dir[1];
                turns = if dot > 0 {
                    4
                } else if dot == 0 {
                    8
                } else {
                    16
                };
            }
        }
        cost + turns
    }

    /// `setParentCell` and `setParentCellHierarchical`.
    fn set_parent(&mut self, at: usize, parent: usize) {
        let parent = self.link(parent);
        self.info_mut(at).path_parent = parent;
    }
}

/// `costToGoal` between two cells' places: ten a cell along the longer
/// axis, five along the shorter.
#[inline]
fn cost_to_goal_xy([x, y]: [i32; 2], [gx, gy]: [i32; 2]) -> u32 {
    let (dx, dy) = ((x - gx).unsigned_abs(), (y - gy).unsigned_abs());
    if dx > dy {
        COST_ORTHOGONAL * dx + (COST_ORTHOGONAL * dy) / 2
    } else {
        COST_ORTHOGONAL * dy + (COST_ORTHOGONAL * dx) / 2
    }
}

/// `AIUpdateInterface::getIgnoredObstacleID` of a unit's AI.
fn ignored_obstacle(list: &ObjectList, object: usize) -> ObjectId {
    ai_module(list, object).map_or(INVALID_ID, |m| {
        match &list.objects[object].modules[m].state {
            crate::module::ModuleState::Ai(ai) => ai.ignore_obstacle,
            _ => INVALID_ID,
        }
    })
}

/// `AIUpdateInterface::canPathThroughUnits` of a unit's AI.
fn ai_can_path_through_units(list: &ObjectList, object: usize) -> bool {
    ai_module(list, object).is_some_and(|m| match &list.objects[object].modules[m].state {
        crate::module::ModuleState::Ai(ai) => ai.can_path_through_units,
        _ => false,
    })
}

/// `Pathfinder::validMovementPosition` from one cell to another on the
/// ground layer: the cells of the obstacle the pathfinder ignores may
/// be crossed, and a crusher crosses fences; otherwise the cell's type
/// must take one of the surfaces.
fn valid_movement_cell(
    cell: &PathfindCell,
    ignore: ObjectId,
    crusher: bool,
    surfaces: u32,
    fixed: bool,
) -> bool {
    if is_obstacle_present(cell, ignore, fixed) {
        return true;
    }
    if crusher && cell.is_obstacle_fence(fixed) {
        return true;
    }
    valid_surfaces_for_cell_type(cell.kind) & surfaces != 0
}

/// `Pathfinder::checkForMovement`: whether the unit may pass the cells around one (all on the map), counting the allies
/// standing fixed there (or moving, with `consider_transient`), and
/// whether an enemy it cannot crush is. Infantry pass through infantry;
/// an ally with no AI blocks the way.
fn check_for_movement(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    layer: u8,
    cell: [i32; 2],
    consider_transient: bool,
    out: &mut Movement,
) -> bool {
    *out = Movement::default();
    // The original's `ObjectID allies[5]`, `numAllies` of them used.
    let mut allies = [INVALID_ID; 5];
    let mut ally_count = 0;
    let id = list.objects[s.object].id;
    let infantry = s.infantry;
    let above = s.radius + i32::from(s.center);
    for i in cell[0] - s.radius..cell[0] + above {
        for j in cell[1] - s.radius..cell[1] + above {
            let Some(c) = list.pathfinder.cell_on(layer, i, j) else {
                return false;
            };
            let flags = c.flags;
            let pos_unit = c.info.map_or(INVALID_ID, |i| i.pos_unit);
            if matches!(flags, CellFlags::UnitGoal | CellFlags::UnitGoalOtherMoving) {
                out.ally_goal = true;
            }
            // A cell that is only a goal is passed too (its other units
            // add nothing).
            if flags == CellFlags::NoUnits
                || pos_unit == id
                || pos_unit == s.ignore
                || pos_unit == INVALID_ID
            {
                continue;
            }
            let mut check = false;
            let mut unit = None;
            if matches!(
                flags,
                CellFlags::UnitPresentMoving | CellFlags::UnitGoalOtherMoving
            ) {
                unit = list.find(pos_unit);
                if unit
                    .is_some_and(|u| relationship(list, ctx, s.object, u) == Relationship::Allies)
                {
                    out.ally_moving = true;
                }
                check = consider_transient;
            }
            if flags == CellFlags::UnitPresentFixed {
                check = true;
                unit = list.find(pos_unit);
            }
            let (true, Some(unit)) = (check, unit) else {
                continue;
            };
            let them = &ctx.things.templates[list.objects[unit].template];
            if infantry && kind_of!(them, "INFANTRY") {
                continue;
            }
            if relationship(list, ctx, s.object, unit) == Relationship::Allies {
                if ai_module(list, unit).is_none() {
                    return false;
                }
                let unit_id = list.objects[unit].id;
                if !allies[..ally_count].contains(&unit_id) {
                    out.ally_fixed_count = out.ally_fixed_count.saturating_add(1);
                    if ally_count < 5 {
                        allies[ally_count] = unit_id;
                        ally_count += 1;
                    }
                }
            } else if !can_crush_or_squish(list, ctx, s.object, unit) {
                out.enemy_fixed = true;
            }
        }
    }
    true
}

/// [`check_for_movement`] of a search's examined cell, not counting
/// moving units, remembered for the rest of the search on the ground.
fn search_check_for_movement(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    layer: u8,
    cell: [i32; 2],
    out: &mut Movement,
) -> bool {
    let at = match (layer, list.pathfinder.index(cell[0], cell[1])) {
        (LAYER_GROUND, Some(at)) if list.pathfinder.movement_memo.generation != 0 => at,
        _ => return check_for_movement(list, ctx, s, layer, cell, false, out),
    };
    let generation = list.pathfinder.movement_memo.generation;
    let slot = list.pathfinder.cells[at].movement;
    if slot.stamp == generation {
        let (passes, movement) = (slot.passes, slot.movement);
        #[cfg(debug_assertions)]
        {
            let mut fresh = Movement::default();
            let again = check_for_movement(list, ctx, s, layer, cell, false, &mut fresh);
            assert_eq!(
                (again, fresh),
                (passes, movement),
                "a search's movement check"
            );
        }
        *out = movement;
        return passes;
    }
    let passes = check_for_movement(list, ctx, s, layer, cell, false, out);
    list.pathfinder.cells[at].movement = super::MovementSlot {
        stamp: generation,
        passes,
        line: LINE_UNKNOWN,
        movement: *out,
    };
    passes
}

/// `ClipLine2D` (Line2D.cpp): the line from `p1` to `p2` clipped to the
/// inclusive region, each end outside it moved along the line (integer
/// steps) to the top or bottom edge, then the right or left; none when
/// both ends are outside on the same side or a needed step is along a
/// zero difference. The line is visible when both clipped ends are in
/// the region.
fn clip_line_2d(
    p1: [i32; 2],
    p2: [i32; 2],
    lo: [i32; 2],
    hi: [i32; 2],
) -> Option<([i32; 2], [i32; 2], bool)> {
    const LEFT: u32 = 1;
    const RIGHT: u32 = 2;
    const BOTTOM: u32 = 4;
    const TOP: u32 = 8;
    let code = |[x, y]: [i32; 2]| {
        let mut c = if x < lo[0] {
            LEFT
        } else if x > hi[0] {
            RIGHT
        } else {
            0
        };
        if y < lo[1] {
            c |= TOP;
        } else if y > hi[1] {
            c |= BOTTOM;
        }
        c
    };
    let (c1, c2) = (code(p1), code(p2));
    if c1 | c2 == 0 {
        return Some((p1, p2, true));
    }
    if c1 & c2 != 0 {
        return None;
    }
    let [mut x1, mut y1] = p1;
    let [mut x2, mut y2] = p2;
    if c1 != 0 {
        if c1 & (TOP | BOTTOM) != 0 {
            let edge = if c1 & TOP != 0 { lo[1] } else { hi[1] };
            let diff = y2 - y1;
            if diff == 0 {
                return None;
            }
            x1 += (x2 - x1) * (edge - y1) / diff;
            y1 = edge;
        }
        if x1 > hi[0] || x1 < lo[0] {
            let edge = if x1 > hi[0] { hi[0] } else { lo[0] };
            let diff = x2 - x1;
            if diff == 0 {
                return None;
            }
            y1 += (y2 - y1) * (edge - x1) / diff;
            x1 = edge;
        }
    }
    if c2 != 0 {
        if c2 & (TOP | BOTTOM) != 0 {
            let edge = if c2 & TOP != 0 { lo[1] } else { hi[1] };
            let diff = y2 - y1;
            if diff == 0 {
                return None;
            }
            x2 += (x2 - x1) * (edge - y2) / diff;
            y2 = edge;
        }
        if x2 > hi[0] || x2 < lo[0] {
            let edge = if x2 > hi[0] { hi[0] } else { lo[0] };
            let diff = x2 - x1;
            if diff == 0 {
                return None;
            }
            y2 += (y2 - y1) * (edge - x2) / diff;
            x2 = edge;
        }
    }
    let inside = |x: i32, y: i32| x >= lo[0] && x <= hi[0] && y >= lo[1] && y <= hi[1];
    Some(([x1, y1], [x2, y2], inside(x1, y1) && inside(x2, y2)))
}

/// `Pathfinder::clip`: the line's cells clipped to the map's extent
/// ([`clip_line_2d`]; even an invisible clipped line moves its ends); a
/// moved end goes to its new cell's corner, 0.05 in. Returns the
/// clipped start and destination.
fn clip(list: &ObjectList, from: [f32; 3], to: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let hi = list.pathfinder.extent_hi;
    let cell = |pos: [f32; 3]| [0, 1].map(|a| real_to_int_floor(pos[a] * INV_PATHFIND_CELL_SIZE_F));
    let (from_cell, to_cell) = (cell(from), cell(to));
    let (mut from, mut to) = (from, to);
    if let Some((clip_from, clip_to, _)) = clip_line_2d(from_cell, to_cell, [0, 0], hi) {
        for (pos, was, now) in [
            (&mut from, from_cell, clip_from),
            (&mut to, to_cell, clip_to),
        ] {
            if was != now {
                pos[0] = now[0] as f32 * PATHFIND_CELL_SIZE_F + 0.05;
                pos[1] = now[1] as f32 * PATHFIND_CELL_SIZE_F + 0.05;
            }
        }
    }
    (from, to)
}

/// [`clip`] for the searches that use the start both clipped and not:
/// a start moved onto the map is not ported there.
/// `Pathfinder::iterateCellsAlongLine` from one world position to
/// another: each cell's place on the line (for a callback that never
/// stops it), to look at while what it does changes them.
pub(crate) fn line_cells(
    list: &ObjectList,
    start: [f32; 3],
    end: [f32; 3],
) -> io::Result<Vec<[i32; 2]>> {
    let (start, _) = world_to_cell(list, start);
    let (end, _) = world_to_cell(list, end);
    let mut cells = Vec::new();
    iterate_cells_along_line(&list.pathfinder, start, end, |_, to| {
        cells.push(to);
        Ok(0)
    })?;
    Ok(cells)
}

/// `getSlaverID`.
fn slaver_id(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Slaved { slaver, .. } | ModuleState::MobMemberSlaved { slaver, .. } => {
                Some(slaver)
            }
            _ => None,
        })
        .unwrap_or(INVALID_ID)
}

/// `Pathfinder::isAttackViewBlockedByObstacle`'s obstacle part: the first
/// obstacle along the line, unless it is one of theirs, or their container,
/// or transparent, or holds the victim's cell. The line is on the victim's
/// layer; a ground victim borrows a non-ground attacker's layer, whose
/// first three cells that attacker can see past.
pub(crate) fn is_view_blocked_by_obstacle(
    list: &ObjectList,
    attacker: usize,
    attacker_pos: [f32; 3],
    victim: usize,
    victim_pos: [f32; 3],
) -> io::Result<bool> {
    let (a, v) = (&list.objects[attacker], &list.objects[victim]);
    let (start, _) = world_to_cell(list, attacker_pos);
    // `iterateCellsAlongLine` clips the world's places, but the victim's
    // cell comes from `getCell(layer, &victimPos)`, which returns none
    // when `worldToCell` overflowed: an off-map victim has no cell, and
    // no obstacle of its own to ignore.
    let (end, victim_overflow) = world_to_cell(list, victim_pos);
    let pathfinder = &list.pathfinder;
    // The victim's cell is its own layer's, before a ground victim moves
    // the line to the attacker's layer.
    let mut layer = v.layer;
    let victim_cell = if victim_overflow {
        None
    } else {
        pathfinder.cell_on(layer, end[0], end[1])
    };
    let fixed = pathfinder.failover.use_fixed;
    let victim_cell_obstacle = victim_cell.map_or(INVALID_ID, |c| c.obstacle_id(fixed));
    let container =
        |o: &crate::object::Object| o.contained_by.map_or(INVALID_ID, |c| list.objects[c].id);
    let ignored = [
        a.id,
        v.id,
        slaver_id(list, victim),
        container(a),
        slaver_id(list, attacker),
        victim_cell_obstacle,
    ];
    let above_ground = a.layer != LAYER_GROUND;
    // Whoever is on a bridge or rooftop sees three cells out of what they
    // are standing on.
    let mut skip_count = if above_ground { 3 } else { 0 };
    if above_ground && layer == LAYER_GROUND {
        layer = a.layer;
    }
    let ret = iterate_cells_along_line_on(pathfinder, layer, start, end, |_, to| {
        if skip_count > 0 {
            skip_count -= 1;
            return Ok(0);
        }
        let Some(to) = pathfinder.cell_on(layer, to[0], to[1]) else {
            return Ok(0);
        };
        if to.kind != CellType::Obstacle
            || ignored
                .iter()
                .any(|&id| is_obstacle_present(to, id, pathfinder.failover.use_fixed))
            || to.is_obstacle_transparent(fixed)
        {
            return Ok(0);
        }
        Ok(1)
    })?;
    Ok(ret != 0)
}

/// `Pathfinder::isAttackViewBlockedByObstacle`'s obstacle part with no
/// victim: the line is on the ground layer, and only the attacker, its
/// container, its slaver and the obstacle holding the target's cell are
/// ignored. The target is a position, so it has no id to ignore and no
/// layer of its own.
pub(crate) fn is_view_blocked_by_obstacle_at_position(
    list: &ObjectList,
    attacker: usize,
    attacker_pos: [f32; 3],
    target_pos: [f32; 3],
) -> io::Result<bool> {
    let a = &list.objects[attacker];
    let (start, _) = world_to_cell(list, attacker_pos);
    let (end, target_overflow) = world_to_cell(list, target_pos);
    let pathfinder = &list.pathfinder;
    let mut layer = LAYER_GROUND;
    // The callback is given the target's cell whatever its object; for a
    // position that cell is on the ground layer.
    let target_cell = if target_overflow {
        None
    } else {
        pathfinder.cell_on(layer, end[0], end[1])
    };
    let fixed = pathfinder.failover.use_fixed;
    let target_cell_obstacle = target_cell.map_or(INVALID_ID, |c| c.obstacle_id(fixed));
    let container =
        |o: &crate::object::Object| o.contained_by.map_or(INVALID_ID, |c| list.objects[c].id);
    let ignored = [
        a.id,
        container(a),
        slaver_id(list, attacker),
        target_cell_obstacle,
    ];
    let above_ground = a.layer != LAYER_GROUND;
    let mut skip_count = if above_ground { 3 } else { 0 };
    if above_ground {
        layer = a.layer;
    }
    let ret = iterate_cells_along_line_on(pathfinder, layer, start, end, |_, to| {
        if skip_count > 0 {
            skip_count -= 1;
            return Ok(0);
        }
        let Some(to) = pathfinder.cell_on(layer, to[0], to[1]) else {
            return Ok(0);
        };
        if to.kind != CellType::Obstacle
            || ignored
                .iter()
                .any(|&id| is_obstacle_present(to, id, pathfinder.failover.use_fixed))
            || to.is_obstacle_transparent(fixed)
        {
            return Ok(0);
        }
        Ok(1)
    })?;
    Ok(ret != 0)
}

/// `computeNormalRadialOffset`: a point `radius` from the object, along
/// the normal of the line that points away from the object's side of it.
fn normal_radial_offset(from: [f32; 3], to: [f32; 3], at: [f32; 3], radius: f32) -> [f32; 3] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let (obj_dx, obj_dy) = (at[0] - from[0], at[1] - from[1]);
    let cross = dx * obj_dy - dy * obj_dx;
    let mut normal = if cross > 0.0 { [dy, -dx] } else { [-dy, dx] };
    let len = (normal[0] * normal[0] + normal[1] * normal[1]).sqrt();
    if len != 0.0 {
        normal = [normal[0] / len, normal[1] / len];
    }
    [
        at[0] + normal[0] * radius,
        at[1] + normal[1] * radius,
        at[2],
    ]
}

/// `Pathfinder::segmentIntersectsTallBuilding`: a path segment crossing a
/// cell of a structure aircraft path around gets the three points to jog
/// around it, unless it is the building the drop ignores. A segment's end
/// inside the building's radius (its bounding circle and two cells) first
/// moves out to it, and the line is tried once more; a start inside moves
/// out too, for the jog alone.
fn segment_intersects_tall_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    path: &mut Path,
    node: usize,
    next: usize,
    ignore: ObjectId,
) -> io::Result<Option<[[f32; 3]; 3]>> {
    let mut from = path.nodes[node].position;
    let mut to = path.nodes[next].position;
    for _ in 0..2 {
        let (start, _) = world_to_cell(list, from);
        let (end, _) = world_to_cell(list, to);
        let mut tall = None;
        iterate_cells_along_line(&list.pathfinder, start, end, |_, cell| {
            let c = list.pathfinder.cell(cell[0], cell[1]);
            if let Some(c) = c.filter(|c| c.kind == CellType::Obstacle) {
                let obstacle = c.obstacle_id(list.pathfinder.failover.use_fixed);
                if let Some(obj) = list.find(obstacle) {
                    let thing = &ctx.things.templates[list.objects[obj].template];
                    if kind_of!(thing, "AIRCRAFT_PATH_AROUND") {
                        if obstacle == ignore {
                            return Ok(0);
                        }
                        tall = Some(obj);
                        return Ok(1);
                    }
                }
            }
            Ok(0)
        })?;
        let Some(tall) = tall else {
            continue;
        };
        let building = &list.objects[tall];
        let at = building.position;
        let radius = crate::minefield::bounding_circle_radius(&building.geometry)
            + 2.0 * PATHFIND_CELL_SIZE_F;
        let moved_out = |point: [f32; 3]| {
            let mut delta = [point[0] - at[0], point[1] - at[1]];
            let len = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
            // The source's `0.98` and `0.1` are double literals: retail
            // multiplies and compares with them unrounded (`fmull` at
            // 0x506774, `fcompl` at 0x506790).
            if len > (f64::from(radius) * 0.98) as f32 {
                return None;
            }
            if f64::from(len) < 0.1 {
                delta[0] = 1.0;
            }
            let len = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
            Some([
                at[0] + delta[0] / len * radius,
                at[1] + delta[1] / len * radius,
                point[2],
            ])
        };
        if let Some(moved) = moved_out(to) {
            to = moved;
            path.nodes[next].position = to;
            continue;
        }
        if let Some(moved) = moved_out(from) {
            from = moved;
        }
        let two = normal_radial_offset(from, to, at, radius);
        let one = normal_radial_offset(from, two, at, radius);
        let three = normal_radial_offset(two, to, at, radius);
        return Ok(Some([one, two, three]));
    }
    Ok(None)
}

/// `Pathfinder::circleClipsTallBuilding`: the destination moves out,
/// normal to the flight, from the closest building aircraft path around
/// within the circle's radius, and once more from another such building
/// close to where that puts it. The original's signature takes the
/// building a drop ignores, but its body never reads it, so a clip still
/// moves the destination off that building.
fn circle_clips_tall_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    to: [f32; 3],
    circle_radius: f32,
    _ignore: ObjectId,
) -> io::Result<[f32; 3]> {
    let is_tall = |other: usize| {
        let thing = &ctx.things.templates[list.objects[other].template];
        Ok(kind_of!(thing, "AIRCRAFT_PATH_AROUND"))
    };
    let Some(tall) = closest_object_to_position_by_sphere(list, to, circle_radius, is_tall)? else {
        return Ok(to);
    };
    let offset = |building: usize, to: [f32; 3]| {
        let building = &list.objects[building];
        let radius = crate::minefield::bounding_circle_radius(&building.geometry)
            + 2.0 * PATHFIND_CELL_SIZE_F;
        normal_radial_offset(from, to, building.position, circle_radius + radius)
    };
    let adjusted = offset(tall, to);
    match closest_object_to_position_by_sphere(list, adjusted, circle_radius, is_tall)? {
        Some(other) if other != tall => Ok(offset(other, adjusted)),
        _ => Ok(adjusted),
    }
}

/// `AIUpdateInterface::getBuildingToNotPathAround` of an object's AI: a
/// Chinook moving to a combat drop (`MOVE_TO_COMBAT_DROP`) or dropping
/// (`DO_COMBAT_DROP`) does not path around its goal building. Every other
/// AI ignores none.
fn building_to_not_path_around(list: &ObjectList, object: usize) -> ObjectId {
    let Some(module) = ai_module(list, object) else {
        return INVALID_ID;
    };
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let Some(machine) = ai.machine.as_ref() else {
        return INVALID_ID;
    };
    if matches!(
        &machine.state,
        AiStateId::ChinookMoveToBuilding(_) | AiStateId::ChinookCombatDrop(_)
    ) {
        machine.goal_object
    } else {
        INVALID_ID
    }
}

/// `Pathfinder::getAircraftPath`: a straight line to the destination at
/// its height, jogging around tall buildings, at most twenty times. The
/// path's segments are its optimized links. A winged aircraft moves its
/// destination off the tall buildings its circling clips. A Chinook's
/// combat drop ignores the building it is dropping onto.
pub fn aircraft_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    wings: bool,
    to: [f32; 3],
) -> io::Result<Path> {
    let ignore = building_to_not_path_around(list, object);
    let to = if wings {
        let from = list.objects[object].position;
        circle_clips_tall_building(list, ctx, from, to, 100.0, ignore)?
    } else {
        to
    };
    let mut path = Path {
        cpop_countdown: super::path::MAX_CPOP,
        ..Path::default()
    };
    path.prepend_node(to, LAYER_GROUND);
    let pos = list.objects[object].position;
    path.prepend_node([pos[0], pos[1], to[2]], LAYER_GROUND);
    let mut limit = 20;
    let mut node = path.first();
    while let Some(cur) = node {
        let Some(next) = path.nodes[cur].next else {
            break;
        };
        let mut advance = cur;
        if let Some([one, two, three]) =
            segment_intersects_tall_building(list, ctx, &mut path, cur, next, ignore)?
        {
            path.append_node(cur, three, LAYER_GROUND);
            advance = path.append_node(cur, two, LAYER_GROUND);
            path.append_node(cur, one, LAYER_GROUND);
        }
        node = path.nodes[advance].next;
        limit -= 1;
        if limit < 0 {
            break;
        }
    }
    let mut node = path.first();
    while let Some(cur) = node {
        let Some(next) = path.nodes[cur].next else {
            break;
        };
        path.set_next_optimized(cur, Some(next));
        node = Some(next);
    }
    path.is_optimized = true;
    Ok(path)
}

/// `Pathfinder::iterateCellsAlongLine` on the ground, for the searches
/// that walk no other layer.
fn iterate_cells_along_line<F>(
    pathfinder: &Pathfinder,
    start: [i32; 2],
    end: [i32; 2],
    proc: F,
) -> io::Result<i32>
where
    F: FnMut(Option<[i32; 2]>, [i32; 2]) -> io::Result<i32>,
{
    iterate_cells_along_line_on(pathfinder, LAYER_GROUND, start, end, proc)
}

/// `Pathfinder::iterateCellsAlongLine`: Bresenham's line from one place
/// to another of a layer, calling `proc` with each and the one before it
/// (none for the first), until it returns non-zero or the line leaves the
/// map. A layer has a cell (its own or the ground's) wherever the map
/// does, so the caller takes the cells on its layer. A second callback for
/// a place whose row or column changes twice in one step counts as well.
fn iterate_cells_along_line_on<F>(
    pathfinder: &Pathfinder,
    layer: u8,
    start: [i32; 2],
    end: [i32; 2],
    mut proc: F,
) -> io::Result<i32>
where
    F: FnMut(Option<[i32; 2]>, [i32; 2]) -> io::Result<i32>,
{
    let mut line = LineWalk::new(start, end);
    while let Some((from, at)) = line.next(pathfinder, layer) {
        let ret = proc(from, at)?;
        if ret != 0 {
            return Ok(ret);
        }
    }
    Ok(0)
}

/// Where a [`LineWalk`] is in `iterateCellsAlongLine`'s loop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LineStep {
    /// At the top of a pass, before its first place.
    Top,
    /// After the pass's first place, before its extra one.
    First,
    /// After the pass's places, before the step to the next pass.
    Last,
    Done,
}

/// `iterateCellsAlongLine`'s Bresenham walk, one place at a time: each
/// place with the one before it (none for the first), until the line
/// ends or leaves the map. The map's extent is all a place depends on, so
/// the caller may change the search between places.
struct LineWalk {
    at: [i32; 2],
    inc1: [i32; 2],
    inc2: [i32; 2],
    den: i32,
    num: i32,
    numadd: i32,
    /// The passes left, the current one included.
    passes: i32,
    from: Option<[i32; 2]>,
    step: LineStep,
    /// The search handles [`Pathfinder::on`] gave the last place returned
    /// and the one before it (on the walk's layer).
    cell: usize,
    prev_cell: Option<usize>,
}

impl LineWalk {
    fn new(start: [i32; 2], end: [i32; 2]) -> Self {
        let delta_x = (end[0] - start[0]).abs();
        let delta_y = (end[1] - start[1]).abs();
        let (mut xinc1, mut xinc2) = if end[0] >= start[0] { (1, 1) } else { (-1, -1) };
        let (mut yinc1, mut yinc2) = if end[1] >= start[1] { (1, 1) } else { (-1, -1) };
        let (den, num, numadd, numpixels);
        if delta_x >= delta_y {
            xinc1 = 0;
            yinc2 = 0;
            den = delta_x;
            num = delta_x / 2;
            numadd = delta_y;
            numpixels = delta_x;
        } else {
            xinc2 = 0;
            yinc1 = 0;
            den = delta_y;
            num = delta_y / 2;
            numadd = delta_x;
            numpixels = delta_y;
        }
        Self {
            at: start,
            inc1: [xinc1, yinc1],
            inc2: [xinc2, yinc2],
            den,
            num,
            numadd,
            passes: numpixels + 1,
            from: None,
            step: LineStep::Top,
            cell: 0,
            prev_cell: None,
        }
    }

    /// The place found at `cell` is the next returned.
    fn found(&mut self, cell: usize) -> Option<(Option<[i32; 2]>, [i32; 2])> {
        self.prev_cell = self.from.map(|_| self.cell);
        self.cell = cell;
        Some((self.from, self.at))
    }

    /// The next place on `layer`, and the one before it.
    fn next(&mut self, pathfinder: &Pathfinder, layer: u8) -> Option<(Option<[i32; 2]>, [i32; 2])> {
        loop {
            match self.step {
                LineStep::Top => {
                    if self.passes <= 0 {
                        self.step = LineStep::Done;
                        continue;
                    }
                    let [x, y] = self.at;
                    let Some(cell) = pathfinder.on(layer, x, y) else {
                        self.step = LineStep::Done;
                        continue;
                    };
                    self.step = LineStep::First;
                    return self.found(cell);
                }
                LineStep::First => {
                    self.step = LineStep::Last;
                    self.num += self.numadd;
                    if self.num >= self.den {
                        self.num -= self.den;
                        self.from = Some(self.at);
                        self.at = [self.at[0] + self.inc1[0], self.at[1] + self.inc1[1]];
                        let [x, y] = self.at;
                        let Some(cell) = pathfinder.on(layer, x, y) else {
                            self.step = LineStep::Done;
                            continue;
                        };
                        return self.found(cell);
                    }
                }
                LineStep::Last => {
                    self.from = Some(self.at);
                    self.at = [self.at[0] + self.inc2[0], self.at[1] + self.inc2[1]];
                    self.passes -= 1;
                    self.step = LineStep::Top;
                }
                LineStep::Done => return None,
            }
        }
    }
}

/// `Pathfinder::isLinePassable`: no cell along the line on the layer
/// holds an ally standing fixed, an enemy the unit cannot crush, a pinch
/// (unless allowed), or a type the surfaces cannot cross; a clear cell
/// following another of its bridge's always can be.
#[allow(clippy::too_many_arguments)]
pub(crate) fn is_line_passable(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    layer: u8,
    start: [f32; 3],
    end: [f32; 3],
    blocked: bool,
    allow_pinched: bool,
) -> io::Result<bool> {
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human: false,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    let (start, _) = world_to_cell(list, start);
    let (end, _) = world_to_cell(list, end);
    let pathfinder = &list.pathfinder;
    let ret = iterate_cells_along_line(pathfinder, start, end, |from, to| {
        let at = pathfinder
            .on(layer, to[0], to[1])
            .expect("a cell on the line");
        let to_layer = pathfinder.layer_of(at);
        let mut info = Movement::default();
        if !check_for_movement(list, ctx, &s, to_layer, to, blocked, &mut info) {
            return Ok(1);
        }
        if info.ally_fixed_count != 0 || info.enemy_fixed {
            return Ok(1);
        }
        let cell = pathfinder.c(at);
        if !allow_pinched && cell.pinched {
            return Ok(1);
        }
        let from_layer = from.and_then(|f| pathfinder.on(layer, f[0], f[1]));
        if to_layer != LAYER_GROUND
            && from_layer.is_some_and(|f| pathfinder.layer_of(f) == to_layer)
            && cell.kind == CellType::Clear
        {
            return Ok(0);
        }
        if !valid_movement_cell(
            cell,
            list.pathfinder.ignore_obstacle,
            s.crusher,
            s.surfaces,
            list.pathfinder.failover.use_fixed,
        ) {
            return Ok(1);
        }
        Ok(0)
    })?;
    Ok(ret == 0)
}

/// `Pathfinder::findPath`: no path where the terrain does not join the ends. The blocks along a hierarchical path are
/// marked passable (or all are, without one) for the search over the
/// cells.
pub(crate) fn find_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    downhill_only: bool,
    from: [f32; 3],
    raw_to: [f32; 3],
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    if !client_safe_quick_does_path_exist(list, ctx, surfaces, from, raw_to)? {
        return Ok(None);
    }
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    list.pathfinder.set_all_passable(false);
    let hierarchical =
        find_hierarchical_path(list, ctx, is_human, surfaces, from, raw_to, false, false)?;
    if hierarchical.is_none() {
        list.pathfinder.set_all_passable(true);
    }
    internal_find_path(list, ctx, object, surfaces, downhill_only, from, raw_to)
}

/// `COST_TO_DISTANCE_FACTOR` squared: a closest cell's cost so far
/// counts as a squared distance in tenths of it.
const COST_TO_DISTANCE_FACTOR_SQR: f32 = (1.0 / 10.0) * (1.0 / 10.0);

/// `Pathfinder::findClosestPath`: a path to the destination, or failing that to the cell nearest it the unit can
/// claim, which becomes the destination. A unit that cannot move from
/// where it stands tunnels out, settling for no cell on the way; one
/// that can marks passable the blocks of the hierarchical path to the
/// nearest block it reaches (or all of them, without one). The search
/// gives up on cells over twice as far as the nearest found.
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_closest_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    downhill_only: bool,
    from: [f32; 3],
    raw_to: &mut [f32; 3],
    blocked: bool,
    path_cost_multiplier: f32,
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    if surfaces == 0 || !list.pathfinder.map_ready {
        return Ok(None);
    }
    list.pathfinder.is_tunneling = false;
    let can_path_through_units = ai_can_path_through_units(list, object);
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    let mut to = *raw_to;
    if !center {
        to[0] += PATHFIND_CELL_SIZE_F / 2.0;
        to[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (clip_from, to) = clip(list, from, to);
    let destination_layer = layer_for_destination(list, ctx, to)?;
    let (goal_xy, _) = world_to_cell(list, to);
    let pf = &list.pathfinder;
    let goal = pf
        .on(destination_layer, goal_xy[0], goal_xy[1])
        .expect("a clipped cell");
    if pf.c(goal).zone == 0 && destination_layer == LAYER_WALL {
        return Ok(None);
    }
    let fixed = list.pathfinder.failover.use_fixed;
    let obstacle_of = |at: usize| list.pathfinder.c(at).obstacle_id(fixed);
    let mut goal_on_obstacle = false;
    if pf.ignore_obstacle != INVALID_ID {
        if let Some(goal_obj) = list.find(pf.ignore_obstacle) {
            let (ignore_xy, _) = world_to_cell(list, list.objects[goal_obj].position);
            let ignore_cell = pf
                .on(list.objects[goal_obj].layer, ignore_xy[0], ignore_xy[1])
                .expect("a clipped cell");
            let goal_obstacle = obstacle_of(goal);
            if goal_obstacle == obstacle_of(ignore_cell) && goal_obstacle != INVALID_ID {
                let airfield = list.find(goal_obstacle).is_some_and(|o| {
                    kind_of!(
                        &ctx.things.templates[list.objects[o].template],
                        "FS_AIRFIELD"
                    )
                });
                if airfield {
                    list.pathfinder.ignore_obstacle = goal_obstacle;
                    goal_on_obstacle = true;
                } else if list.pathfinder.ignore_obstacle == goal_obstacle {
                    goal_on_obstacle = true;
                }
            }
        }
    }
    let (start, _) = world_to_cell(list, from);
    let layer = list.objects[object].layer;
    let (clipped, _) = world_to_cell(list, clip_from);
    let parent = list
        .pathfinder
        .on(layer, clipped[0], clipped[1])
        .expect("a clipped cell");
    if !valid_movement_cell(
        list.pathfinder.c(parent),
        list.pathfinder.ignore_obstacle,
        s.crusher,
        surfaces,
        list.pathfinder.failover.use_fixed,
    ) {
        list.pathfinder.is_tunneling = true;
    }
    let mut info = Movement::default();
    if !check_for_movement(list, ctx, &s, layer, start, blocked, &mut info) || info.enemy_fixed {
        list.pathfinder.is_tunneling = true;
    }
    let mut got_hierarchical_path = false;
    if list.pathfinder.is_tunneling {
        list.pathfinder.set_all_passable(true);
    } else {
        list.pathfinder.set_all_passable(false);
        let hierarchical =
            find_hierarchical_path(list, ctx, is_human, surfaces, from, *raw_to, false, true)?;
        if hierarchical.is_some() {
            got_hierarchical_path = true;
        } else {
            list.pathfinder.set_all_passable(true);
        }
    }
    let started_stuck = list.pathfinder.is_tunneling;
    let pf = &mut list.pathfinder;
    if !pf.allocate(goal) {
        return Ok(None);
    }
    if parent != goal && !pf.allocate(parent) {
        if pf.failover.use_fixed {
            pf.release(goal);
        }
        return Ok(None);
    }
    pf.start_pathfind(parent, Some(goal));
    let mut closest = None;
    let mut closest_distance_sqr = f32::MAX;
    let mut closest_dist_screen_sqr = f32::MAX;
    pf.open_with(parent);
    pf.closed_list = None;
    let mut count = 0;
    let mut found_goal = false;
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let parent_xy = list.pathfinder.xy(parent);
        let parent_layer = list.pathfinder.layer_of(parent);
        if parent == goal {
            // An unclaimable goal leaves the search to find a closer
            // cell than the nearest so far.
            if !goal_on_obstacle
                && closest.is_some()
                && !can_path_through_units
                && !check_destination(list, ctx, object, parent_xy, parent_layer, radius, center)?
            {
                found_goal = true;
                continue;
            }
            list.pathfinder.is_tunneling = false;
            let path = build_actual_path(list, ctx, object, surfaces, from, goal, center, blocked)?;
            let pf = &mut list.pathfinder;
            if !pf.failover.use_fixed {
                pf.release(parent);
                pf.release(goal);
                pf.clean_open_and_closed_lists();
            } else {
                pf.clean_open_and_closed_lists();
                pf.release(parent);
                pf.release(goal);
            }
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        if !list.pathfinder.is_tunneling
            && check_destination(list, ctx, object, parent_xy, parent_layer, radius, center)?
            && (!started_stuck
                || valid_movement_cell(
                    list.pathfinder.c(parent),
                    list.pathfinder.ignore_obstacle,
                    s.crusher,
                    surfaces,
                    list.pathfinder.failover.use_fixed,
                ))
        {
            let mut dist_sqr = sqr_index_distance(goal_xy, parent_xy) as f32;
            if dist_sqr < closest_dist_screen_sqr {
                closest_dist_screen_sqr = dist_sqr;
            }
            let cost = list.pathfinder.info(parent).cost_so_far as f32;
            dist_sqr += (cost * (cost * COST_TO_DISTANCE_FACTOR_SQR)) * path_cost_multiplier;
            if dist_sqr < closest_distance_sqr {
                closest = Some(parent);
                closest_distance_sqr = dist_sqr;
            }
        }
        let dist_sqr = sqr_index_distance(goal_xy, parent_xy) as f32;
        if dist_sqr > closest_dist_screen_sqr * 4.0
            && (!got_hierarchical_path
                || count > 2000
                || closest_dist_screen_sqr < 10.0 * 10.0 * PATHFIND_CELL_SIZE_F)
        {
            continue;
        }
        if !found_goal {
            check_change_layers(&mut list.pathfinder, parent);
            count += examine_neighboring_cells(
                list,
                ctx,
                &s,
                downhill_only,
                parent,
                Some(goal),
                start,
                0,
            )?;
        }
    }
    if let Some(closest) = closest {
        list.pathfinder.is_tunneling = false;
        let [x, y] = list.pathfinder.xy(closest);
        raw_to[0] = x as f32 * PATHFIND_CELL_SIZE_F + PATHFIND_CELL_SIZE_F / 2.0;
        raw_to[1] = y as f32 * PATHFIND_CELL_SIZE_F + PATHFIND_CELL_SIZE_F / 2.0;
        let path = build_actual_path(list, ctx, object, surfaces, from, closest, center, blocked)?;
        list.pathfinder.end_search(last_parent, goal);
        return Ok(Some(path));
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.end_search(last_parent, goal);
    Ok(None)
}

/// `CELL_LIMIT`: the most cells `Pathfinder::patchPath` examines.
const PATCH_CELL_LIMIT: i32 = 2000;

/// `Pathfinder::patchPath`: a path from where the unit stands to an old
/// path cell, joining the old path there, either because it became
/// blocked or because it had to move off the path to avoid other units.
/// The old path is scanned backwards from its end while its cells can be
/// passed (a cell more than two away from the unit does not count its
/// moving units), stopping at the first that cannot: the A* search then
/// heads for any cell of the old path past that one, prepends the old
/// tail and optimizes the result. A search that cannot start, or reach
/// one, leaves no path.
#[allow(clippy::too_many_arguments)]
pub(crate) fn patch_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    downhill_only: bool,
    original: &Path,
    blocked: bool,
) -> io::Result<Option<Path>> {
    let (Some(first), Some(last)) = (original.first(), original.last()) else {
        return Ok(None);
    };
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let current = o.position;
    let layer = o.layer;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    list.pathfinder.set_all_passable(true);

    // The cell the unit stands on; a new info for it is indexed by the
    // start cell, a cell east for a unit between cells (the original adds
    // the half cell to x twice and never to y).
    let mut start_pos = current;
    if !center {
        start_pos[0] += PATHFIND_CELL_SIZE_F * 0.5;
        start_pos[0] += PATHFIND_CELL_SIZE_F * 0.5;
    }
    let (start_cell, _) = world_to_cell(list, start_pos);
    let (cell, _) = world_to_cell(list, current);
    let parent = list
        .pathfinder
        .on(layer, cell[0], cell[1])
        .expect("a clipped cell");
    // `allocateInfo` keeps an existing cell info's own coordinates; only a
    // newly allocated one takes the shifted start cell. A unit whose
    // position is marked on the cell it stands on therefore searches from
    // that cell (reference/ea-AIPathfind.cpp:10394-10414).
    let parent_had_info = list.pathfinder.c(parent).info.is_some();
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    if !pf.allocate(parent) {
        return Ok(None);
    }
    pf.start_alias = (!parent_had_info && start_cell != cell).then_some((parent, start_cell));
    pf.start_pathfind(parent, None);
    pf.open_with(parent);
    pf.closed_list = None;

    // Scan the old path backwards for its last passable cells.
    let mut goal_pos = original.nodes[last].position;
    let mut goal_delta_sqr = sqr_distance(goal_pos, current);
    let mut start_node = last;
    while start_node != first {
        let node = original.nodes[start_node];
        let (cell_coord, _) = world_to_cell(list, node.position);
        let mut consider_transient = blocked;
        let dx = cell_coord[0] - start_cell[0];
        let dy = cell_coord[1] - start_cell[1];
        if !(-2..=2).contains(&dx) {
            consider_transient = false;
        }
        if !(-2..=2).contains(&dy) {
            consider_transient = false;
        }
        let mut info = Movement::default();
        if !check_for_movement(
            list,
            ctx,
            &s,
            node.layer,
            cell_coord,
            consider_transient,
            &mut info,
        ) {
            break;
        }
        if info.ally_fixed_count > 0 || info.enemy_fixed {
            break;
        }
        let cur_sqr = sqr_distance(node.position, current);
        if cur_sqr < goal_delta_sqr {
            goal_pos = node.position;
            goal_delta_sqr = cur_sqr;
        }
        start_node = node.prev.expect("a previous node");
    }
    if start_node == last {
        // No open nodes. The crash-fixed pathfinding gives back the
        // start's info and leaves the lists.
        let pf = &mut list.pathfinder;
        pf.start_alias = None;
        if !pf.failover.use_fixed {
            pf.clean_open_and_closed_lists();
        } else {
            pf.release(parent);
        }
        return Ok(None);
    }
    // Just using the goal cell for cost estimates.
    let (goal_cell, overflow) = world_to_cell(list, goal_pos);
    if overflow {
        let pf = &mut list.pathfinder;
        pf.start_alias = None;
        pf.clean_open_and_closed_lists();
        return Ok(None);
    }
    let candidate = list
        .pathfinder
        .on(LAYER_GROUND, goal_cell[0], goal_cell[1])
        .expect("a cell on the map");
    // Out of cell infos, patchPath returns at once: the start cell stays on
    // the open list and keeps its info (`AIPathfind.cpp:10483-10485`), as in
    // checkPathCost. The port's start alias ends here, so a shifted start
    // cell left on the list reads its own indexes from now on, where the
    // original's info keeps the shifted ones.
    if !list.pathfinder.allocate(candidate) {
        let pf = &mut list.pathfinder;
        pf.start_alias = None;
        if pf.failover.use_fixed {
            pf.release(parent);
        }
        return Ok(None);
    }

    let mut cell_count = 0;
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let xy = list.pathfinder.xy(parent);
        let parent_layer = list.pathfinder.layer_of(parent);
        let cell_center = adjust_coord_to_cell(list, ctx, xy, center, parent_layer)?;
        let mut match_node = last;
        let mut found = false;
        while match_node != start_node {
            let node = &original.nodes[match_node];
            if cell_center[0] == node.position[0] && cell_center[1] == node.position[1] {
                found = true;
                break;
            }
            match_node = node.prev.expect("a previous node");
        }
        if found {
            // The old tail beyond the cell the search reached.
            let mut path = Path::default();
            let mut node = last;
            while node != match_node {
                let n = original.nodes[node];
                path.prepend_node(n.position, n.layer);
                node = n.prev.expect("a previous node");
            }
            prepend_cells(list, ctx, &mut path, current, parent, center)?;
            optimize(list, ctx, object, surfaces, &mut path, blocked)?;
            let pf = &mut list.pathfinder;
            pf.start_alias = None;
            if !pf.failover.use_fixed {
                pf.release(parent);
                pf.clean_open_and_closed_lists();
            } else {
                pf.clean_open_and_closed_lists();
                pf.release(parent);
            }
            pf.release(candidate);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        if cell_count < PATCH_CELL_LIMIT {
            check_change_layers(&mut list.pathfinder, parent);
            cell_count += examine_neighboring_cells(
                list,
                ctx,
                &s,
                downhill_only,
                parent,
                None,
                start_cell,
                0,
            )?;
        }
    }

    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.start_alias = None;
    if !pf.failover.use_fixed {
        if !pf.on_list(candidate) {
            // Not on one of the lists.
            pf.release(candidate);
        }
        pf.clean_open_and_closed_lists();
    } else {
        pf.clean_open_and_closed_lists();
        pf.release(last_parent);
        pf.release(candidate);
    }
    Ok(None)
}

/// The squared 2D distance between two positions.
fn sqr_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

/// `ATTACK_CELL_LIMIT`: an attack path is a rather expensive search.
const ATTACK_CELL_LIMIT: i32 = 2500;

/// `Pathfinder::findAttackPath`: a short path to a place the unit can attack
/// its victim from. First a couple of cells straight at the victim. Then a
/// search over the blocks of the hierarchical path to as near the victim as
/// it goes, for the first cell the unit can claim that is in range and in
/// view, never its own. A vehicle stops short of what blocks the last dozen
/// cells of the way. A victim high above the terrain needs no view.
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_attack_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    victim: usize,
    victim_pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<Option<Path>> {
    find_attack_path_inner(
        list,
        ctx,
        object,
        surfaces,
        from,
        Some(victim),
        victim_pos,
        weapon,
    )
}

/// `Pathfinder::findAttackPath` with no victim: a short path to a place the
/// unit can attack a fixed position from. The position stands in for the
/// victim's place: its range and view checks have no target object, the
/// search's goal cell is the position's, and a position always needs the
/// view. This is `computeAttackPath(pathfinder, NULL, victimPos)`.
#[allow(clippy::too_many_arguments)]
pub fn find_attack_path_to_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    position: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<Option<Path>> {
    find_attack_path_inner(list, ctx, object, surfaces, from, None, position, weapon)
}

#[allow(clippy::too_many_arguments)]
fn find_attack_path_inner(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    victim: Option<usize>,
    victim_pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let crusher = thing.crusher_level > 0;
    let layer = o.layer;
    let (radius, center) = radius_and_center(&o.geometry);
    // Quick check: see if moving a couple of cells toward the victim will do.
    let cur = o.position;
    // `victim ? victim->getPosition() : *victimPos`.
    let goal_pos = victim.map_or(victim_pos, |v| list.objects[v].position);
    let mut delta = [goal_pos[0] - cur[0], goal_pos[1] - cur[1]];
    let length = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
    if length != 0.0 {
        delta = [delta[0] / length, delta[1] / length];
    }
    delta = [
        delta[0] * PATHFIND_CELL_SIZE_F,
        delta[1] * PATHFIND_CELL_SIZE_F,
    ];
    for i in 1..10 {
        let step = i as f32 * 0.5;
        let test = [cur[0] + delta[0] * step, cur[1] + delta[1] * step, cur[2]];
        let (xy, _) = world_to_cell(list, test);
        let Some(cell) = list.pathfinder.on(layer, xy[0], xy[1]) else {
            break;
        };
        let pf = &list.pathfinder;
        if !valid_movement_cell(
            pf.c(cell),
            pf.ignore_obstacle,
            crusher,
            surfaces,
            pf.failover.use_fixed,
        ) || !check_destination(list, ctx, object, xy, layer, radius, center)?
        {
            break;
        }
        let in_range = match victim {
            Some(victim) => {
                is_goal_pos_within_attack_range(list, ctx, object, test, victim, weapon)?
            }
            None => goal_pos_within_attack_range_to_position(
                list, ctx, object, test, victim_pos, weapon,
            )?,
        };
        let blocked = match victim {
            Some(victim) => is_attack_view_blocked_at(list, ctx, object, test, victim, victim_pos)?,
            None => is_attack_view_blocked_at_position(list, ctx, object, test, victim_pos)?,
        };
        if !in_range || blocked {
            continue;
        }
        let mut path = Path {
            cpop_countdown: super::path::MAX_CPOP,
            ..Path::default()
        };
        path.prepend_node(test, layer);
        path.prepend_node(cur, layer);
        let first = path.first().expect("a node");
        let next = path.nodes[first].next;
        path.set_next_optimized(first, next);
        return Ok(Some(path));
    }
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    list.pathfinder.set_all_passable(false);
    if find_hierarchical_path(
        list, ctx, is_human, surfaces, from, victim_pos, crusher, true,
    )?
    .is_none()
    {
        list.pathfinder.set_all_passable(true);
    }
    let attack_distance = match victim {
        Some(victim) => attack_distance(list, ctx, object, victim, weapon)?,
        None => attack_distance_to_position(list, ctx, object, weapon)?,
    } as i32
        + 3 * PATHFIND_CELL_SIZE_F as i32;
    let mut obj_pos = list.objects[object].position;
    if center {
        obj_pos[0] += PATHFIND_CELL_SIZE_F / 2.0;
        obj_pos[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (start, _) = world_to_cell(list, obj_pos);
    let start_cell = list
        .pathfinder
        .on(layer, start[0], start[1])
        .expect("a clipped cell");
    if !list.pathfinder.allocate(start_cell) {
        return Ok(None);
    }
    list.pathfinder.start_pathfind(start_cell, None);
    let (victim_xy, _) = world_to_cell(list, goal_pos);
    let Some(goal) = list.pathfinder.on(LAYER_GROUND, victim_xy[0], victim_xy[1]) else {
        return Ok(None);
    };
    if goal != start_cell && !list.pathfinder.allocate(goal) {
        return Ok(None);
    }
    list.pathfinder.open_with(start_cell);
    list.pathfinder.closed_list = None;
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher,
        is_human,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    // `!victim` is always a view check; a victim high above the terrain needs
    // no view.
    let check_los = victim.is_none_or(|v| !is_significantly_above_terrain(list, ctx, v));
    let release = |pf: &mut Pathfinder, parent: usize| {
        if !pf.failover.use_fixed {
            if pf.c(goal).info.is_some() && !pf.on_list(goal) {
                pf.release(goal);
            }
            pf.clean_open_and_closed_lists();
        } else {
            pf.clean_open_and_closed_lists();
            pf.release(parent);
            pf.release(goal);
        }
    };
    let mut count = 0;
    let mut last_parent = start_cell;
    while let Some(mut parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let xy = list.pathfinder.xy(parent);
        let on = list.pathfinder.layer_of(parent);
        let cell_center = adjust_coord_to_cell(list, ctx, xy, center, on)?;
        let in_range = match victim {
            Some(victim) => {
                is_goal_pos_within_attack_range(list, ctx, object, cell_center, victim, weapon)?
            }
            None => goal_pos_within_attack_range_to_position(
                list,
                ctx,
                object,
                cell_center,
                victim_pos,
                weapon,
            )?,
        };
        if in_range && check_destination(list, ctx, object, xy, on, radius, center)? {
            let mut blocked = check_los
                && match victim {
                    Some(victim) => is_attack_view_blocked_at(
                        list,
                        ctx,
                        object,
                        cell_center,
                        victim,
                        victim_pos,
                    )?,
                    None => is_attack_view_blocked_at_position(
                        list,
                        ctx,
                        object,
                        cell_center,
                        victim_pos,
                    )?,
                };
            if parent == start_cell {
                blocked = true;
            } else {
                let (dx, dy) = (cell_center[0] - obj_pos[0], cell_center[1] - obj_pos[1]);
                let half = PATHFIND_CELL_SIZE_F * 0.5;
                if dx * dx + dy * dy < half * half {
                    blocked = true;
                }
            }
            if !blocked {
                list.pathfinder.put_on_closed_list(parent);
                if kind_of!(thing, "VEHICLE") {
                    parent = strip_blocked_end(list, ctx, &s, parent);
                }
                let path =
                    build_actual_path(list, ctx, object, surfaces, from, parent, center, false)?;
                release(&mut list.pathfinder, parent);
                return Ok(Some(path));
            }
        }
        list.pathfinder.put_on_closed_list(parent);
        if count < ATTACK_CELL_LIMIT {
            check_change_layers(&mut list.pathfinder, parent);
            count += examine_neighboring_cells(
                list,
                ctx,
                &s,
                false,
                parent,
                Some(goal),
                start,
                attack_distance,
            )?;
        }
    }
    list.pathfinder.is_tunneling = false;
    release(&mut list.pathfinder, last_parent);
    Ok(None)
}

/// The end of a vehicle's attack path: back along the last dozen cells, past
/// the last one it cannot use, with its full radius past one blocked. A unit
/// standing idle there does not count, as it will move away.
fn strip_blocked_end(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    parent: usize,
) -> usize {
    let mut last_blocked = None;
    let mut cur = Some(parent);
    let mut use_large_radius = false;
    let mut limit = 12;
    while let Some(at) = cur {
        limit -= 1;
        if limit < 0 {
            break;
        }
        let pf = &list.pathfinder;
        let probe = Searcher {
            object: s.object,
            ignore: s.ignore,
            surfaces: s.surfaces,
            crusher: s.crusher,
            is_human: s.is_human,
            radius: if use_large_radius { s.radius } else { 0 },
            center: if use_large_radius { s.center } else { true },
            infantry: is_infantry(list, ctx, s.object),
        };
        let unit_idle = pf.c(at).info.is_some_and(|info| {
            list.find(info.pos_unit).is_some_and(|unit| {
                ai_module(list, unit).is_some_and(|m| {
                    matches!(
                        &list.objects[unit].modules[m].state,
                        ModuleState::Ai(state) if state.is_idle()
                    )
                })
            })
        });
        let mut info = Movement::default();
        let movable = check_for_movement(
            list,
            ctx,
            &probe,
            pf.layer_of(at),
            pf.xy(at),
            false,
            &mut info,
        );
        let by_allies = !unit_idle && (info.ally_fixed_count > 0 || info.ally_goal);
        if !movable || info.enemy_fixed || by_allies {
            last_blocked = Some(at);
            use_large_radius = true;
        } else {
            use_large_radius = false;
        }
        cur = pf.parent_of(at);
    }
    last_blocked.map_or(parent, |blocked| {
        list.pathfinder.parent_of(blocked).unwrap_or(blocked)
    })
}

/// `Pathfinder::internal_findHierarchicalPath`: an A* search from the
/// start's cell to the goal's block, stepping from block to block
/// through the cells on their edges, or from a bridge's one end to its
/// other in the block of either. Its path marks the blocks it crosses
/// passable, and those around its start. With `closest_ok`, a goal it
/// cannot reach (in its zone) gives the path to the cell it searched
/// nearest the goal.
#[allow(clippy::too_many_arguments)]
fn find_hierarchical_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    is_human: bool,
    surfaces: u32,
    from: [f32; 3],
    raw_to: [f32; 3],
    crusher: bool,
    closest_ok: bool,
) -> io::Result<Option<Path>> {
    if raw_to[0] == 0.0 && raw_to[1] == 0.0 {
        return Ok(None);
    }
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    // The start cell is the clipped start's; the path is built from the
    // start as given.
    let (clip_from, raw_to) = clip(list, from, raw_to);
    list.pathfinder.is_tunneling = false;
    let destination_layer = layer_for_destination(list, ctx, raw_to)?;
    let from_layer = layer_for_destination(list, ctx, from)?;
    let (cell, _) = world_to_cell(list, raw_to);
    let (start, _) = world_to_cell(list, clip_from);
    let pf = &mut list.pathfinder;
    let goal = pf
        .on(destination_layer, cell[0], cell[1])
        .expect("a clipped cell");
    if !pf.allocate(goal) {
        return Ok(None);
    }
    let parent = pf
        .on(from_layer, start[0], start[1])
        .expect("a clipped cell");
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(None);
    }
    let zone1 = pf.zones.effective_zone(surfaces, false, pf.c(parent).zone);
    let zone2 = pf.zones.effective_zone(surfaces, false, pf.c(goal).zone);
    if zone1 != zone2 {
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    pf.start_pathfind(parent, Some(goal));
    pf.closed_list = None;
    // A goal on a bridge is reached in that bridge's zone, in any block.
    let (goal_block_zone, goal_block) = if pf.layer_of(goal) == LAYER_GROUND {
        (
            pf.block_zone(surfaces, crusher, cell[0], cell[1]),
            Some([cell[0] / ZONE_BLOCK_SIZE, cell[1] / ZONE_BLOCK_SIZE]),
        )
    } else {
        (pf.c(goal).zone, None)
    };
    let mut closest = None;
    let mut closest_dist_sqr = 1_000_000.0f32 * 1_000_000.0;
    pf.open_with(parent);
    let start_layer = pf.layer_of(parent);
    if start_layer != LAYER_GROUND {
        // Starting on a bridge: on to the land at its ends.
        let layer = &pf.layers[start_layer as usize];
        let (ndx, to_ndx) = (layer.start_cell, layer.end_cell);
        if let (Some(to_cell), Some(start_cell)) =
            (pf.index(to_ndx[0], to_ndx[1]), pf.index(ndx[0], ndx[1]))
        {
            pf.remove_from_open_list(parent);
            pf.put_on_closed_list(parent);
            for end in [start_cell, to_cell] {
                if !pf.allocate(end) {
                    pf.out_of_hierarchical_infos(goal);
                    return Ok(None);
                }
                let cur_cost = pf.cost_to_hier_goal(end, parent);
                let rem_cost = pf.cost_to_hier_goal(end, goal);
                let info = pf.info_mut(end);
                info.cost_so_far = cur_cost as u16;
                info.total_cost = rem_cost as u16;
                pf.set_parent(end, parent);
                pf.put_on_sorted_open_list(end);
            }
        }
    }
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let pf = &mut list.pathfinder;
        let [px, py] = pf.xy(parent);
        let parent_zone = if pf.layer_of(parent) == LAYER_GROUND {
            pf.block_zone(surfaces, crusher, px, py)
        } else {
            pf.c(parent).zone
        };
        let block = [px / ZONE_BLOCK_SIZE, py / ZONE_BLOCK_SIZE];
        let mut reached_goal =
            parent_zone == goal_block_zone && goal_block.is_none_or(|goal| goal == block);
        let zones = &pf.zones;
        if !reached_goal
            && zones.blocks[(block[0] * zones.block_extent[1] + block[1]) as usize]
                .interacts_with_bridge
        {
            for l in 0..pf.layers.len() {
                let layer = &pf.layers[l];
                if layer.is_unused() || layer.destroyed {
                    continue;
                }
                let block_of = |c: [i32; 2]| [c[0] / ZONE_BLOCK_SIZE, c[1] / ZONE_BLOCK_SIZE];
                let (mut ndx, mut to_ndx) = (layer.start_cell, layer.end_cell);
                if block_of(ndx) != block {
                    (to_ndx, ndx) = (layer.start_cell, layer.end_cell);
                }
                if ndx[0] < 0 || ndx[1] < 0 || to_ndx[0] < 0 || to_ndx[1] < 0 {
                    continue;
                }
                if block_of(ndx) != block {
                    continue;
                }
                // The bridge connects to this block.
                if pf.block_zone(surfaces, crusher, ndx[0], ndx[1]) != parent_zone {
                    continue;
                }
                if layer.zone == goal_block_zone {
                    reached_goal = true;
                    break;
                }
                let Some(to_cell) = pf.index(to_ndx[0], to_ndx[1]) else {
                    continue;
                };
                if pf.on_list(to_cell) {
                    continue;
                }
                let Some(start_cell) = pf.index(ndx[0], ndx[1]) else {
                    continue;
                };
                if start_cell != parent {
                    if !pf.allocate(start_cell) {
                        pf.out_of_hierarchical_infos(goal);
                        return Ok(None);
                    }
                    pf.set_parent(start_cell, parent);
                    if !pf.on_list(start_cell) {
                        pf.put_on_closed_list(start_cell);
                    }
                }
                if !pf.allocate(to_cell) {
                    pf.out_of_hierarchical_infos(goal);
                    return Ok(None);
                }
                let cur_cost = pf.cost_to_hier_goal(to_cell, start_cell);
                let rem_cost = pf.cost_to_hier_goal(to_cell, goal);
                let cost = u32::from(pf.info(start_cell).cost_so_far) + cur_cost;
                let info = pf.info_mut(to_cell);
                info.cost_so_far = cost as u16;
                info.total_cost = (cost + rem_cost) as u16;
                pf.set_parent(to_cell, start_cell);
                pf.put_on_sorted_open_list(to_cell);
            }
        }
        if reached_goal {
            if parent != goal {
                pf.set_parent(goal, parent);
            }
            list.pathfinder.is_tunneling = false;
            let path = build_hierarchical_path(list, ctx, from, goal)?;
            let pf = &mut list.pathfinder;
            if !pf.failover.use_fixed {
                if pf.c(goal).info.is_some() && !pf.on_list(goal) {
                    pf.release(goal);
                }
                pf.release(parent);
                pf.clean_open_and_closed_lists();
            } else {
                pf.clean_open_and_closed_lists();
                pf.release(parent);
                pf.release(goal);
            }
            return Ok(Some(path));
        }
        let dist_sqr = (sqr_index_distance(cell, [px, py])) as f32;
        if dist_sqr < closest_dist_sqr {
            closest = Some(parent);
            closest_dist_sqr = dist_sqr;
        }
        pf.put_on_closed_list(parent);
        let extent = pf.zones.block_extent;
        let [bx, by] = block;
        let mut examined = Vec::with_capacity(ZONE_BLOCK_SIZE as usize);
        // Left, right, top and bottom: the edge's cells from its middle
        // outward, each stepping out of the block.
        let sides = [
            (bx > 0, [-1, 0]),
            (bx < extent[0] - 1, [1, 0]),
            (by > 0, [0, -1]),
            (by < extent[1] - 1, [0, 1]),
        ];
        for (side, (present, delta)) in sides.into_iter().enumerate() {
            if !present {
                continue;
            }
            // The left side counts on from no zones examined; each other
            // side starts again.
            if side > 0 {
                examined.clear();
            }
            for i in 1..=ZONE_BLOCK_SIZE {
                let mut offset = i >> 1;
                if i & 1 != 0 {
                    offset = -offset;
                }
                let edge = |b: i32, far: bool| {
                    b * ZONE_BLOCK_SIZE + if far { ZONE_BLOCK_SIZE - 1 } else { 0 }
                };
                let middle = |b: i32| b * ZONE_BLOCK_SIZE + ZONE_BLOCK_SIZE / 2 + offset;
                let scan = if delta[0] != 0 {
                    [edge(bx, delta[0] > 0), middle(by)]
                } else {
                    [middle(bx), edge(by, delta[1] > 0)]
                };
                let pf = &list.pathfinder;
                let Some(at) = pf.index(scan[0], scan[1]) else {
                    continue;
                };
                if pf.on_list(at)
                    && parent_zone == pf.block_zone(surfaces, crusher, scan[0], scan[1])
                {
                    break;
                }
                if is_human {
                    let [lo, hi] = pf.logical_extent;
                    if scan[0] < lo[0] || scan[0] > hi[0] || scan[1] < lo[1] || scan[1] > hi[1] {
                        continue;
                    }
                }
                process_hierarchical_cell(
                    &mut list.pathfinder,
                    scan,
                    delta,
                    parent,
                    goal,
                    parent_zone,
                    &mut examined,
                    crusher,
                );
            }
        }
    }
    if let (true, Some(closest)) = (closest_ok, closest) {
        list.pathfinder.is_tunneling = false;
        let path = build_hierarchical_path(list, ctx, from, closest)?;
        let pf = &mut list.pathfinder;
        if !pf.failover.use_fixed {
            if pf.c(goal).info.is_some() && !pf.on_list(goal) {
                pf.release(goal);
            }
            pf.clean_open_and_closed_lists();
        } else {
            pf.clean_open_and_closed_lists();
            pf.release(last_parent);
            pf.release(goal);
        }
        return Ok(Some(path));
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.end_search(last_parent, goal);
    Ok(None)
}

/// The squared distance between two cells' indices.
fn sqr_index_distance(a: [i32; 2], b: [i32; 2]) -> i32 {
    let (dx, dy) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
    dx * dx + dy * dy
}

/// `Pathfinder::processHierarchicalCell`: from an edge cell in the
/// parent's zone (for ground units) that already has an info and is on
/// no list, a step into the next block's cell in the same global zone,
/// and in a zone not yet stepped into from this side, opens that cell.
/// A pinch at either end costs more, and leaves the zone to be stepped
/// into again.
#[allow(clippy::too_many_arguments)]
fn process_hierarchical_cell(
    pf: &mut Pathfinder,
    scan: [i32; 2],
    delta: [i32; 2],
    parent: usize,
    goal: usize,
    parent_zone: u16,
    examined: &mut Vec<u16>,
    crusher: bool,
) {
    let ground = surface!("GROUND");
    let Some(new) = pf.index(scan[0], scan[1]) else {
        return;
    };
    if parent_zone == super::zone::UNINITIALIZED_ZONE {
        return;
    }
    if parent_zone != pf.block_zone(ground, crusher, scan[0], scan[1]) {
        return;
    }
    if pf.c(new).info.is_none() || pf.on_list(new) {
        return;
    }
    if parent_zone != pf.c(new).zone {
        return;
    }
    let adjacent = [scan[0] + delta[0], scan[1] + delta[1]];
    let Some(adj) = pf.index(adjacent[0], adjacent[1]) else {
        return;
    };
    if pf.on_list(adj) {
        return;
    }
    let parent_global = pf.zones.effective_zone(ground, crusher, parent_zone);
    let new_zone = pf.block_zone(ground, crusher, adjacent[0], adjacent[1]);
    let new_global = pf.zones.effective_zone(ground, crusher, new_zone);
    if new_global != parent_global || examined.contains(&new_zone) {
        return;
    }
    if !pf.on_list(new) {
        pf.put_on_closed_list(new);
    }
    if !pf.allocate(adj) {
        return;
    }
    let mut cur_cost = pf.cost_to_hier_goal(adj, parent);
    let rem_cost = pf.cost_to_hier_goal(adj, goal);
    if pf.c(adj).pinched || pf.c(new).pinched {
        cur_cost += 2 * COST_ORTHOGONAL;
    } else {
        examined.push(new_zone);
    }
    let cost = u32::from(pf.info(parent).cost_so_far) + cur_cost;
    let info = pf.info_mut(adj);
    info.cost_so_far = cost as u16;
    info.total_cost = (cost + rem_cost) as u16;
    pf.set_parent(adj, parent);
    pf.put_on_sorted_open_list(adj);
}

/// `Pathfinder::buildHierachicalPath`: the cells' path, then the blocks
/// within a block's width of its start are marked passable.
fn build_hierarchical_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    goal: usize,
) -> io::Result<Path> {
    let mut path = Path::default();
    prepend_cells(list, ctx, &mut path, from, goal, true)?;
    let pos = path.nodes[path.first().expect("a node")].position;
    let reach = ZONE_BLOCK_SIZE as f32 * PATHFIND_CELL_SIZE_F;
    let (lo, _) = world_to_cell(list, [pos[0] - reach, pos[1] - reach, pos[2]]);
    let (hi, _) = world_to_cell(list, [pos[0] + reach, pos[1] + reach, pos[2]]);
    for i in lo[0]..=hi[0] {
        for j in lo[1]..=hi[1] {
            list.pathfinder.set_passable(i, j, true);
        }
    }
    Ok(path)
}

/// `Pathfinder::checkChangeLayers`: a cell leading onto or off a layer
/// opens the cell at its place on the other, at the same cost, its next
/// step in the search.
fn check_change_layers(pf: &mut Pathfinder, parent: usize) {
    let connect = pf.c(parent).connect_layer;
    if connect == LAYER_INVALID {
        return;
    }
    let [x, y] = pf.xy(parent);
    let Some(new) = pf.on(connect, x, y) else {
        return;
    };
    if pf.on_list(new) || !pf.allocate(new) {
        return;
    }
    pf.set_parent(new, parent);
    let (cost, total) = (pf.info(parent).cost_so_far, pf.info(parent).total_cost);
    let info = pf.info_mut(new);
    info.cost_so_far = cost;
    info.total_cost = total;
    pf.put_on_sorted_open_list(new);
}

/// `Pathfinder::prependCells`: from the goal back to the start, a node
/// in each cell (its middle or corner, on its layer) whose block is
/// marked passable; a step onto or off a cliff cannot be optimized past,
/// and a step between layers gives the node after it the layer above the
/// ground. The start's cell gets a node only when it is the goal; the
/// unit's own position heads the path.
fn prepend_cells(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    path: &mut Path,
    from: [f32; 3],
    goal: usize,
    center: bool,
) -> io::Result<()> {
    let pf = &list.pathfinder;
    let goal_null = pf.parent_of(goal).is_none();
    let (mut cell, mut prev): (usize, Option<usize>) = (goal, None);
    while let Some(parent) = list.pathfinder.parent_of(cell) {
        let pf = &mut list.pathfinder;
        let [x, y] = pf.xy(cell);
        let layer = pf.layer_of(cell);
        pf.set_passable(x, y, true);
        if let Some(p) = prev.filter(|&p| pf.xy(p) == [x, y]) {
            // Transitioning layers.
            let node_layer = if layer == LAYER_GROUND {
                pf.layer_of(p)
            } else {
                layer
            };
            let head = path.first().expect("a node");
            path.nodes[head].layer = node_layer;
            cell = parent;
            continue;
        }
        let mut can_optimize = true;
        let kind = pf.c(cell).kind;
        let prev_kind = prev.map(|p| pf.c(p).kind);
        if kind == CellType::Cliff {
            if prev_kind.is_some_and(|k| k != CellType::Cliff) {
                if let Some(head) = path.first() {
                    path.nodes[head].can_optimize = false;
                }
            }
        } else if prev_kind == Some(CellType::Cliff) {
            can_optimize = false;
        }
        let pos = adjust_coord_to_cell(list, ctx, [x, y], center, layer)?;
        path.prepend_node(pos, layer);
        let head = path.first().expect("a node");
        path.nodes[head].can_optimize = can_optimize;
        let pf = &mut list.pathfinder;
        if pf.is_blocked_by_ally(cell) {
            path.blocked_by_ally = true;
        }
        if let Some(p) = prev {
            pf.info_mut(p).path_parent = Link::NONE;
        }
        prev = Some(cell);
        cell = parent;
    }
    let pf = &mut list.pathfinder;
    // A start reached through a dangling parent has no info, whose place
    // retail would crash reading: the community build ends the path at
    // the cell before it and switches to the crash-fixed pathfinding
    // (community `AIPathfind.cpp:5311-5339`).
    let switch = !pf.failover.use_fixed && pf.c(cell).info.is_none();
    if switch {
        cell = prev.unwrap_or(cell);
    }
    let [x, y] = pf.xy(cell);
    let layer = pf.layer_of(cell);
    pf.set_passable(x, y, true);
    if goal_null {
        let pos = adjust_coord_to_cell(list, ctx, [x, y], center, layer)?;
        path.prepend_node(pos, layer);
    }
    let head = path.nodes[path.first().expect("a node")].position;
    if from[0] != head[0] || from[1] != head[1] {
        path.prepend_node(from, layer);
    }
    if switch {
        list.pathfinder.switch_to_fixed();
    }
    Ok(())
}

/// `Pathfinder::internalFindPath`: an A* search over the cells from the
/// unit's (on its layer) to the destination's (on the layer there), which the unit
/// must be able to claim, reach in its zone (as terrain, from inside an
/// obstacle) and stand on. A unit off the cells its surfaces cross
/// tunnels out, ignoring them until it reaches one it can stand on.
fn internal_find_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    downhill_only: bool,
    from: [f32; 3],
    raw_to: [f32; 3],
) -> io::Result<Option<Path>> {
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let player = controlling_player(list, ctx, object);
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human: ctx.players.players[player].player_type != PlayerType::Computer,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    if raw_to[0] == 0.0 && raw_to[1] == 0.0 {
        return Ok(None);
    }
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    // The start cell is the clipped start's; the start's validity and
    // the path are the start as given.
    let (clip_from, mut to) = clip(list, from, raw_to);
    if !center {
        to[0] += PATHFIND_CELL_SIZE_F / 2.0;
        to[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    list.pathfinder.is_tunneling = false;
    let (cell, overflow) = world_to_cell(list, to);
    if overflow {
        return Ok(None);
    }
    let destination_layer = layer_for_destination(list, ctx, to)?;
    if !check_destination(list, ctx, object, cell, destination_layer, radius, center)? {
        return Ok(None);
    }
    let (start, _) = world_to_cell(list, clip_from);
    let layer = list.objects[object].layer;
    let pf = &mut list.pathfinder;
    let goal = pf
        .on(destination_layer, cell[0], cell[1])
        .expect("a cell on the map");
    let parent = pf.on(layer, start[0], start[1]).expect("a clipped cell");
    if !pf.allocate(goal) {
        return Ok(None);
    }
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(None);
    }
    pf.is_tunneling = pf.c(parent).kind == CellType::Obstacle;
    let zones = &pf.zones;
    let mut zone1 = zones.effective_zone(surfaces, s.crusher, pf.c(parent).zone);
    let mut zone2 = zones.effective_zone(surfaces, s.crusher, pf.c(goal).zone);
    if (layer == LAYER_WALL && zone1 == 0) || (destination_layer == LAYER_WALL && zone2 == 0) {
        // Retail returns here without releasing either cell, whose infos
        // stay out of the pool; the crash-fixed pathfinding releases them.
        if pf.failover.use_fixed {
            pf.release(goal);
            pf.release(parent);
        }
        return Ok(None);
    }
    // Into or out of a building, its terrain's zones.
    if is_obstacle_present(pf.c(goal), pf.ignore_obstacle, pf.failover.use_fixed) || pf.is_tunneling
    {
        zone2 = zones.effective_zone(surfaces, s.crusher, zones.effective_terrain_zone(zone2));
        zone1 = zones.effective_zone(surfaces, s.crusher, zones.effective_terrain_zone(zone1));
    }
    if zone1 != zone2 {
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    if !valid_movement_position(list, s.crusher, destination_layer, surfaces, to) {
        let pf = &mut list.pathfinder;
        pf.is_tunneling = false;
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    if !valid_movement_position(list, s.crusher, layer, surfaces, from) {
        list.pathfinder.is_tunneling = true;
    }
    let pf = &mut list.pathfinder;
    pf.start_pathfind(parent, Some(goal));
    pf.open_with(parent);
    pf.closed_list = None;
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        if parent == goal {
            list.pathfinder.is_tunneling = false;
            let path = build_actual_path(list, ctx, object, surfaces, from, goal, center, false)?;
            list.pathfinder.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        examine_neighboring_cells(list, ctx, &s, downhill_only, parent, Some(goal), start, 0)?;
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.end_search(last_parent, goal);
    Ok(None)
}

/// Whether the unit's box over a cell touches the optimized segments of
/// a path it is moving away from.
fn overlaps_path(path: &Path, bounds: [[f32; 2]; 2]) -> bool {
    let mut node = path.first();
    while let Some(n) = node {
        let Some(next) = path.nodes[n].next_optimized else {
            break;
        };
        let (a, b) = (path.nodes[n].position, path.nodes[next].position);
        if line_in_region([a[0], a[1]], [b[0], b[1]], bounds) {
            return true;
        }
        node = Some(next);
    }
    false
}

/// `Pathfinder::getMoveAwayFromPath`: an A* search with no goal from the unit to the nearest cell it can claim where it
/// stays clear of the paths it is moving away from, and at least a cell
/// from where it starts. The search starts from indexes half a cell
/// twice along x (as the original adds them) from a unit between cells,
/// which its start's info holds, though the cell is the unit's own.
pub(crate) fn get_move_away_from_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
    avoid: &Path,
    avoid2: Option<&Path>,
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let o = &list.objects[object];
    let layer = o.layer;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    let (other_radius, other_center) = radius_and_center(&list.objects[other].geometry);
    let (radius, center) = radius_and_center(&o.geometry);
    let from = o.position;
    let mut start_pos = from;
    if !center {
        start_pos[0] += PATHFIND_CELL_SIZE_F * 0.5;
        start_pos[0] += PATHFIND_CELL_SIZE_F * 0.5;
    }
    let (start, _) = world_to_cell(list, start_pos);
    let (cell, _) = world_to_cell(list, from);
    let Some(module) = ai_module(list, object) else {
        return Ok(None);
    };
    let crate::module::ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let (surfaces, downhill_only) = (
        ai.locomotor_set.valid_surfaces,
        ai.locomotor_set.downhill_only,
    );
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    let pf = &mut list.pathfinder;
    pf.set_all_passable(true);
    let first = pf.on(layer, cell[0], cell[1]).expect("a clipped cell");
    pf.is_tunneling = !valid_movement_cell(
        pf.c(first),
        pf.ignore_obstacle,
        s.crusher,
        surfaces,
        pf.failover.use_fixed,
    );
    let mut info = Movement::default();
    if !check_for_movement(list, ctx, &s, layer, start, false, &mut info) || info.enemy_fixed {
        list.pathfinder.is_tunneling = true;
    }
    // `allocateInfo` keeps an existing cell info's own coordinates; only a
    // newly allocated one takes the adjusted start cell. A unit standing on
    // the start cell therefore searches from that cell, not from the
    // half-cell offset the original adds for a unit between cells.
    let first_had_info = list.pathfinder.c(first).info.is_some();
    let pf = &mut list.pathfinder;
    if !pf.allocate(first) {
        return Ok(None);
    }
    pf.start_alias = (!first_had_info && start != cell).then_some((first, start));
    pf.start_pathfind(first, None);
    pf.open_with(first);
    pf.closed_list = None;
    let mut box_half_width = radius as f32 * PATHFIND_CELL_SIZE_F - PATHFIND_CELL_SIZE_F / 4.0;
    if center {
        box_half_width += PATHFIND_CELL_SIZE_F / 2.0;
    }
    box_half_width += other_radius as f32 * PATHFIND_CELL_SIZE_F;
    if other_center {
        box_half_width += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let mut last_parent = first;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let parent_xy = list.pathfinder.xy(parent);
        let parent_layer = list.pathfinder.layer_of(parent);
        let at = adjust_coord_to_cell(list, ctx, parent_xy, center, parent_layer)?;
        let bounds = [
            [at[0] - box_half_width, at[1] - box_half_width],
            [at[0] + box_half_width, at[1] + box_half_width],
        ];
        let overlap = overlaps_path(avoid, bounds)
            || avoid2.is_some_and(|path| overlaps_path(path, bounds))
            // It didn't move: it always moves at least a cell.
            || parent_xy == start;
        if !overlap
            && check_destination(list, ctx, object, parent_xy, parent_layer, radius, center)?
        {
            list.pathfinder.is_tunneling = false;
            let path = build_actual_path(list, ctx, object, surfaces, from, parent, center, false)?;
            let pf = &mut list.pathfinder;
            pf.start_alias = None;
            pf.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        examine_neighboring_cells(list, ctx, &s, downhill_only, parent, None, start, 0)?;
    }
    let pf = &mut list.pathfinder;
    pf.start_alias = None;
    pf.is_tunneling = false;
    pf.clean_open_and_closed_lists();
    if pf.failover.use_fixed {
        pf.release(last_parent);
    }
    Ok(None)
}

/// `Pathfinder::findSafePath`: the nearest cell it can stand in beyond the
/// radius of both repulsors, or the farthest so far once the search is big,
/// or the last when it runs out.
pub(crate) fn find_safe_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    repulsor1: [f32; 3],
    repulsor2: [f32; 3],
    repulsor_radius: f32,
) -> io::Result<Option<Path>> {
    /// A rather expensive operation, so the search is limited.
    const MAX_CELLS: i32 = 2000;
    known_zones(list)?;
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let o = &list.objects[object];
    let layer = o.layer;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    let (radius, center) = radius_and_center(&o.geometry);
    let from = o.position;
    let (start, _) = world_to_cell(list, from);
    let Some(module) = ai_module(list, object) else {
        return Ok(None);
    };
    let crate::module::ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let (surfaces, downhill_only) = (
        ai.locomotor_set.valid_surfaces,
        ai.locomotor_set.downhill_only,
    );
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    let repulsor_dist_sqr = repulsor_radius * repulsor_radius;
    let pf = &mut list.pathfinder;
    pf.set_all_passable(true);
    let first = pf.on(layer, start[0], start[1]).expect("a clipped cell");
    if !pf.allocate(first) {
        return Ok(None);
    }
    pf.start_pathfind(first, None);
    pf.open_with(first);
    pf.closed_list = None;
    let mut cell_count = 0;
    let mut farthest_distance_sqr = 0.0;
    let mut last_parent = first;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let parent_xy = list.pathfinder.xy(parent);
        let parent_layer = list.pathfinder.layer_of(parent);
        let at = adjust_coord_to_cell(list, ctx, parent_xy, center, parent_layer)?;
        let dist_sqr_to = |pos: [f32; 3]| {
            let (dx, dy) = (at[0] - pos[0], at[1] - pos[1]);
            dx * dx + dy * dy
        };
        let dist_sqr = dist_sqr_to(repulsor2).min(dist_sqr_to(repulsor1));
        let mut ok = dist_sqr > repulsor_dist_sqr;
        if list.pathfinder.open_list.is_none() && cell_count > 0 {
            // The search space is exhausted: the last cell will do.
            ok = true;
        }
        if dist_sqr > farthest_distance_sqr {
            farthest_distance_sqr = dist_sqr;
            if cell_count > MAX_CELLS {
                ok = true;
            }
        }
        if ok && check_destination(list, ctx, object, parent_xy, parent_layer, radius, center)? {
            let path = build_actual_path(list, ctx, object, surfaces, from, parent, center, false)?;
            list.pathfinder.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        cell_count +=
            examine_neighboring_cells(list, ctx, &s, downhill_only, parent, None, start, 0)?;
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.clean_open_and_closed_lists();
    if pf.failover.use_fixed {
        pf.release(last_parent);
    }
    Ok(None)
}

/// `Pathfinder::examineNeighboringCells` toward a goal: first the cells
/// in a straight line to the goal (`examineCellsCallback`), each opened
/// as a step from the one before while the way is clear; then the eight
/// neighbors, a diagonal only beside an open orthogonal one. A neighbor
/// costs more for each turn, for a pinch, a cliff no higher than a
/// cell, allies standing in it or moving near the start, a block not
/// marked passable, or an obstacle. With no goal, no line is tried and
/// no cost remains. The count of cells newly given infos.
#[allow(clippy::too_many_arguments)]
fn examine_neighboring_cells(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    downhill_only: bool,
    parent: usize,
    goal: Option<usize>,
    start: [i32; 2],
    attack_distance: i32,
) -> io::Result<i32> {
    let thing = &ctx.things.templates[list.objects[s.object].template];
    let can_path_through_units = ai_can_path_through_units(list, s.object);
    let parent_layer = list.pathfinder.layer_of(parent);
    if let Some(goal) =
        goal.filter(|_| attack_distance == 0 && !list.pathfinder.is_tunneling && !downhill_only)
    {
        let (from, to) = (list.pathfinder.xy(parent), list.pathfinder.xy(goal));
        // The line's cells are visited in order; each is examined as the
        // callback would, the search's lists changing as it goes.
        let mut line = LineWalk::new(from, to);
        // Whether this generation's line verdicts may be read, asked as
        // `examine_cell_on_line` would at the first step it reaches the
        // check, and again after each step it examines in full.
        let mut memo = None;
        while let Some((prev, cell)) = line.next(&list.pathfinder, LAYER_GROUND) {
            // The walk's handles are the parent layer's when that is the
            // ground's.
            if parent_layer == LAYER_GROUND && prev.is_some() && !list.pathfinder.is_tunneling {
                let usable = *memo.get_or_insert_with(|| list.pathfinder.line_memo_usable(s));
                let from_cell = line.prev_cell.expect("a cell before");
                let known = usable
                    .then(|| list.pathfinder.line_step_known(from_cell, line.cell))
                    .flatten();
                if let Some(stop) = known {
                    #[cfg(debug_assertions)]
                    assert_eq!(
                        cell_passes_line(list, ctx, s, from_cell, line.cell, cell).0,
                        !stop,
                        "a search's line verdict"
                    );
                    if stop {
                        break;
                    }
                    continue;
                }
                memo = None;
            }
            let known = (parent_layer == LAYER_GROUND).then_some((line.prev_cell, line.cell));
            if examine_cell_on_line(list, ctx, s, parent_layer, prev, cell, to, known) != 0 {
                break;
            }
        }
    }
    let mut cell_count = 0;
    let mut neighbor_flags = [false; 8];
    const ADJACENT: [usize; 5] = [0, 1, 2, 3, 0];
    let [px, py] = list.pathfinder.xy(parent);
    // What `costSoFar` and `costToGoal` read of the parent and the goal,
    // which the neighbors do not change.
    let parent_prev = {
        let pf = &list.pathfinder;
        pf.prev_of(parent)
    };
    let goal_xy = goal.map(|goal| list.pathfinder.xy(goal));
    for (i, delta) in DELTA.iter().enumerate() {
        neighbor_flags[i] = false;
        let coord = [px + delta[0], py + delta[1]];
        let Some(new) = list.pathfinder.on(parent_layer, coord[0], coord[1]) else {
            continue;
        };
        let pf = &list.pathfinder;
        if s.is_human {
            let [lo, hi] = pf.logical_extent;
            if coord[0] < lo[0] || coord[1] < lo[1] || coord[0] > hi[0] || coord[1] > hi[1] {
                continue;
            }
        }
        if pf.on_list(new) {
            continue;
        }
        if i >= 4 && !neighbor_flags[ADJACENT[i - 4]] && !neighbor_flags[ADJACENT[i - 3]] {
            continue;
        }
        // Asked of every neighbor in the original; it reads only the zone
        // blocks, so the cells skipped above need not ask it.
        let not_zone_passable =
            pf.layer_of(new) == LAYER_GROUND && !pf.is_passable(coord[0], coord[1]);
        if downhill_only {
            let height = |c: [i32; 2]| {
                let (x, y) = (
                    c[0] as f32 * PATHFIND_CELL_SIZE_F,
                    c[1] as f32 * PATHFIND_CELL_SIZE_F,
                );
                ground_height(ctx.terrain, x, y)
            };
            if height([px, py]) < height(coord) {
                continue;
            }
        }
        let mut movement_valid = true;
        let mut dozer_hack = false;
        if !valid_movement_cell(
            pf.c(new),
            pf.ignore_obstacle,
            s.crusher,
            s.surfaces,
            pf.failover.use_fixed,
        ) {
            movement_valid = false;
            if kind_of!(thing, "DOZER") && pf.c(new).kind == CellType::Obstacle {
                let obstacle = pf.c(new).obstacle_id(pf.failover.use_fixed);
                if let Some(obstacle) = list.find(obstacle) {
                    if relationship(list, ctx, s.object, obstacle) != Relationship::Enemies {
                        movement_valid = true;
                        dozer_hack = true;
                    }
                }
            }
            if !movement_valid && !pf.is_tunneling {
                continue;
            }
        }
        if !dozer_hack {
            neighbor_flags[i] = true;
        }
        let mut info = Movement::default();
        let dx = (coord[0] - start[0]).abs();
        let dy = (coord[1] - start[1]).abs();
        if !search_check_for_movement(list, ctx, s, parent_layer, coord, &mut info)
            || info.enemy_fixed
        {
            if !list.pathfinder.is_tunneling {
                continue;
            }
            movement_valid = false;
        }
        let pf = &mut list.pathfinder;
        if movement_valid && !pf.c(new).pinched {
            pf.is_tunneling = false;
        }
        let new_xy = pf.xy_at(new, coord);
        if pf.c(new).info.is_none() {
            if !pf.allocate_xy(new, new_xy) {
                return Ok(cell_count);
            }
            cell_count += 1;
        }
        let mut new_cost = pf.cost_so_far_xy(new, new_xy, parent, [px, py], parent_prev);
        if info.ally_moving && dx < 10 && dy < 10 {
            new_cost += 3 * COST_DIAGONAL;
        }
        let pinched = pf.c(new).pinched;
        if pf.c(new).kind == CellType::Cliff && !pinched {
            let height = |c: [i32; 2]| {
                let (x, y) = (
                    c[0] as f32 * PATHFIND_CELL_SIZE_F,
                    c[1] as f32 * PATHFIND_CELL_SIZE_F,
                );
                ground_height(ctx.terrain, x, y)
            };
            if (height([px, py]) - height(coord)).abs() < PATHFIND_CELL_SIZE_F {
                new_cost += 7 * COST_DIAGONAL;
            }
        } else if pinched {
            new_cost += COST_ORTHOGONAL;
        }
        pf.set_blocked_by_ally(new, false);
        if info.ally_fixed_count > 0 {
            if !can_path_through_units {
                pf.set_blocked_by_ally(new, true);
            }
            new_cost += 3 * COST_DIAGONAL;
        }
        let mut cost_remaining = goal_xy.map_or(0, |goal_xy| cost_to_goal_xy(new_xy, goal_xy));
        if let (Some([gx, gy]), true) = (goal_xy, attack_distance != 0) {
            // Near enough to shoot costs nothing more, and an ally's goal
            // is worth going around.
            let (dx, dy) = (coord[0] - gx, coord[1] - gy);
            let cost = (COST_ORTHOGONAL as f32 * ((dx * dx + dy * dy) as f32).sqrt()) as i32;
            cost_remaining = (cost - attack_distance / 2).max(0) as u32;
            if info.ally_goal {
                new_cost += if kind_of!(thing, "VEHICLE") {
                    3 * COST_ORTHOGONAL
                } else {
                    COST_ORTHOGONAL
                };
            }
        }
        if not_zone_passable {
            new_cost += 100 * COST_ORTHOGONAL;
        }
        if pf.c(new).kind == CellType::Obstacle {
            new_cost += 100 * COST_ORTHOGONAL;
        }
        if pf.is_tunneling
            && !valid_movement_cell(
                pf.c(new),
                pf.ignore_obstacle,
                s.crusher,
                s.surfaces,
                pf.failover.use_fixed,
            )
        {
            new_cost += 10 * COST_ORTHOGONAL;
        }
        pf.info_mut(new).cost_so_far = new_cost as u16;
        pf.set_parent(new, parent);
        if pf.is_tunneling {
            cost_remaining = 0;
        }
        pf.info_mut(new).total_cost = (new_cost + cost_remaining) as u16;
        if pf.info(new).closed {
            pf.remove_from_closed_list(new);
        }
        if pf.info(new).open {
            pf.remove_from_open_list(new);
        }
        pf.put_on_sorted_open_list(new);
    }
    Ok(cell_count)
}

/// `Pathfinder::examineCellsCallback`: a cell on the straight line to
/// the goal, after the first, is opened as a step from the one before
/// it (at half a step's cost) if the unit can stand and pass there; a
/// cell already on a list keeps a cheaper way. Non-zero stops the line.
#[allow(clippy::too_many_arguments)]
fn examine_cell_on_line(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    layer: u8,
    from: Option<[i32; 2]>,
    to: [i32; 2],
    goal_xy: [i32; 2],
    known: Option<(Option<usize>, usize)>,
) -> i32 {
    if list.pathfinder.is_tunneling {
        return 1;
    }
    let Some(from) = from else {
        return 0;
    };
    let pf = &list.pathfinder;
    let on = |c: [i32; 2]| pf.on(layer, c[0], c[1]).expect("a cell on the line");
    let (from, at, ground) = match known {
        Some((Some(prev), at)) => {
            debug_assert_eq!((prev, at), (on(from), on(to)), "the walk's cells");
            (prev, at, layer == LAYER_GROUND)
        }
        _ => (on(from), on(to), false),
    };
    // On the ground, both of the walk's cells are ground cells, so the
    // checks below that read nothing of the line before the cell are
    // answered once a search ([`MovementMemo`]).
    let memo = ground && list.pathfinder.line_memo_usable(s);
    let slot = memo.then(|| list.pathfinder.cells[at].movement);
    let known_verdict = slot
        .filter(|slot| slot.stamp == list.pathfinder.movement_memo.generation)
        .map(|slot| slot.line)
        .filter(|&line| line != LINE_UNKNOWN);
    let passes = match known_verdict {
        Some(line) => {
            #[cfg(debug_assertions)]
            assert_eq!(
                cell_passes_line(list, ctx, s, from, at, to).0,
                line == LINE_PASS,
                "a search's line verdict"
            );
            line == LINE_PASS
        }
        None => {
            let (passes, asked_movement) = cell_passes_line(list, ctx, s, from, at, to);
            if memo && asked_movement {
                list.pathfinder.cells[at].movement.line =
                    if passes { LINE_PASS } else { LINE_STOP };
            }
            passes
        }
    };
    if !passes {
        return 1;
    }
    let pf = &mut list.pathfinder;
    // Most of a walk's cells are already on a list at no more than this
    // step's cost: what follows only clears the cell's blocked-by-ally
    // mark (its info is there to allocate, and a ground cell that is not
    // the start's alias is at its own place). The same, read directly.
    if ground && pf.start_alias.is_none_or(|(alias, _)| alias != at) {
        let from_cost = pf.cells[from]
            .info
            .as_ref()
            .expect("a cell's info")
            .cost_so_far;
        let new_cost = (f32::from(from_cost) + 0.5 * COST_ORTHOGONAL as f32) as u32;
        let fixed = pf.failover.use_fixed;
        let PathfindCell { info, own, .. } = &mut pf.cells[at];
        if let Some(info) = info
            .as_mut()
            .filter(|i| (i.open || i.closed) && u32::from(i.cost_so_far) <= new_cost)
        {
            if fixed {
                own.set_blocked_by_ally(false);
            } else {
                info.blocked_by_ally = false;
            }
            return 0;
        }
    }
    let on_list = pf.on_list(at);
    let new_cost = (f32::from(pf.info(from).cost_so_far) + 0.5 * COST_ORTHOGONAL as f32) as u32;
    let at_xy = pf.xy_at(at, to);
    if !pf.allocate_xy(at, at_xy) {
        return 1;
    }
    pf.set_blocked_by_ally(at, false);
    let cost_remaining = cost_to_goal_xy(at_xy, goal_xy);
    if on_list && u32::from(pf.info(at).cost_so_far) <= new_cost {
        return 0;
    }
    pf.info_mut(at).cost_so_far = new_cost as u16;
    pf.set_parent(at, from);
    pf.info_mut(at).total_cost = (new_cost + cost_remaining) as u16;
    if pf.info(at).closed {
        pf.remove_from_closed_list(at);
    }
    if pf.info(at).open {
        pf.remove_from_open_list(at);
    }
    pf.put_on_sorted_open_list(at);
    0
}

/// `examineCellsCallback`'s checks of a line's cell that change nothing
/// of the search, in its order: the unit can move onto it, its block is
/// passable (on the ground), it is not pinched, a human's unit stays in
/// the logical extent, the cells around it let the unit pass with no
/// enemy it cannot crush, and it is no cliff with no ally standing fixed
/// there. Also whether the cells around it were asked
/// ([`search_check_for_movement`], which remembers its answer).
fn cell_passes_line(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    from: usize,
    at: usize,
    to: [i32; 2],
) -> (bool, bool) {
    let pf = &list.pathfinder;
    if !valid_movement_cell(
        pf.c(at),
        pf.ignore_obstacle,
        s.crusher,
        s.surfaces,
        pf.failover.use_fixed,
    ) {
        return (false, false);
    }
    if pf.layer_of(at) == LAYER_GROUND && !pf.is_passable(to[0], to[1]) {
        return (false, false);
    }
    if pf.c(at).pinched {
        return (false, false);
    }
    if s.is_human {
        let [lo, hi] = pf.logical_extent;
        if to[0] < lo[0] || to[1] < lo[1] || to[0] > hi[0] || to[1] > hi[1] {
            return (false, false);
        }
    }
    let mut info = Movement::default();
    let from_layer = pf.layer_of(from);
    if !search_check_for_movement(list, ctx, s, from_layer, to, &mut info) || info.enemy_fixed {
        return (false, true);
    }
    let passes = list.pathfinder.c(at).kind != CellType::Cliff && info.ally_fixed_count == 0;
    (passes, true)
}

/// `Pathfinder::buildActualPath`: a pinched goal reached from a cell
/// that is not gives way to that cell; the path is built back from it
/// and optimized (around moving units too, when `blocked`).
#[allow(clippy::too_many_arguments)]
fn build_actual_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    mut goal: usize,
    center: bool,
    blocked: bool,
) -> io::Result<Path> {
    let pf = &list.pathfinder;
    if let Some(parent) = pf.parent_of(goal) {
        if pf.c(goal).pinched && !pf.c(parent).pinched {
            goal = parent;
        }
    }
    let mut path = Path::default();
    prepend_cells(list, ctx, &mut path, from, goal, center)?;
    optimize(list, ctx, object, surfaces, &mut path, blocked)?;
    Ok(path)
}

/// `Path::optimize`'s and `optimizeGroundPath`'s check for horizontal,
/// vertical and diagonal runs of steps, each of which is passable. Each run's
/// check leaves its last step's difference in dx or dy for the checks after
/// it, as the original's does.
fn straight_run(path: &Path, anchor: usize, node: usize) -> bool {
    let pos = |n: usize| path.nodes[n].position;
    let (a, n) = (pos(anchor), pos(node));
    let mut dx = (n[0] - a[0]) as i32;
    let mut dy = (n[1] - a[1]) as i32;
    let mut might_be_passable = false;
    let steps = |f: &mut dyn FnMut(i32, i32) -> bool| {
        let mut ok = true;
        let mut tmp = path.nodes[node].prev;
        while let Some(t) = tmp {
            if t == anchor {
                break;
            }
            let next = path.nodes[t].next.expect("a next node");
            let (tp, np) = (pos(t), pos(next));
            if !f((np[0] - tp[0]) as i32, (np[1] - tp[1]) as i32) {
                ok = false;
            }
            tmp = path.nodes[t].prev;
        }
        ok
    };
    if dx == 0 {
        might_be_passable = steps(&mut |x, _| {
            dx = x;
            x == 0
        });
    }
    if dy == 0 {
        might_be_passable = steps(&mut |_, y| {
            dy = y;
            y == 0
        });
    }
    if dx == dy {
        might_be_passable = steps(&mut |x, y| {
            dx = x;
            dy = y;
            y == x
        });
    }
    if dx == -dy {
        might_be_passable = steps(&mut |x, y| {
            dx = x;
            dy = y;
            y == -x
        });
    }
    might_be_passable
}

/// `Pathfinder::clearCellForDiameter`: the widest diameter up to the one asked
/// for, stepping down by two, whose square around a cell (without its outside
/// corners above a radius of one) is clear of obstacles, fences a crusher
/// cannot pass and fixed units that cannot be crushed; 0 for off the map. A
/// diameter of nothing that is clear answers 1.
fn clear_cell_for_diameter(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    cell_x: i32,
    cell_y: i32,
    layer: u8,
    diameter: i32,
) -> i32 {
    let pf = &list.pathfinder;
    // A ground square inside the map, and so every smaller one, reads its
    // cells straight from the map (port-only: the same cells `getCell`
    // answers, without the layer and bounds tests of each).
    if layer == LAYER_GROUND {
        let radius = diameter / 2;
        let above = if radius == 0 { 1 } else { radius };
        let [hx, hy] = pf.extent_hi;
        if cell_x - radius >= 0
            && cell_y - radius >= 0
            && cell_x + above - 1 <= hx
            && cell_y + above - 1 <= hy
        {
            let column = (hy + 1) as usize;
            let memo = &pf.movement_memo.clear;
            let key = memo.key(diameter, crusher);
            let slot = key.map(|_| &memo.answers[cell_x as usize * column + cell_y as usize]);
            if let (Some(key), Some(slot)) = (key, slot) {
                let known = slot.get();
                if known & !0x7fff == key {
                    let answer = (known & 0x7fff) as i32;
                    #[cfg(debug_assertions)]
                    assert_eq!(
                        answer,
                        clear_square_for_diameter(
                            list,
                            ctx,
                            crusher,
                            cell_x,
                            cell_y,
                            diameter,
                            |i, j| { pf.on(layer, i, j).map(|at| pf.c(at)) }
                        ),
                        "a ground search's clear diameter"
                    );
                    return answer;
                }
            }
            let answer =
                clear_square_for_diameter(list, ctx, crusher, cell_x, cell_y, diameter, |i, j| {
                    Some(&pf.cells[i as usize * column + j as usize])
                });
            if let (Some(key), Some(slot)) = (key, slot) {
                if (0..0x8000).contains(&answer) {
                    slot.set(key | answer as u64);
                }
            }
            return answer;
        }
    }
    clear_square_for_diameter(list, ctx, crusher, cell_x, cell_y, diameter, |i, j| {
        pf.on(layer, i, j).map(|at| pf.c(at))
    })
}

/// [`clear_cell_for_diameter`]'s walk, with the cell at a place (none off
/// the map).
#[inline(always)]
fn clear_square_for_diameter<'a>(
    list: &'a ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    cell_x: i32,
    cell_y: i32,
    mut diameter: i32,
    cell_at: impl Fn(i32, i32) -> Option<&'a PathfindCell>,
) -> i32 {
    let pf = &list.pathfinder;
    loop {
        let radius = diameter / 2;
        let above = if radius == 0 { 1 } else { radius };
        let cut_corners = radius > 1;
        let mut clear = true;
        for i in cell_x - radius..cell_x + above {
            let x_edge = i == cell_x - radius || i == cell_x + above - 1;
            for j in cell_y - radius..cell_y + above {
                let y_edge = j == cell_y - radius || j == cell_y + above - 1;
                if x_edge && y_edge && cut_corners {
                    continue;
                }
                let Some(cell) = cell_at(i, j) else {
                    return 0;
                };
                if cell.kind != CellType::Clear {
                    let fence = cell.kind == CellType::Obstacle
                        && cell.is_obstacle_fence(pf.failover.use_fixed);
                    if !fence || !crusher {
                        clear = false;
                    }
                }
                if cell.flags == CellFlags::UnitPresentFixed && diameter >= 2 {
                    let unit = cell.info.map_or(INVALID_ID, |i| i.pos_unit);
                    if let Some(unit) = list.find(unit) {
                        let level =
                            ctx.things.templates[list.objects[unit].template].crushable_level;
                        if level > i32::from(crusher) as _ {
                            clear = false;
                        }
                    }
                }
                if !clear {
                    break;
                }
            }
        }
        if clear {
            return if radius == 0 { 1 } else { 2 * radius };
        }
        if diameter < 2 {
            return 0;
        }
        diameter -= 2;
    }
}

/// `Pathfinder::groundCellsCallback`: a cell in the line to the goal, as wide
/// as the path and not yet looked at, opens as a step from the one before.
#[allow(clippy::too_many_arguments)]
fn examine_ground_cell_on_line(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    layer: u8,
    from: Option<[i32; 2]>,
    to: [i32; 2],
    crusher: bool,
    diameter: i32,
    goal: usize,
) -> i32 {
    let pf = &list.pathfinder;
    let Some(at) = pf.on(layer, to[0], to[1]) else {
        return 1;
    };
    let Some(from) = from.and_then(|f| pf.on(layer, f[0], f[1])) else {
        return 0;
    };
    if pf.on_list(at) {
        return 1;
    }
    // The width is the cell's own layer's: a line walked on a bridge's layer
    // that leaves the bridge reads the ground's cells, and their width.
    let to_layer = pf.layer_of(at);
    if clear_cell_for_diameter(list, ctx, crusher, to[0], to[1], to_layer, diameter) != diameter {
        return 1;
    }
    let pf = &mut list.pathfinder;
    if !pf.allocate(at) {
        return 1;
    }
    let cost = (f32::from(pf.info(from).cost_so_far) + 0.5 * COST_ORTHOGONAL as f32) as u32;
    let remaining = pf.cost_to_goal(at, goal);
    pf.set_blocked_by_ally(at, false);
    let info = pf.info_mut(at);
    info.cost_so_far = cost as u16;
    info.total_cost = (cost + remaining) as u16;
    pf.set_parent(at, from);
    pf.put_on_sorted_open_list(at);
    0
}

/// `Pathfinder::isGroundPathPassable`: each cell along the line, on its own
/// layer, is as wide as the path, or follows another of its bridge's
/// (`groundPathPassableCallback`). The line is looked at on `layer`, which
/// the optimizer has already set to the layer being optimized onto, so the
/// cells before a transition still report the ground's layer and must be as
/// wide as the path: only a clear bridge cell following another cell of the
/// same bridge gets past the width check.
fn is_ground_path_passable(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    start: [f32; 3],
    layer: u8,
    end: [f32; 3],
    diameter: i32,
) -> io::Result<bool> {
    let (start, _) = world_to_cell(list, start);
    let (end, _) = world_to_cell(list, end);
    let ret = iterate_cells_along_line(&list.pathfinder, start, end, |from, to| {
        let Some(at) = list.pathfinder.on(layer, to[0], to[1]) else {
            return Ok(0);
        };
        let to_layer = list.pathfinder.layer_of(at);
        let wide = clear_cell_for_diameter(list, ctx, crusher, to[0], to[1], to_layer, diameter);
        if wide == diameter {
            return Ok(0);
        }
        if let Some(from) = from {
            if to_layer != LAYER_GROUND {
                if let Some(f) = list.pathfinder.on(layer, from[0], from[1]) {
                    if list.pathfinder.layer_of(f) == to_layer {
                        return Ok(0);
                    }
                }
            }
        }
        Ok(1)
    })?;
    Ok(ret == 0)
}

/// `Path::optimizeGroundPath`: from each anchor, the farthest node (not more
/// than three steps past a change of layer) it reaches in a line as wide as
/// the path or by a straight run of steps becomes its next optimized node;
/// otherwise the next node does. Then a next node within two cells that is not
/// the last is passed over.
fn optimize_ground_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    path: &mut Path,
    diameter: i32,
) -> io::Result<()> {
    const ALLOWED_STEPS: i32 = 3;
    let mut anchor = path.first().expect("a node");
    let last = path.last().expect("a node");
    while anchor != last {
        let mut optimized_segment = false;
        let mut layer = path.nodes[anchor].layer;
        let mut cur_layer = layer;
        let mut count = 0;
        let mut node = path.nodes[anchor].next.expect("a next node");
        while let Some(next) = path.nodes[node].next {
            count += 1;
            if cur_layer == LAYER_GROUND {
                if path.nodes[node].layer != cur_layer {
                    layer = path.nodes[node].layer;
                    if count > ALLOWED_STEPS {
                        break;
                    }
                }
            } else if path.nodes[next].layer != cur_layer && count > ALLOWED_STEPS {
                break;
            }
            cur_layer = path.nodes[node].layer;
            node = next;
        }
        while node != anchor {
            let (a, n) = (path.nodes[anchor].position, path.nodes[node].position);
            if is_ground_path_passable(list, ctx, crusher, a, layer, n, diameter)?
                || straight_run(path, anchor, node)
            {
                path.set_next_optimized(anchor, Some(node));
                anchor = node;
                optimized_segment = true;
                break;
            }
            node = path.nodes[node].prev.expect("a previous node");
        }
        if !optimized_segment {
            let next = path.nodes[anchor].next;
            path.set_next_optimized(anchor, next);
            anchor = next.expect("a next node");
        }
    }
    let mut anchor = path.first();
    while let Some(at) = anchor {
        if let Some(node) = path.nodes[at].next_optimized {
            let after = path.nodes[node].next_optimized;
            if after.is_some() {
                let (a, n) = (path.nodes[at].position, path.nodes[node].position);
                let (dx, dy) = (n[0] - a[0], n[1] - a[1]);
                if dx * dx + dy * dy < PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F * 3.9 {
                    path.set_next_optimized(at, after);
                }
            }
        }
        anchor = path.nodes[at].next_optimized;
    }
    path.is_optimized = true;
    Ok(())
}

/// `Pathfinder::findGroundPath`: a path for a group between two points on the
/// ground, as wide as the diameter where it can be, the goal moved to the
/// nearest cell that wide within eight cells. Only the blocks the hierarchical
/// path crosses (and those within three cells) are searched, if there is one.
pub fn find_ground_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    raw_to: [f32; 3],
    diameter: i32,
    crusher: bool,
) -> io::Result<Option<Path>> {
    let cells = list.pathfinder.cells.len();
    list.pathfinder.movement_memo.clear.begin(cells);
    let path = find_ground_path_unmemoized(list, ctx, from, raw_to, diameter, crusher);
    list.pathfinder.movement_memo.clear.stamp = 0;
    path
}

/// [`find_ground_path`], with its widths kept in the [`ClearMemo`].
fn find_ground_path_unmemoized(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    raw_to: [f32; 3],
    diameter: i32,
    crusher: bool,
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    let ground = surface!("GROUND");
    list.pathfinder.set_all_passable(false);
    if find_hierarchical_path(list, ctx, true, ground, from, raw_to, false, false)?.is_none() {
        list.pathfinder.set_all_passable(true);
    }
    if raw_to[0] == 0.0 && raw_to[1] == 0.0 {
        return Ok(None);
    }
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let (clip_from, to) = clip(list, from, raw_to);
    list.pathfinder.is_tunneling = false;
    let destination_layer = layer_for_destination(list, ctx, to)?;
    let (mut cell, _) = world_to_cell(list, to);
    let wide = |list: &ObjectList, c: [i32; 2]| {
        clear_cell_for_diameter(list, ctx, crusher, c[0], c[1], destination_layer, diameter)
    };
    if wide(list, cell) != diameter {
        const MAX_OFFSET: i32 = 8;
        let mut found = false;
        let mut offset = 1;
        'search: while offset < MAX_OFFSET {
            let saved = cell;
            let o = offset;
            for step in [
                [o, 0],
                [0, o],
                [-o, 0],
                [-o, 0],
                [0, -o],
                [0, -o],
                [o, 0],
                [o, 0],
            ] {
                cell[0] += step[0];
                cell[1] += step[1];
                if wide(list, cell) == diameter {
                    found = true;
                    break 'search;
                }
            }
            offset += 1;
            cell = saved;
        }
        if !found {
            return Ok(None);
        }
    }
    let from_layer = layer_for_destination(list, ctx, from)?;
    let (start, _) = world_to_cell(list, clip_from);
    let pf = &mut list.pathfinder;
    let Some(goal) = pf.on(destination_layer, cell[0], cell[1]) else {
        return Ok(None);
    };
    if !pf.allocate(goal) {
        return Ok(None);
    }
    let Some(parent) = pf.on(from_layer, start[0], start[1]) else {
        if pf.failover.use_fixed {
            pf.release(goal);
        }
        return Ok(None);
    };
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(None);
    }
    let zone1 = pf.zones.effective_zone(ground, false, pf.c(parent).zone);
    let zone2 = pf.zones.effective_zone(ground, false, pf.c(goal).zone);
    if zone1 != zone2 {
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    pf.start_pathfind(parent, Some(goal));
    pf.open_with(parent);
    pf.closed_list = None;
    // The original declares this outside its loop and does not set it for
    // the goal cell, which takes the last cost worked out.
    let mut new_cost_so_far = 0u32;
    const ADJACENT: [usize; 5] = [0, 1, 2, 3, 0];
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        if parent == goal {
            list.pathfinder.is_tunneling = false;
            let mut path = Path::default();
            prepend_cells(list, ctx, &mut path, from, goal, false)?;
            optimize_ground_path(list, ctx, crusher, &mut path, diameter)?;
            list.pathfinder.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        let layer = list.pathfinder.layer_of(parent);
        let (start, end) = (list.pathfinder.xy(parent), list.pathfinder.xy(goal));
        // `iterateCellsAlongLine` with `groundCellsCallback`: each place is
        // examined as the walk reaches it, and the walk ends at the first
        // that stops it. A place depends only on the map's extent, so the
        // examinations cannot change the walk.
        let mut line = LineWalk::new(start, end);
        while let Some((prev, cell)) = line.next(&list.pathfinder, LAYER_GROUND) {
            if examine_ground_cell_on_line(list, ctx, layer, prev, cell, crusher, diameter, goal)
                != 0
            {
                break;
            }
        }
        let mut neighbor_flags = [false; 8];
        for (i, delta) in DELTA.iter().enumerate() {
            let coord = [start[0] + delta[0], start[1] + delta[1]];
            let Some(new) = list.pathfinder.on(layer, coord[0], coord[1]) else {
                continue;
            };
            let pf = &list.pathfinder;
            if pf.layer_of(new) == LAYER_GROUND
                && !pf.is_passable(coord[0], coord[1])
                && ![[3, 3], [-3, 3], [3, -3], [-3, -3]]
                    .iter()
                    .any(|d: &[i32; 2]| pf.is_passable(coord[0] + d[0], coord[1] + d[1]))
            {
                continue;
            }
            let on_list = pf.on_list(new);
            if new != goal {
                if i >= 4 && !neighbor_flags[ADJACENT[i - 4]] && !neighbor_flags[ADJACENT[i - 3]] {
                    continue;
                }
                // The width is the neighbour's own layer's: a step off a
                // bridge's layer onto the ground reads the ground's cells.
                let new_layer = list.pathfinder.layer_of(new);
                let clear = clear_cell_for_diameter(
                    list, ctx, crusher, coord[0], coord[1], new_layer, diameter,
                );
                let pf = &mut list.pathfinder;
                if pf.c(new).kind != CellType::Clear || pf.c(new).pinched {
                    continue;
                }
                neighbor_flags[i] = true;
                if !pf.allocate(new) {
                    continue;
                }
                new_cost_so_far = pf.cost_so_far(new, parent);
                if clear < diameter {
                    let penalty = 0.6 * ((diameter - clear) as u32 * COST_ORTHOGONAL) as f32;
                    new_cost_so_far = (new_cost_so_far as f32 + penalty) as u32;
                }
                pf.set_blocked_by_ally(new, false);
            }
            let pf = &mut list.pathfinder;
            let remaining = pf.cost_to_goal(new, goal);
            if on_list && u32::from(pf.info(new).cost_so_far) <= new_cost_so_far {
                continue;
            }
            pf.info_mut(new).cost_so_far = new_cost_so_far as u16;
            pf.set_parent(new, parent);
            pf.info_mut(new).total_cost = (new_cost_so_far + remaining) as u16;
            if pf.info(new).closed {
                pf.remove_from_closed_list(new);
            }
            if pf.info(new).open {
                pf.remove_from_open_list(new);
            }
            pf.put_on_sorted_open_list(new);
        }
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.end_search(last_parent, goal);
    Ok(None)
}

/// `Path::optimize`: from each anchor, the farthest node (before the
/// last, not past one that cannot be optimized, nor more than three steps
/// past a change of layer, the first change setting the layer the lines
/// are looked at on, though not from the first anchor) back toward it
/// that it can reach in a passable line, or over a cliff that is not
/// pinched, or by a straight run of steps along an axis or
/// diagonal, becomes its next optimized node; otherwise the next node
/// does.
fn optimize(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    path: &mut Path,
    blocked: bool,
) -> io::Result<()> {
    let mut anchor = path.first().expect("a node");
    let last = path.last().expect("a node");
    let pos = |path: &Path, n: usize| path.nodes[n].position;
    const ALLOWED_STEPS: i32 = 3;
    let first_layer = path.nodes[anchor].layer;
    let mut first_node = true;
    while anchor != last {
        let mut optimized_segment = false;
        let mut layer = path.nodes[anchor].layer;
        let mut cur_layer = layer;
        let mut count = 0;
        let mut node = path.nodes[anchor].next.expect("a next node");
        while let Some(next) = path.nodes[node].next {
            count += 1;
            if cur_layer == LAYER_GROUND {
                if path.nodes[node].layer != cur_layer {
                    layer = path.nodes[node].layer;
                    if count > ALLOWED_STEPS {
                        break;
                    }
                }
            } else if path.nodes[next].layer != cur_layer && count > ALLOWED_STEPS {
                break;
            }
            cur_layer = path.nodes[node].layer;
            if !path.nodes[node].can_optimize {
                break;
            }
            node = next;
        }
        if first_node {
            layer = first_layer;
            first_node = false;
        }
        while node != anchor {
            let (a, n) = (pos(path, anchor), pos(path, node));
            let mut passable =
                is_line_passable(list, ctx, object, surfaces, layer, a, n, blocked, false)?;
            let (cell, overflow) = world_to_cell(list, n);
            if !overflow {
                let c = list
                    .pathfinder
                    .cell_on(layer, cell[0], cell[1])
                    .expect("a cell");
                if c.kind == CellType::Cliff && !c.pinched {
                    passable = true;
                }
            }
            if !passable {
                let dx = (n[0] - a[0]) as i32;
                let dy = (n[1] - a[1]) as i32;
                if dx.abs() == PATHFIND_CELL_SIZE_F as i32
                    && dy.abs() == PATHFIND_CELL_SIZE_F as i32
                {
                    passable = true;
                }
                if straight_run(path, anchor, node) {
                    passable = true;
                }
            }
            if passable {
                path.set_next_optimized(anchor, Some(node));
                anchor = node;
                optimized_segment = true;
                break;
            }
            node = path.nodes[node].prev.expect("a previous node");
        }
        if !optimized_segment {
            let next = path.nodes[anchor].next;
            path.set_next_optimized(anchor, next);
            anchor = next.expect("a next node");
        }
    }
    path.is_optimized = true;
    Ok(())
}

/// `Pathfinder::tightenPath`: the last cell a move might stop at along the
/// line from a destination to where it wants to be, if any. The callback's
/// starting position is uninitialized in the original until a cell is found
/// (near zero; the community build zeroes it) and the last one found after.
pub(crate) fn tighten_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    from: &mut [f32; 3],
    to: [f32; 3],
) -> io::Result<()> {
    let (radius, center) = radius_and_center(&list.objects[object].geometry);
    let layer = layer_for_destination(list, ctx, *from)?;
    let (start, _) = world_to_cell(list, *from);
    let (end, _) = world_to_cell(list, to);
    let pathfinder = &list.pathfinder;
    let mut found = None;
    iterate_cells_along_line(pathfinder, start, end, |_, cell| {
        let at = pathfinder
            .on(layer, cell[0], cell[1])
            .expect("a cell on the line");
        if pathfinder.layer_of(at) != layer {
            return Ok(0);
        }
        // `tightenPathCallback` starts from the last destination it found
        // (zero before the first), which the reachability test reads.
        let mut pos = found.unwrap_or([0.0; 3]);
        if check_for_adjust(
            list, ctx, object, true, cell, layer, radius, center, &mut pos,
        )? {
            found = Some(pos);
        }
        Ok(0)
    })?;
    if let Some(pos) = found {
        *from = pos;
    }
    Ok(())
}

/// `Pathfinder::checkPathCost`: the cost in the units of a distance of the
/// way between two points, searching no more than 500 cells beyond the first.
pub(crate) fn check_path_cost(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    from: [f32; 3],
    to: [f32; 3],
) -> io::Result<i32> {
    const MAX_COST: i32 = 0x7fff_0000;
    const MAX_CELL_COUNT: i32 = 500;
    let surfaces = list.objects[object]
        .modules
        .iter()
        .rev()
        .find_map(|m| match &m.state {
            ModuleState::Ai(ai) => Some(ai.locomotor_set.valid_surfaces),
            _ => None,
        })
        .unwrap_or(0);
    let crusher = ctx.things.templates[list.objects[object].template].crusher_level > 0;
    let goal_layer = layer_for_destination(list, ctx, to)?;
    let from_layer = layer_for_destination(list, ctx, from)?;
    let (goal_at, _) = world_to_cell(list, to);
    let (start, _) = world_to_cell(list, from);
    let pf = &mut list.pathfinder;
    let Some(goal) = pf.on(goal_layer, goal_at[0], goal_at[1]) else {
        return Ok(MAX_COST);
    };
    let Some(mut parent) = pf.on(from_layer, start[0], start[1]) else {
        return Ok(MAX_COST);
    };
    if !pf.allocate(goal) {
        return Ok(MAX_COST);
    }
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(MAX_COST);
    }
    if !valid_movement_cell(
        pf.c(parent),
        pf.ignore_obstacle,
        crusher,
        surfaces,
        pf.failover.use_fixed,
    ) {
        pf.release(parent);
        if parent != goal {
            pf.release(goal);
        }
        return Ok(MAX_COST);
    }
    pf.start_pathfind(parent, Some(goal));
    pf.open_with(parent);
    pf.closed_list = None;
    let mut cell_count = 0;
    while let Some(head) = pf.pop_open() {
        parent = head;
        // Retail closes the cell before asking whether it is the goal;
        // the crash-fixed pathfinding after.
        let fixed = pf.failover.use_fixed;
        if !fixed {
            pf.put_on_closed_list(parent);
        }
        if parent == goal {
            let cost = pf.info(parent).total_cost as i32;
            pf.is_tunneling = false;
            pf.clean_open_and_closed_lists();
            if fixed {
                pf.release(parent);
            }
            return Ok(cost);
        }
        if fixed {
            pf.put_on_closed_list(parent);
        }
        if cell_count > MAX_CELL_COUNT {
            continue;
        }
        check_change_layers(pf, parent);
        let [px, py] = pf.xy(parent);
        let parent_layer = pf.layer_of(parent);
        let mut neighbor_flags = [false; 8];
        const ADJACENT: [usize; 5] = [0, 1, 2, 3, 0];
        for (i, delta) in DELTA.iter().enumerate() {
            let Some(new_cell) = pf.on(parent_layer, px + delta[0], py + delta[1]) else {
                continue;
            };
            let on_list = pf.c(new_cell).info.is_some() && pf.on_list(new_cell);
            if i >= 4 && !neighbor_flags[ADJACENT[i - 4]] && !neighbor_flags[ADJACENT[i - 3]] {
                continue;
            }
            if !valid_movement_cell(
                pf.c(new_cell),
                pf.ignore_obstacle,
                crusher,
                surfaces,
                pf.failover.use_fixed,
            ) {
                continue;
            }
            neighbor_flags[i] = true;
            if !pf.allocate(new_cell) {
                // Out of cells for pathing. The lists stay as they are:
                // the next search starts its own, and the cells left on
                // these keep their infos, which `releaseInfo` refuses to
                // give back while they are open or closed. The
                // crash-fixed pathfinding lets go of them.
                if pf.failover.use_fixed {
                    pf.clean_open_and_closed_lists();
                    pf.release(parent);
                    pf.release(goal);
                }
                return Ok(cell_count);
            }
            cell_count += 1;
            let cost_so_far = pf.cost_so_far(new_cell, parent);
            pf.set_blocked_by_ally(new_cell, false);
            if on_list && u32::from(pf.info(new_cell).cost_so_far) <= cost_so_far {
                continue;
            }
            pf.set_parent(new_cell, parent);
            let total = cost_so_far + pf.cost_to_goal(new_cell, goal);
            let info = pf.info_mut(new_cell);
            info.cost_so_far = cost_so_far as u16;
            info.total_cost = total as u16;
            if pf.info(new_cell).closed {
                pf.remove_from_closed_list(new_cell);
            }
            if pf.info(new_cell).open {
                pf.remove_from_open_list(new_cell);
            }
            // A head without an info, which a dangling link put on the
            // open list and retail's insertion would crash on, switches to
            // the crash-fixed pathfinding (community
            // `AIPathfind.cpp:4808-4818`).
            let headless = pf.open_list.is_some_and(|h| pf.c(h).info.is_none());
            if !pf.failover.use_fixed && headless {
                pf.switch_to_fixed();
                return Ok(MAX_COST);
            }
            pf.put_on_sorted_open_list(new_cell);
        }
    }
    pf.is_tunneling = false;
    if !pf.failover.use_fixed {
        if pf.c(goal).info.is_some() && !pf.info(goal).closed && !pf.info(goal).open {
            pf.release(goal);
        }
        pf.clean_open_and_closed_lists();
    } else {
        pf.clean_open_and_closed_lists();
        pf.release(parent);
        pf.release(goal);
    }
    Ok(MAX_COST)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::attack::is_attack_view_blocked_at;
    use crate::body::BodyGlobals;
    use crate::frame::update_objects;
    use crate::minefield::MinefieldGlobals;
    use crate::object::{new_object, set_layer, set_position};
    use crate::pathfind::{add_object_to_pathfind_map, new_map as build_map};
    use crate::player::{NewGameContext, PlayerList};
    use crate::team::TeamFactory;
    use crate::terrain::{Bridge, BridgeInfo, Terrain};
    use iron_dunes_core::dict::{Dict, DictValue};
    use iron_dunes_core::random::Random;
    use iron_dunes_data::GameData;
    use iron_dunes_formats::ini::LoadType;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::sides::{SidesInfo, SidesList};

    /// A flat height map whose largest boundary gives the pathfinder the
    /// cells `0..=19` by `0..=11`.
    const MAP_WIDTH: i32 = 21;
    const MAP_HEIGHT: i32 = 13;

    const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Attacker
  KindOf = ATTACK_NEEDS_LINE_OF_SIGHT IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object Victim
  KindOf = INFANTRY
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object Block
  KindOf = STRUCTURE IMMOBILE
  Geometry = BOX
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 10
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Walker
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object GlassBlock
  KindOf = STRUCTURE IMMOBILE CAN_SEE_THROUGH_STRUCTURE
  Geometry = BOX
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 10
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
";

    fn cell_center([x, y]: [i32; 2]) -> [f32; 3] {
        [
            x as f32 * PATHFIND_CELL_SIZE_F + PATHFIND_CELL_SIZE_F / 2.0,
            y as f32 * PATHFIND_CELL_SIZE_F + PATHFIND_CELL_SIZE_F / 2.0,
            0.0,
        ]
    }

    fn flat_map() -> WorldHeightMap {
        WorldHeightMap {
            width: MAP_WIDTH,
            height: MAP_HEIGHT,
            data: vec![0; (MAP_WIDTH * MAP_HEIGHT) as usize],
            boundaries: vec![(MAP_WIDTH - 1, MAP_HEIGHT - 1)],
            ..WorldHeightMap::default()
        }
    }

    /// A game whose terrain is flat, with the objects the tests use, and
    /// an empty pathfinder map for the test to lay out.
    fn with_game<F>(f: F)
    where
        F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
    {
        let mut data = GameData::default();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human) in [("", false), ("Human", true)] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"playerName", DictValue::AsciiString(name.into()));
            set(b"playerIsHuman", DictValue::Bool(human));
            set(
                b"playerFaction",
                DictValue::AsciiString("FactionAmerica".into()),
            );
            sides.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut game = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut game).unwrap();
        let height_map = flat_map();
        let terrain = Terrain::new(&height_map, &[], false);
        let mut list = ObjectList::default();
        list.partition.init(&data.global_data, Some(&terrain));
        let mut random = Random::new(1);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 1000,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: data.active_ai_data(),
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: Some(&terrain),
            art: None,
        };
        f(&mut list, &mut ctx);
    }

    fn spawn(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        name: &[u8],
        at: [f32; 3],
    ) -> usize {
        let template = ctx.things.find_index(name).expect("a test template");
        let object = new_object(list, ctx, template, None, 0).unwrap();
        set_position(list, ctx, object, at).unwrap();
        object
    }

    fn spawn_cell(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        name: &[u8],
        cell: [i32; 2],
        z: f32,
    ) -> usize {
        let [x, y, _] = cell_center(cell);
        spawn(list, ctx, name, [x, y, z])
    }

    /// A real structure whose footprint marks just its own cell.
    fn obstacle(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        name: &[u8],
        cell: [i32; 2],
    ) -> usize {
        let object = spawn_cell(list, ctx, name, cell, 0.0);
        add_object_to_pathfind_map(list, ctx, object);
        object
    }

    /// A bridge layer from `from_x` to `to_x` across the whole map at a
    /// height of 20, made as the terrain logic makes one, then classified
    /// with the rest of the map.
    fn add_bridge(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        from_x: f32,
        to_x: f32,
    ) -> u8 {
        let far_y = (MAP_HEIGHT - 2) as f32 * PATHFIND_CELL_SIZE_F;
        let info = BridgeInfo {
            from: [from_x, far_y / 2.0, 20.0],
            to: [to_x, far_y / 2.0, 20.0],
            bridge_width: far_y,
            from_left: [from_x, 0.0, 20.0],
            from_right: [from_x, far_y, 20.0],
            to_left: [to_x, 0.0, 20.0],
            to_right: [to_x, far_y, 20.0],
        };
        let mut bridge = Bridge::new(b"TestBridge".to_vec(), info);
        let layer = list.pathfinder.add_bridge(list.bridges.len());
        assert_ne!(layer, LAYER_GROUND, "an unused bridge layer");
        bridge.layer = layer;
        list.bridges.push(bridge);
        build_map(list, ctx);
        layer
    }

    /// `Pathfinder::isAttackViewBlockedByObstacle` through the AI entry
    /// point: the attacker needs the sight and is immobile, so the terrain
    /// line is skipped and only the obstacles decide.
    fn blocked(
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        attacker: usize,
        victim: usize,
    ) -> bool {
        is_attack_view_blocked_at(
            list,
            ctx,
            attacker,
            list.objects[attacker].position,
            victim,
            list.objects[victim].position,
        )
        .expect("line of sight")
    }

    /// Retail keeps a search's costs in `UnsignedShort`s: a step past
    /// 65535 wraps, and the cheap-looking cell goes to the open list's
    /// head ahead of every honest cost (replay 12-11-35 frame 4665).
    #[test]
    fn search_costs_wrap_at_sixteen_bits() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let object = spawn_cell(list, ctx, b"Victim", [2, 5], 0.0);
            let pf = &mut list.pathfinder;
            pf.set_all_passable(true);
            let (from, to) = (pf.index(2, 5).unwrap(), pf.index(3, 5).unwrap());
            let (goal, other) = (pf.index(10, 5).unwrap(), pf.index(15, 5).unwrap());
            for cell in [from, goal, other] {
                assert!(pf.allocate(cell));
            }
            pf.info_mut(from).cost_so_far = 65_530;
            pf.info_mut(other).total_cost = 100;
            pf.put_on_sorted_open_list(other);
            let s = Searcher {
                object,
                ignore: INVALID_ID,
                surfaces: surface!("GROUND"),
                crusher: false,
                is_human: false,
                radius: 0,
                center: true,
                infantry: is_infantry(list, ctx, object),
            };
            let ret = examine_cell_on_line(
                list,
                ctx,
                &s,
                LAYER_GROUND,
                Some([2, 5]),
                [3, 5],
                [10, 5],
                None,
            );
            assert_eq!(ret, 0);
            let pf = &list.pathfinder;
            // 65530 + 5 for the half step, then 70 to the goal.
            assert_eq!(pf.info(to).cost_so_far, 65_535);
            assert_eq!(pf.info(to).total_cost, (65_535u32 + 70) as u16);
            assert_eq!(pf.open_list, Some(to));
        });
    }

    /// A line walk's step from one ground cell to the next, as
    /// `examine_neighboring_cells` makes it.
    fn line_step(
        list: &mut ObjectList,
        ctx: &NewObjectContext<'_>,
        s: &Searcher,
        cells: [usize; 2],
        places: [[i32; 2]; 2],
    ) -> i32 {
        let known = Some((Some(cells[0]), cells[1]));
        examine_cell_on_line(
            list,
            ctx,
            s,
            LAYER_GROUND,
            Some(places[0]),
            places[1],
            [10, 5],
            known,
        )
    }

    /// A search remembers each ground cell's line verdict: a cell already
    /// on the open list at no more than the step's cost only loses its
    /// blocked-by-ally mark. The verdict holds only while the blocks'
    /// passable marks stay as they were: a block marked impassable stops
    /// the next walk at its cell.
    #[test]
    fn a_line_verdict_lasts_while_the_blocks_stay_passable() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let object = spawn_cell(list, ctx, b"Victim", [2, 5], 0.0);
            let pf = &mut list.pathfinder;
            pf.set_all_passable(true);
            let (from, to) = (pf.index(2, 5).unwrap(), pf.index(3, 5).unwrap());
            assert!(pf.allocate(from));
            pf.open_with(from);
            let s = Searcher {
                object,
                ignore: INVALID_ID,
                surfaces: surface!("GROUND"),
                crusher: false,
                is_human: false,
                radius: 0,
                center: true,
                infantry: is_infantry(list, ctx, object),
            };
            let step = [[2, 5], [3, 5]];
            assert_eq!(line_step(list, ctx, &s, [from, to], step), 0);
            let pf = &mut list.pathfinder;
            assert_eq!(pf.cells[to].movement.line, LINE_PASS);
            assert!(pf.info(to).open);
            pf.set_blocked_by_ally(to, true);
            assert_eq!(line_step(list, ctx, &s, [from, to], step), 0);
            assert!(!list.pathfinder.is_blocked_by_ally(to));
            list.pathfinder.set_passable(3, 5, false);
            assert_eq!(line_step(list, ctx, &s, [from, to], step), 1);
        });
    }

    #[test]
    fn a_ground_view_keeps_its_ignore_rules() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let attacker = spawn_cell(list, ctx, b"Attacker", [1, 5], 0.0);
            let victim = spawn_cell(list, ctx, b"Victim", [15, 5], 0.0);
            update_objects(list, ctx).unwrap();
            assert!(!blocked(list, ctx, attacker, victim));

            // Transparent obstacles are seen through.
            obstacle(list, ctx, b"GlassBlock", [8, 5]);
            assert!(!blocked(list, ctx, attacker, victim));

            // So is the object holding the victim's cell.
            obstacle(list, ctx, b"Block", [15, 5]);
            assert!(!blocked(list, ctx, attacker, victim));

            // Any other obstacle still blocks.
            obstacle(list, ctx, b"Block", [9, 5]);
            assert!(blocked(list, ctx, attacker, victim));
        });
    }

    /// `groundCellsCallback` measures a cell's width on the cell's own
    /// layer: a line walked on a bridge's layer that steps off the deck
    /// reads the ground, where a narrow cell stops the line (Kana, frame
    /// 6877).
    #[test]
    fn a_ground_line_off_a_bridge_measures_the_grounds_width() {
        with_game(|list, ctx| {
            // The deck covers cells 0 to 5; the ground under its end is
            // water, which the deck spans.
            let deck = add_bridge(list, ctx, 2.0, 54.0);
            let pf = &mut list.pathfinder;
            let under = pf.index(5, 5).unwrap();
            pf.c_mut(under).kind = CellType::Water;
            pf.set_all_passable(true);
            let (from, goal) = (pf.on(deck, 5, 5).unwrap(), pf.index(15, 5).unwrap());
            assert_ne!(pf.layer_of(from), LAYER_GROUND);
            assert!(pf.allocate(from));
            assert!(pf.allocate(goal));
            let to = pf.on(deck, 6, 5).expect("the ground past the deck");
            assert_eq!(pf.layer_of(to), LAYER_GROUND);
            // Measured on the deck the water is spanned; on the ground it
            // narrows the cell.
            assert_eq!(clear_cell_for_diameter(list, ctx, false, 6, 5, deck, 2), 2);
            assert!(clear_cell_for_diameter(list, ctx, false, 6, 5, LAYER_GROUND, 2) < 2);
            let ret =
                examine_ground_cell_on_line(list, ctx, deck, Some([5, 5]), [6, 5], false, 2, goal);
            assert_eq!(ret, 1, "the narrow ground cell stops the line");
        });
    }

    /// `chooseBestLocomotorForPosition` reads `getCell(layer, x, y)`: a unit
    /// on a bridge sees the deck's clear cell, not the cliff or impassable
    /// ground beneath it. Retail crafted d6 frame 13979: a saboteur
    /// crossing a bridge keeps its legs where the ground cell below is a
    /// cliff; the port switched it to its climbing locomotor.
    #[test]
    fn the_locomotor_surfaces_on_a_bridge_are_the_decks() {
        with_game(|list, ctx| {
            let deck = add_bridge(list, ctx, 2.0, 54.0);
            let pf = &mut list.pathfinder;
            let under = pf.index(3, 5).unwrap();
            pf.c_mut(under).kind = CellType::Cliff;
            let (x, y) = (35.0, 55.0);
            let ground = surface!("GROUND");
            let deck_surfaces = pf.valid_surfaces_at(deck, x, y).unwrap();
            assert_ne!(deck_surfaces & ground, 0, "the deck is clear");
            let below = pf.valid_surfaces_at(LAYER_GROUND, x, y).unwrap();
            assert_eq!(below & ground, 0, "the ground beneath is a cliff");
        });
    }

    /// `Pathfinder::adjustDestination` with a group's destination: when no
    /// cell is cheap enough to reach from the group's destination, retail
    /// adjusts again as for a lone unit ("Didn't work, so just do simple
    /// adjust"), so the destination still snaps to a claimable cell
    /// (replay 00-03-45 frame 5697).
    #[test]
    fn a_failed_group_adjust_falls_back_to_a_simple_one() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            // The group's destination is walled in, so no path from it
            // reaches any cell outside.
            for x in 14..=16 {
                for y in 4..=6 {
                    if [x, y] != [15, 5] {
                        obstacle(list, ctx, b"Block", [x, y]);
                    }
                }
            }
            let walker = spawn_cell(list, ctx, b"Walker", [3, 5], 0.0);
            let group_dest = cell_center([15, 5]);
            let mut dest = [83.0, 52.0, 0.0];
            let adjusted = super::super::destination::adjust_destination_for_group(
                list, ctx, walker, &mut dest, group_dest,
            )
            .unwrap();
            assert!(adjusted, "the simple adjust finds the destination's cell");
            assert_eq!(dest, cell_center([8, 5]));
        });
    }

    /// `Pathfinder::checkPathCost` that runs out of cell infos returns at
    /// once, leaving its open and closed lists as they are: their cells
    /// keep their infos, which `releaseInfo` refuses to give back while
    /// they are on a list, so the pool stays short (ShockWave crafted b7
    /// frame 19856, where a unit's old goal cells, left on such lists, were
    /// not freed when it took a new goal).
    #[test]
    fn a_path_cost_out_of_cell_infos_leaves_its_lists() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let walker = spawn_cell(list, ctx, b"Walker", [3, 5], 0.0);
            // Room for the goal, the start and one neighbour.
            list.pathfinder.infos_in_use = super::super::CELL_INFOS_TO_ALLOCATE - 3;
            let cost =
                check_path_cost(list, ctx, walker, cell_center([3, 5]), cell_center([15, 5]))
                    .unwrap();
            assert!(
                cost < 0x7fff_0000,
                "the cells counted before the pool ran out"
            );
            let pf = &mut list.pathfinder;
            let full = super::super::CELL_INFOS_TO_ALLOCATE;
            assert_eq!(pf.infos_in_use, full);
            let (open, closed) = (pf.open_list, pf.closed_list);
            assert!(open.is_some() && closed.is_some(), "both lists left");
            for (head, on_open) in [(open, true), (closed, false)] {
                let mut at = head;
                while let Some(cell) = at {
                    pf.release(cell);
                    let info = pf.c(cell).info.expect("a listed cell keeps its info");
                    assert_eq!((info.open, info.closed), (on_open, !on_open));
                    at = info.next_open.get().and_then(|s| pf.slot_cell(s));
                }
            }
            assert_eq!(pf.infos_in_use, full, "no listed info is given back");
        });
    }

    /// patchPath out of cell infos for its candidate goal returns with its
    /// start cell left on the open list, info and all
    /// (`AIPathfind.cpp:10483-10485`); the port used to clean the lists.
    #[test]
    fn a_patch_out_of_cell_infos_leaves_its_start_on_the_open_list() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let walker = spawn_cell(list, ctx, b"Walker", [3, 5], 0.0);
            let mut original = Path::default();
            for cell in [[9, 5], [6, 5], [3, 5]] {
                original.prepend_node(cell_center(cell), LAYER_GROUND);
            }
            let full = super::super::CELL_INFOS_TO_ALLOCATE;
            let start = list.pathfinder.on(LAYER_GROUND, 3, 5).unwrap();
            // Room for the start cell's info only, so the candidate goal's fails.
            let start_has_info = list.pathfinder.c(start).info.is_some();
            list.pathfinder.infos_in_use = full - usize::from(!start_has_info);
            let patched = patch_path(
                list,
                ctx,
                walker,
                surface!("GROUND"),
                false,
                &original,
                false,
            )
            .unwrap();
            assert!(patched.is_none());
            let pf = &mut list.pathfinder;
            assert_eq!(pf.infos_in_use, full);
            assert_eq!(pf.open_list, Some(start), "the start cell stays open");
            pf.release(start);
            let info = pf.c(start).info.expect("an open cell keeps its info");
            assert!(info.open);
            assert_eq!(pf.infos_in_use, full, "the open start's info is kept");
        });
    }

    /// A search out of cell infos leaves its lists' cells flagged and
    /// linked. When a later search takes such a cell off its open list,
    /// `removeFromOpenList` makes the old cell's neighbour the list's head
    /// (`AIPathfind.cpp:1564-1580`), and `putOnSortedOpenList` walks that
    /// list from then on (`AIPathfind.cpp:1511-1559`). The port's cost
    /// runs still described the new search's cells and put cells after
    /// them instead.
    #[test]
    fn an_open_list_joined_to_a_stale_list_is_walked() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let pf = &mut list.pathfinder;
            let cell = |pf: &Pathfinder, x| pf.on(LAYER_GROUND, x, 5).unwrap();
            let [old1, old2, new1, new2, new3] = [1, 2, 3, 4, 5].map(|x| cell(pf, x));
            let cost = |pf: &mut Pathfinder, at, total| {
                assert!(pf.allocate(at));
                pf.info_mut(at).total_cost = total;
            };
            // A search abandoned with old1 (30) then old2 (40) still open.
            cost(pf, old1, 30);
            pf.open_with(old1);
            pf.info_mut(old1).open = true;
            cost(pf, old2, 40);
            pf.put_on_sorted_open_list(old2);
            pf.open_list = None;
            // The next search: new1 (10) and new2 (20).
            cost(pf, new1, 10);
            pf.open_with(new1);
            pf.info_mut(new1).open = true;
            cost(pf, new2, 20);
            pf.put_on_sorted_open_list(new2);
            // old1 is reached again: off the list, which is now old2's.
            pf.remove_from_open_list(old1);
            assert_eq!(pf.open_list, Some(old2));
            pf.info_mut(old1).total_cost = 30;
            pf.put_on_sorted_open_list(old1);
            cost(pf, new3, 35);
            pf.put_on_sorted_open_list(new3);
            let mut order = Vec::new();
            let mut at = pf.open_list;
            while let Some(c) = at {
                order.push(c);
                at = pf.next_open(c);
            }
            assert_eq!(order, [old1, new3, old2]);
        });
    }

    /// The infos are a pool (`AIPathfind.cpp:1105-1197`): a released one
    /// heads the free list and is the next taken, and the list links are
    /// pointers to infos. A search out of infos leaves old1 linked to
    /// old2; once old2's info goes back and a new cell takes it, taking
    /// old1 off the open list (`AIPathfind.cpp:1564-1580`) writes into
    /// the new cell's info and makes that cell the list's head. The port
    /// linked cells, found old2 without an info and panicked (b7 at frame
    /// 23070).
    #[test]
    fn a_stale_open_link_reaches_the_info_that_reused_its_slot() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let pf = &mut list.pathfinder;
            let cell = |pf: &Pathfinder, x| pf.on(LAYER_GROUND, x, 5).unwrap();
            let [old1, old2, new1, other] = [1, 2, 3, 4].map(|x| cell(pf, x));
            for at in [old1, old2] {
                assert!(pf.allocate(at));
                pf.info_mut(at).total_cost = 30;
            }
            pf.open_with(old1);
            pf.info_mut(old1).open = true;
            pf.put_on_sorted_open_list(old2);
            pf.open_list = None;
            // old2 leaves the abandoned list and gives its info back.
            let slot = pf.info(old2).slot;
            let info = pf.info_mut(old2);
            (info.prev_open, info.open) = (Link::NONE, false);
            pf.release(old2);
            assert!(pf.c(old2).info.is_none());
            // new1 takes the same info.
            assert!(pf.allocate(new1));
            assert_eq!(
                pf.info(new1).slot,
                slot,
                "the last given back is taken first"
            );
            assert!(pf.allocate(other));
            let other_link = pf.link(other);
            pf.info_mut(new1).prev_open = other_link;
            pf.remove_from_open_list(old1);
            assert_eq!(pf.open_list, Some(new1));
            assert_eq!(pf.info(new1).prev_open, Link::NONE);
            assert!(pf.open_runs.stale());
        });
    }

    /// A closed list that reaches a cell whose info went back to the pool,
    /// where retail dereferences null, switches to the crash-fixed
    /// pathfinding (community `PathfindCell.cpp:720-735`): the lists are
    /// let go, every cell gives back what it can, and an obstacle that got
    /// no info is cleared (`AIPathfind.cpp:116-145`). The port panicked
    /// reading the cell's info (b7 at frame 29974).
    #[test]
    fn a_closed_list_reaching_a_cell_without_an_info_switches_to_the_fixed_pathfinding() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let pf = &mut list.pathfinder;
            let cell = |pf: &Pathfinder, x| pf.on(LAYER_GROUND, x, 5).unwrap();
            let [a, b, orphan] = [1, 2, 6].map(|x| cell(pf, x));
            for at in [a, b] {
                assert!(pf.allocate(at));
            }
            pf.put_on_closed_list(b);
            pf.put_on_closed_list(a);
            assert_eq!(pf.next_open(a), Some(b));
            // b leaves without its neighbour knowing, and gives back its info.
            let info = pf.info_mut(b);
            (info.prev_open, info.next_open, info.closed) = (Link::NONE, Link::NONE, false);
            pf.release(b);
            assert!(pf.c(b).info.is_none());
            // An obstacle that found no info left.
            let [ox, oy] = pf.xy(orphan);
            let o = pf.get(ox, oy);
            o.kind = CellType::Obstacle;
            o.own.set_obstacle(7, false, false);
            pf.clean_open_and_closed_lists();
            assert!(pf.failover.use_fixed);
            assert!(!pf.failover.force_clean);
            assert!(pf.failover.announce);
            assert_eq!((pf.open_list, pf.closed_list), (None, None));
            assert!(pf.c(a).info.is_none(), "the cleanup gives back a's info");
            assert_eq!(pf.c(orphan).kind, CellType::Clear);
            assert_eq!(pf.c(orphan).own.obstacle(), INVALID_ID);
            // The crash-fixed pathfinding starts a search off its list.
            assert!(pf.allocate(a));
            pf.start_pathfind(a, None);
            assert!(!pf.info(a).open);
            pf.open_with(a);
            assert!(pf.info(a).open);
            assert_eq!(pf.open_list, Some(a));
        });
    }

    #[test]
    fn a_bridge_attacker_sees_past_three_cells() {
        with_game(|list, ctx| {
            let deck = add_bridge(list, ctx, 2.0, 4.0);
            let attacker = spawn(list, ctx, b"Attacker", [3.0, 55.0, 20.0]);
            set_layer(list, ctx, attacker, deck).unwrap();
            let victim = spawn_cell(list, ctx, b"Victim", [5, 5], 0.0);
            update_objects(list, ctx).unwrap();
            assert_eq!(
                list.pathfinder.cell_on(deck, 0, 5).unwrap().kind,
                CellType::Clear
            );
            assert!(!blocked(list, ctx, attacker, victim));

            // The deck covers the attacker's cell only; the second, third
            // and fourth callbacks are on the ground.
            obstacle(list, ctx, b"Block", [1, 5]);
            assert_eq!(
                list.pathfinder.cell_on(deck, 1, 5).unwrap().kind,
                CellType::Obstacle
            );
            assert!(!blocked(list, ctx, attacker, victim));

            obstacle(list, ctx, b"Block", [2, 5]);
            assert_eq!(
                list.pathfinder.cell_on(deck, 2, 5).unwrap().kind,
                CellType::Obstacle
            );
            assert!(!blocked(list, ctx, attacker, victim));

            // The fourth callback is checked, so an obstacle there blocks.
            obstacle(list, ctx, b"Block", [3, 5]);
            assert_eq!(
                list.pathfinder.cell_on(deck, 3, 5).unwrap().kind,
                CellType::Obstacle
            );
            assert!(blocked(list, ctx, attacker, victim));
        });
    }

    #[test]
    fn a_ground_attacker_to_a_bridge_victim_walks_the_bridge_layer() {
        with_game(|list, ctx| {
            let deck = add_bridge(list, ctx, 2.0, 35.0);
            let attacker = spawn_cell(list, ctx, b"Attacker", [0, 5], 0.0);
            let victim = spawn_cell(list, ctx, b"Victim", [2, 5], 0.0);
            set_layer(list, ctx, victim, deck).unwrap();
            update_objects(list, ctx).unwrap();
            assert!(!blocked(list, ctx, attacker, victim));

            // The ground holds an obstacle, but the bridge's clear cell
            // covers it: the line is the victim's layer's.
            obstacle(list, ctx, b"Block", [1, 5]);
            assert_eq!(list.pathfinder.cell(1, 5).unwrap().kind, CellType::Obstacle);
            assert_eq!(
                list.pathfinder.cell_on(deck, 1, 5).unwrap().kind,
                CellType::Clear
            );
            assert!(!blocked(list, ctx, attacker, victim));
        });
    }

    #[test]
    fn an_off_map_victim_has_no_cell_to_ignore() {
        with_game(|list, ctx| {
            build_map(list, ctx);
            let attacker = spawn_cell(list, ctx, b"Attacker", [1, 5], 0.0);
            // West of the map, so `worldToCell` clips it to cell (0, 5)
            // and says it overflowed.
            let victim = spawn(list, ctx, b"Victim", [-50.0, 55.0, 0.0]);
            update_objects(list, ctx).unwrap();
            assert!(!blocked(list, ctx, attacker, victim));

            // The clipped cell holds an obstacle, but the original's
            // `getCell(layer, &victimPos)` returned no victim cell, so it
            // ignores nothing and the obstacle blocks.
            obstacle(list, ctx, b"Block", [0, 5]);
            assert!(blocked(list, ctx, attacker, victim));
        });
    }

    #[test]
    fn straight_runs_follow_the_originals_mutable_step_test() {
        // `Path::optimize`'s straight-run test keeps the last checked
        // step's difference in dx/dy for the tests after it
        // (`reference/ea-AIPathfind.cpp:540-585`).
        let mut path = Path::default();
        path.prepend_node([20.0, 0.0, 0.0], LAYER_GROUND);
        path.prepend_node([10.0, 0.0, 0.0], LAYER_GROUND);
        path.prepend_node([0.0, 0.0, 0.0], LAYER_GROUND);
        let first = path.first().expect("a first node");
        let last = path.last().expect("a last node");
        assert!(straight_run(&path, first, last), "a horizontal run");

        let mut diagonal = Path::default();
        diagonal.prepend_node([20.0, 20.0, 0.0], LAYER_GROUND);
        diagonal.prepend_node([10.0, 10.0, 0.0], LAYER_GROUND);
        diagonal.prepend_node([0.0, 0.0, 0.0], LAYER_GROUND);
        let first = diagonal.first().expect("a first node");
        let last = diagonal.last().expect("a last node");
        assert!(straight_run(&diagonal, first, last), "a diagonal run");

        let mut bent = Path::default();
        bent.prepend_node([20.0, 10.0, 0.0], LAYER_GROUND);
        bent.prepend_node([10.0, 10.0, 0.0], LAYER_GROUND);
        bent.prepend_node([0.0, 0.0, 0.0], LAYER_GROUND);
        let first = bent.first().expect("a first node");
        let last = bent.last().expect("a last node");
        assert!(!straight_run(&bent, first, last), "a bent run");
    }
}
