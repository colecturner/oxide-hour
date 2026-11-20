// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Pathfinder::findPath`: an A* search over the zone blocks (`findHierarchicalPath`) marks the blocks a path may
//! cross cheaply, then an A* search over the cells finds the path, which
//! is built back from the goal and optimized by line of sight. The
//! searches take their cells' infos from the same pool as obstacles and
//! units, and give them back as they end.
//!
//! This file holds the searches' shared state (the per-search memo, the
//! `Searcher`). The rest:
//! - `cells`: the cell pool, the open and closed lists and the costs;
//! - `astar`: the cell A* search all searches share;
//! - `hierarchical`: the zone-block search before it;
//! - `find`, `attack`, `away`, `ground`: the searches callers ask for;
//! - `movement`: whether a unit may enter a cell (`checkForMovement`);
//! - `line`, `sight`: walking straight lines, and sight past obstacles;
//! - `optimize`: smoothing and tightening a found path.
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
use oxide_hour_data::weapon::WeaponTemplate;
use std::io;

mod astar;
mod attack;
mod away;
mod cells;
mod find;
mod ground;
mod hierarchical;
mod line;
mod movement;
mod optimize;
mod sight;

use astar::*;
pub use attack::*;
pub(crate) use away::*;
pub(crate) use find::*;
pub use ground::*;
use hierarchical::*;
pub(crate) use line::*;
use movement::*;
pub(crate) use optimize::*;
pub use sight::*;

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

#[cfg(test)]
mod tests;
