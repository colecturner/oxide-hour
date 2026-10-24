// Based on EA's AIPathfind.cpp and .h, AIUpdate.cpp, Locomotor.cpp,
// GameLogic.cpp, W3DTerrainLogic.cpp, InactiveBody.cpp and Thing.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The pathfinder's ground cells: `Pathfinder::newMap` classifies them
//! from the terrain, then each structure placed marks the cells under it
//! as obstacles and closes off the pinched cells around it. A new game
//! asks them which locomotor an AI module starts with. Zones, bridge and
//! wall layers, removing obstacles, and paths are not ported.
use crate::game_logic::is_kind_of;
use crate::locomotor::surface;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectId, ObjectList};
use crate::partition::{real_to_int_ceil, real_to_int_floor};
use crate::terrain::{ground_height, Terrain};
use iron_dunes_data::thing::GEOMETRY_NAMES;
use iron_dunes_map::map_object::MAP_XY_FACTOR;
use std::io;

/// `PATHFIND_CELL_SIZE_F`.
pub const PATHFIND_CELL_SIZE_F: f32 = 10.0;

/// `CELL_INFOS_TO_ALLOCATE`: the pool of `PathfindCellInfo`s, which
/// obstacle cells hold one of.
pub const CELL_INFOS_TO_ALLOCATE: usize = 30_000;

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

/// The obstacle a cell's `PathfindCellInfo` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Obstacle {
    pub id: ObjectId,
    pub is_fence: bool,
    /// `CAN_SEE_THROUGH_STRUCTURE`.
    pub is_transparent: bool,
}

