// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The search's cells and their infos: the pool infos are taken from and
//! given back to, the sorted open list and the closed list, and the costs
//! (`costSoFar`, `costToGoal`). Ports the list handling of `PathfindCell`
//! and `Pathfinder` in AIPathfind.cpp.

use super::*;

impl Pathfinder {
    /// A search's cell on a layer but the ground, by what follows the
    /// ground's cells: its layer and its index in that layer's cells.
    pub(super) fn layer_cell(&self, at: usize) -> (usize, usize) {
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
    pub(super) fn layer_of(&self, at: usize) -> u8 {
        if at < self.cells.len() {
            return LAYER_GROUND;
        }
        self.layer_cell(at).0 as u8
    }

    pub(super) fn c(&self, at: usize) -> &PathfindCell {
        if at < self.cells.len() {
            return &self.cells[at];
        }
        let (l, i) = self.layer_cell(at);
        &self.layers[l].cells[i]
    }

    pub(super) fn c_mut(&mut self, at: usize) -> &mut PathfindCell {
        if at < self.cells.len() {
            return &mut self.cells[at];
        }
        let (l, i) = self.layer_cell(at);
        &mut self.layers[l].cells[i]
    }

    /// `Pathfinder::getCell`: the search's handle for the cell at a place
    /// of a layer, which is the ground's where the layer has none.
    pub(super) fn on(&self, layer: u8, x: i32, y: i32) -> Option<usize> {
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
    pub(super) fn xy(&self, at: usize) -> [i32; 2] {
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
    pub(super) fn xy_at(&self, at: usize, known: [i32; 2]) -> [i32; 2] {
        if let Some((alias, xy)) = self.start_alias {
            if alias == at {
                return xy;
            }
        }
        debug_assert_eq!(known, self.xy(at), "a cell's known place");
        known
    }

    /// The index of a cell on the map.
    pub(super) fn index(&self, x: i32, y: i32) -> Option<usize> {
        self.cell(x, y).map(|_| self.at(x, y))
    }

    pub(super) fn info(&self, at: usize) -> &crate::pathfind::CellInfo {
        self.c(at).info.as_ref().expect("a cell's info")
    }

    pub(super) fn info_mut(&mut self, at: usize) -> &mut crate::pathfind::CellInfo {
        self.c_mut(at).info.as_mut().expect("a cell's info")
    }

    /// The slot of a cell's info, as a link to it.
    pub(super) fn link(&self, at: usize) -> Link {
        Link::to(usize::from(self.info(at).slot))
    }

    /// `m_cell` of a slot: the cell that last took it, none once the
    /// open list's walk cut a dangling link to it.
    pub(super) fn slot_cell(&self, slot: usize) -> Option<usize> {
        self.pool.cell[slot].get()
    }

    /// Whether a slot holds the info of a cell this search put on its
    /// open list.
    pub(super) fn slot_listed(&self, slot: usize) -> bool {
        !self.pool.free[slot]
            && self
                .slot_cell(slot)
                .is_some_and(|at| self.open_runs.current(at))
    }

    /// The info in a slot: its cell's, or what it held when released.
    pub(super) fn slot_info_mut(&mut self, slot: usize) -> &mut crate::pathfind::CellInfo {
        if self.pool.free[slot] {
            return &mut self.pool.released[slot];
        }
        let at = self.slot_cell(slot).expect("a held slot's cell");
        let info = self.info_mut(at);
        debug_assert_eq!(usize::from(info.slot), slot, "a slot's cell holds it");
        info
    }

    /// `getNextOpen`: the cell of the info the cell's info links next.
    pub(super) fn next_open(&self, at: usize) -> Option<usize> {
        self.info(at)
            .next_open
            .get()
            .and_then(|s| self.slot_cell(s))
    }

    /// `getParentCell`: the cell of the info the cell's info names its
    /// parent, none when the cell has no info.
    pub(super) fn parent_of(&self, at: usize) -> Option<usize> {
        self.c(at)
            .info
            .and_then(|i| i.path_parent.get())
            .and_then(|s| self.slot_cell(s))
    }

    /// Whether a cell is on the open or closed list.
    pub(super) fn on_list(&self, at: usize) -> bool {
        self.c(at).info.is_some_and(|i| i.open || i.closed)
    }

    pub(super) fn allocate(&mut self, at: usize) -> bool {
        let xy = self.xy(at);
        self.allocate_xy(at, xy)
    }

    /// [`Self::allocate`] of a cell whose [`Self::xy`] is `xy`.
    pub(super) fn allocate_xy(&mut self, at: usize, [x, y]: [i32; 2]) -> bool {
        self.allocate_info_on(self.layer_of(at), x, y)
    }

    pub(super) fn release(&mut self, at: usize) {
        let [x, y] = self.xy(at);
        self.release_info_on(self.layer_of(at), x, y);
    }

    /// `PathfindZoneManager::isPassable`: whether a cell's block is
    /// marked passable.
    pub(super) fn is_passable(&self, x: i32, y: i32) -> bool {
        let zones = &self.zones;
        let [bx, by] = [x / ZONE_BLOCK_SIZE, y / ZONE_BLOCK_SIZE];
        if bx < 0 || bx >= zones.block_extent[0] || by < 0 || by >= zones.block_extent[1] {
            return false;
        }
        !zones.blocks[(bx * zones.block_extent[1] + by) as usize].not_passable
    }

    /// `PathfindZoneManager::setPassable`.
    pub(super) fn set_passable(&mut self, x: i32, y: i32, passable: bool) {
        self.movement_memo.passable_epoch = self.movement_memo.passable_epoch.wrapping_add(1);
        let zones = &mut self.zones;
        let [bx, by] = [x / ZONE_BLOCK_SIZE, y / ZONE_BLOCK_SIZE];
        if bx < 0 || bx >= zones.block_extent[0] || by < 0 || by >= zones.block_extent[1] {
            return;
        }
        zones.blocks[(bx * zones.block_extent[1] + by) as usize].not_passable = !passable;
    }

    /// `clearPassableFlags` and `setAllPassable`.
    pub(super) fn set_all_passable(&mut self, passable: bool) {
        self.movement_memo.passable_epoch = self.movement_memo.passable_epoch.wrapping_add(1);
        for block in &mut self.zones.blocks {
            block.not_passable = !passable;
        }
    }

    /// `PathfindZoneManager::getBlockZone`: a cell's zone within its
    /// block.
    pub(super) fn block_zone(&self, surfaces: u32, crusher: bool, x: i32, y: i32) -> u16 {
        let zones = &self.zones;
        let [bx, by] = [x / ZONE_BLOCK_SIZE, y / ZONE_BLOCK_SIZE];
        if bx < 0 || bx >= zones.block_extent[0] || by < 0 || by >= zones.block_extent[1] {
            return 0;
        }
        let block = &zones.blocks[(bx * zones.block_extent[1] + by) as usize];
        let zone = block.effective_zone(surfaces, crusher, self.cells[self.at(x, y)].zone);
        if zone as usize >= zones.max_zone {
            return crate::pathfind::zone::UNINITIALIZED_ZONE;
        }
        zone
    }

    /// `PathfindCell::startPathfind`: the first cell of a search, on the
    /// open list, costing what it is from the goal.
    pub(super) fn start_pathfind(&mut self, at: usize, goal: Option<usize>) {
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
    pub(super) fn line_memo_usable(&mut self, s: &Searcher) -> bool {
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
    pub(super) fn line_step_known(&mut self, from: usize, at: usize) -> Option<bool> {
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
    pub(super) fn put_on_sorted_open_list(&mut self, at: usize) {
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
    pub(super) fn walk_open_list(
        &mut self,
        cost: u16,
        retail: bool,
    ) -> (Option<usize>, Option<usize>) {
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
    pub(super) fn open_with(&mut self, at: usize) {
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
    pub(super) fn unlink(&mut self, at: usize, list: Option<usize>) -> Option<usize> {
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
    pub(super) fn remove_from_open_list(&mut self, at: usize) {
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
    pub(super) fn pop_open(&mut self) -> Option<usize> {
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
    pub(super) fn remove_from_closed_list(&mut self, at: usize) {
        self.closed_list = self.unlink(at, self.closed_list);
        self.info_mut(at).closed = false;
    }

    /// `putOnClosedList`: at the head, if not on it already.
    pub(super) fn put_on_closed_list(&mut self, at: usize) {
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
    pub(super) fn release_list(&mut self, mut list: Option<usize>, open: bool) -> i32 {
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
    pub(super) fn clean_open_and_closed_lists(&mut self) {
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
    pub(super) fn end_search(&mut self, parent: usize, goal: usize) {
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
    pub(super) fn out_of_hierarchical_infos(&mut self, goal: usize) {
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
    pub(super) fn end_found_search(&mut self, parent: usize) {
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
    pub(super) fn switch_to_fixed(&mut self) {
        self.failover.use_fixed = true;
        self.force_clean_cells();
    }

    /// `Pathfinder::forceCleanCells` (community `AIPathfind.cpp:116-145`):
    /// every info but the pool's last leaves its lists
    /// (`forceCleanPathFindCellInfos`), the lists empty, and each ground
    /// cell, row by row, loses an obstacle that got no info and gives back
    /// its info if it can. The frame's end announces it.
    pub(super) fn force_clean_cells(&mut self) {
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
    pub(super) fn is_blocked_by_ally(&self, at: usize) -> bool {
        if self.failover.use_fixed {
            return self.c(at).own.blocked_by_ally();
        }
        self.info(at).blocked_by_ally
    }

    /// `setBlockedByAlly`, where [`Self::is_blocked_by_ally`] reads.
    pub(super) fn set_blocked_by_ally(&mut self, at: usize, blocked: bool) {
        if self.failover.use_fixed {
            self.c_mut(at).own.set_blocked_by_ally(blocked);
            return;
        }
        self.info_mut(at).blocked_by_ally = blocked;
    }

    /// `costToGoal`: ten a cell along the longer axis, five along the
    /// shorter.
    pub(super) fn cost_to_goal(&self, at: usize, goal: usize) -> u32 {
        cost_to_goal_xy(self.xy(at), self.xy(goal))
    }

    /// `costToHierGoal`: ten a cell in a straight line, rounded.
    pub(super) fn cost_to_hier_goal(&self, at: usize, goal: usize) -> u32 {
        let ([x, y], [gx, gy]) = (self.xy(at), self.xy(goal));
        let (dx, dy) = (x - gx, y - gy);
        let distance = f64::from(dx * dx + dy * dy).sqrt();
        real_to_int_floor((10.0 * distance + 0.5) as f32) as u32
    }

    /// `PathfindCell::costSoFar`: the parent's cost and a step, more
    /// into a pinched cell, and more for each turn from the parent's own
    /// step.
    pub(super) fn cost_so_far(&self, at: usize, parent: usize) -> u32 {
        let prev = self.prev_of(parent);
        self.cost_so_far_xy(at, self.xy(at), parent, self.xy(parent), prev)
    }

    /// The place of a parent's own parent for [`Self::cost_so_far`], none
    /// for none or for one without an info, whose turn the community build
    /// does not count, as retail would crash reading its place (community
    /// `PathfindCell.cpp:913-920`).
    pub(super) fn prev_of(&self, parent: usize) -> Option<[i32; 2]> {
        self.parent_of(parent)
            .filter(|&p| self.c(p).info.is_some())
            .map(|p| self.xy(p))
    }

    /// [`Self::cost_so_far`] with the [`Self::xy`] of the cell, of its
    /// parent and of the parent's own parent (if it has one) known.
    pub(super) fn cost_so_far_xy(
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
    pub(super) fn set_parent(&mut self, at: usize, parent: usize) {
        let parent = self.link(parent);
        self.info_mut(at).path_parent = parent;
    }
}