/// `PathfindCell`, as far as the map's classification goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PathfindCell {
    pub kind: CellType,
    pub pinched: bool,
    /// The cell's info, which only obstacles hold so far.
    pub info: Option<Obstacle>,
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
}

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
    let air = surface("AIR");
    match kind {
        CellType::Obstacle | CellType::Impassable | CellType::BridgeImpassable => air,
        CellType::Clear => surface("GROUND") | air,
        CellType::Water => surface("WATER") | air,
        CellType::Rubble => surface("RUBBLE") | air,
        CellType::Cliff => surface("CLIFF") | air,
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

    /// The surfaces `chooseBestLocomotorForPosition` accepts at a point,
    /// on the ground layer: a cell off the map counts as clear. `None`
    /// before the map is classified, where the original reads no map
    /// at all, or when its cells are unknown.
    pub fn valid_surfaces_at(&self, x: f32, y: f32) -> Option<u32> {
        if !self.map_ready {
            return None;
        }
        let x = real_to_int_floor(x / PATHFIND_CELL_SIZE_F);
        let y = real_to_int_floor(y / PATHFIND_CELL_SIZE_F);
        let kind = self.cell(x, y).map_or(CellType::Clear, |c| c.kind);
        Some(valid_surfaces_for_cell_type(kind))
    }

    /// `PathfindCell::setTypeAsObstacle`: only a clear or impassable cell
    /// takes an obstacle; rubble makes it rubble. With no cell info left,
    /// the cell is an obstacle all the same, but the call fails.
    fn set_type_as_obstacle(&mut self, x: i32, y: i32, obstacle: &Footprint, is_fence: bool) {
        let mut infos = self.infos_in_use;
        let cell = self.get(x, y);
        if cell.kind != CellType::Clear && cell.kind != CellType::Impassable {
            return;
        }
        if obstacle.is_rubble {
            cell.kind = CellType::Rubble;
            if cell.info.take().is_some() {
                infos -= 1;
            }
        } else {
            cell.kind = CellType::Obstacle;
            if cell.info.is_some() || infos < CELL_INFOS_TO_ALLOCATE {
                if cell.info.is_none() {
                    infos += 1;
                }
                cell.info = Some(Obstacle {
                    id: obstacle.id,
                    is_fence,
                    is_transparent: obstacle.is_transparent,
                });
            }
        }
        self.infos_in_use = infos;
    }

    /// `PathfindCell::setType`: a cell holding an obstacle stays one.
    fn set_type(&mut self, x: i32, y: i32, kind: CellType) {
        let cell = self.get(x, y);
        cell.kind = if cell.info.is_some() {
            CellType::Obstacle
        } else {
            kind
        };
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
    /// cell and get a border of pinched cells. The layers' cells and the
    /// zones are not ported.
    fn classify_map(&mut self, terrain: &Terrain<'_>) -> io::Result<()> {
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
        Ok(())
    }

    /// `classifyFence`: the fence's line, a cell's tenth wide, stepped
    /// in half cells. The last row and column of cells never take it.
    fn classify_fence(&mut self, obstacle: &Footprint, width: f32, x_offset: f32) {
        let half_y = PATHFIND_CELL_SIZE_F / 10.0;
        let (c, s) = (obstacle.angle.cos(), obstacle.angle.sin());
        let [x, y, _] = obstacle.position;
        let top_left = [x - x_offset * c - half_y * s, y + half_y * c - x_offset * s];
        self.step_rect(obstacle, width / 2.0, half_y, top_left, true);
    }

    /// A rectangle's rows and columns of half-cell steps from its top
    /// left corner, each step's cell taking the obstacle; returns the
    /// cells within the extent but the last row and column.
    fn step_rect(
        &mut self,
        obstacle: &Footprint,
        half_x: f32,
        half_y: f32,
        top_left: [f32; 2],
        is_fence: bool,
    ) -> Vec<(i32, i32)> {
        let (c, s) = (obstacle.angle.cos(), obstacle.angle.sin());
        let step = PATHFIND_CELL_SIZE_F * 0.5;
        let (ydx, ydy, xdx, xdy) = (s * step, -c * step, c * step, s * step);
        let steps_x = real_to_int_ceil(2.0 * half_x / step);
        let steps_y = real_to_int_ceil(2.0 * half_y / step);
        let [mut row_x, mut row_y] = top_left;
        let [hx, hy] = self.extent_hi;
        let mut touched = Vec::new();
        for _ in 0..steps_y {
            let (mut x, mut y) = (row_x, row_y);
            for _ in 0..steps_x {
                let cx = real_to_int_floor((x + 0.5) / PATHFIND_CELL_SIZE_F);
                let cy = real_to_int_floor((y + 0.5) / PATHFIND_CELL_SIZE_F);
                if cx >= 0 && cy >= 0 && cx < hx && cy < hy {
                    self.set_type_as_obstacle(cx, cy, obstacle, is_fence);
                    touched.push((cx, cy));
                }
                x += xdx;
                y += xdy;
            }
            row_x += ydx;
            row_y += ydy;
        }
        touched
    }

    /// `internal_classifyObjectFootprint`, inserting: the cells under a
    /// box (stepped in half cells) or a circle become obstacles, then,
    /// within two cells, clear cells with too few clear neighbors become
    /// impassable and clear cells beside an obstacle are pinched. As in
    /// `classifyFence`, the last row and column never take an obstacle.
    fn internal_classify_footprint(&mut self, obstacle: &Footprint) {
        let pos = obstacle.position;
        let start = [
            real_to_int_floor((pos[0] + 0.5) / PATHFIND_CELL_SIZE_F),
            real_to_int_floor((pos[1] + 0.5) / PATHFIND_CELL_SIZE_F),
        ];
        let [hx, hy] = self.extent_hi;
        let touched = match obstacle.geometry_type {
            "BOX" => {
                let (half_x, half_y) = (obstacle.major_radius, obstacle.minor_radius);
                let (c, s) = (obstacle.angle.cos(), obstacle.angle.sin());
                let top_left = [
                    pos[0] - half_x * c - half_y * s,
                    pos[1] + half_y * c - half_x * s,
                ];
                self.step_rect(obstacle, half_x, half_y, top_left, false)
            }
            // Spheres too: "not quite right, but close enough".
            _ => {
                let radius = obstacle.major_radius;
                let top_left = [
                    real_to_int_floor(0.5 + (pos[0] - radius) / PATHFIND_CELL_SIZE_F) - 1,
                    real_to_int_floor(0.5 + (pos[1] - radius) / PATHFIND_CELL_SIZE_F) - 1,
                ];
                let center = [pos[0] / PATHFIND_CELL_SIZE_F, pos[1] / PATHFIND_CELL_SIZE_F];
                let size = radius / PATHFIND_CELL_SIZE_F + 0.4;
                let r2 = size * size;
                // An int plus floats, truncated back to an int.
                let bottom_right = top_left.map(|v| (v as f32 + 2.0 * size + 2.0) as i32);
                let mut touched = Vec::new();
                for j in top_left[1]..bottom_right[1] {
                    for i in top_left[0]..bottom_right[0] {
                        let dx = i as f32 + 0.5 - center[0];
                        let dy = j as f32 + 0.5 - center[1];
                        if dx * dx + dy * dy <= r2 && i >= 0 && j >= 0 && i < hx && j < hy {
                            self.set_type_as_obstacle(i, j, obstacle, false);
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
        // The bounds grow by two cells, clamped to the extent.
        let lo = [(lo[0] - 2).max(0), (lo[1] - 2).max(0)];
        let hi = [(hi[0] + 2).min(hx), (hi[1] + 2).min(hy)];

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
}

/// `Pathfinder::newMap` for a new game: the cells the terrain's largest
/// boundary covers (`getMaximumPathfindExtent`), classified, then the
/// footprints of the objects already made, newest first as the object
/// list holds them. On a map whose cells cannot be classified, the
/// reason is kept and the cells stay unknown.
pub fn new_map(list: &mut ObjectList, ctx: &NewObjectContext<'_>) {
    let mut extent = [0.0f32; 2];
    if let Some(terrain) = ctx.terrain {
        for &(x, y) in &terrain.height_map.boundaries {
            extent[0] = extent[0].max(x as f32 * MAP_XY_FACTOR);
            extent[1] = extent[1].max(y as f32 * MAP_XY_FACTOR);
        }
    }
    let hi = extent.map(|v| real_to_int_floor(v / PATHFIND_CELL_SIZE_F) - 1);
    let pathfinder = &mut list.pathfinder;
    *pathfinder = Pathfinder {
        extent_hi: hi,
        cells: vec![PathfindCell::default(); ((hi[0] + 1).max(0) * (hi[1] + 1).max(0)) as usize],
        ..Pathfinder::default()
    };
    if let Some(terrain) = ctx.terrain {
        if let Err(e) = pathfinder.classify_map(terrain) {
            *pathfinder = Pathfinder {
                unknown: Some(e.to_string()),
                ..Pathfinder::default()
            };
            return;
        }
    }
    for at in (0..list.registered.len()).rev() {
        classify_object_footprint(list, ctx, list.registered[at]);
    }
    list.pathfinder.map_ready = true;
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

fn classify_object_footprint(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let kind = |name| is_kind_of(thing, name);
    if kind("MINE") || kind("PROJECTILE") || kind("BRIDGE_TOWER") {
        return;
    }
    let is_rubble = o.body.is_some_and(|b| {
        matches!(&o.modules[b].state, ModuleState::ActiveBody(body) if body.damage_state == BODY_RUBBLE)
    });
    let footprint = Footprint {
        id: o.id,
        position: o.position,
        angle: o.orientation,
        geometry_type: GEOMETRY_NAMES[o.geometry.geometry_type],
        major_radius: o.geometry.major_radius,
        minor_radius: o.geometry.minor_radius,
        is_rubble,
        is_transparent: kind("CAN_SEE_THROUGH_STRUCTURE"),
    };
    if thing.fence_width > 0.0 && !kind("DEFENSIVE_WALL") {
        let (width, offset) = (thing.fence_width, thing.fence_x_offset);
        list.pathfinder.classify_fence(&footprint, width, offset);
        return;
    }
    let mobile = !kind("IMMOBILE") && o.disabled_mask == 0;
    if !kind("STRUCTURE") || mobile || o.geometry.is_small {
        return;
    }
    let [x, y, z] = o.position;
    if z - ground_height(ctx.terrain, x, y) > PATHFIND_CELL_SIZE_F && !kind("BLAST_CRATER") {
        return;
    }
    list.pathfinder.internal_classify_footprint(&footprint);
}
