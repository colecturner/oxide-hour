// Based on EA's AIPathfind.cpp and .h, AIUpdate.cpp and Object.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Where a unit may end a move: the cells around a destination it can
//! claim (`checkDestination`), and the search outward from the
//! destination for the nearest such cell in the unit's zone
//! (`adjustToPossibleDestination`), or the nearest it can claim and
//! reach for a move (`adjustDestination`, `snapClosestGoalPosition`).
use super::zone::UNINITIALIZED_ZONE;
use super::{
    ai_module, radius_and_center, unsupported, valid_surfaces_for_cell_type, CellFlags, CellType,
    PathfindCell, INV_PATHFIND_CELL_SIZE_F, PATHFIND_CELL_SIZE_F,
};
use crate::contain::relationship;
use crate::module::{AiState, ModuleKind, ModuleState};
use crate::object::{
    layer_for_destination, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
};
use crate::partition::{real_to_int, real_to_int_floor};
use crate::physics::DISABLED_UNMANNED;
use crate::player::{PlayerType, Relationship};
use crate::upgrade::controlling_player;
use iron_dunes_data::locomotor::APPEARANCE_NAMES;
use std::io;

/// `MAX_CELLS_TO_TRY`: how many cells the search outward looks at.
const MAX_CELLS_TO_TRY: i32 = 400;

/// `IS_IMPASSABLE`: impassable to ground units.
fn is_impassable(kind: CellType) -> bool {
    matches!(
        kind,
        CellType::Impassable | CellType::Obstacle | CellType::BridgeImpassable
    )
}

/// The object's AI state.
fn ai(list: &ObjectList, object: usize) -> Option<&AiState> {
    let module = ai_module(list, object)?;
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => Some(ai),
        _ => unreachable!("an AI module"),
    }
}

/// `AIUpdateInterface::isAircraftThatAdjustsDestination`: the current
/// locomotor hovers or has wings, whether or not it is on the ground.
pub(crate) fn is_aircraft_that_adjusts_destination(
    ctx: &NewObjectContext<'_>,
    ai: &AiState,
) -> bool {
    ai.current_locomotor.is_some_and(|i| {
        let key = ai.locomotor_set.locomotors[i].template;
        ctx.locomotors
            .templates
            .get(&key)
            .is_some_and(|t| matches!(APPEARANCE_NAMES[t.appearance], "HOVER" | "WINGS"))
    })
}

/// `Pathfinder::worldToCell`: the cell holding a point, clipped to the
/// extent, and whether it had to be.
pub(crate) fn world_to_cell(list: &ObjectList, pos: [f32; 3]) -> ([i32; 2], bool) {
    let mut overflow = false;
    let mut cell = [0; 2];
    for axis in 0..2 {
        let v = real_to_int_floor(pos[axis] * INV_PATHFIND_CELL_SIZE_F);
        let hi = list.pathfinder.extent_hi[axis];
        cell[axis] = if v < 0 {
            overflow = true;
            0
        } else if v > hi {
            overflow = true;
            hi
        } else {
            v
        };
    }
    (cell, overflow)
}

/// `Pathfinder::adjustCoordToCell`: the middle of the cell, or near its
/// corner, at the layer's height.
pub(crate) fn adjust_coord_to_cell(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    cell: [i32; 2],
    center: bool,
    layer: u8,
) -> io::Result<[f32; 3]> {
    let to_world = |v: i32| {
        if center {
            (v as f32 + 0.5) * PATHFIND_CELL_SIZE_F
        } else {
            // A double constant: the sum is rounded to the x87 unit's
            // single precision, then multiplied.
            ((f64::from(v) + 0.05) as f32) * PATHFIND_CELL_SIZE_F
        }
    };
    let (x, y) = (to_world(cell[0]), to_world(cell[1]));
    Ok([
        x,
        y,
        crate::ai::clipped_layer_height(&list.bridges, &list.pathfinder, ctx, x, y, layer)?,
    ])
}

/// `Object::canCrushOrSquish(TEST_CRUSH_OR_SQUISH)`: an unmanned
/// vehicle, an ally or an object that crushes nothing cannot; a crusher
/// can squish anything with `SquishCollide`, and crush what is less
/// crushable than it crushes.
pub(crate) fn can_crush_or_squish(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    can_crush_or_squish_test(list, ctx, object, other, true, true)
}

/// `Object::canCrushOrSquish` with `TEST_SQUISH_ONLY`: a crusher that is
/// not unmanned nor an ally squishes anything with `SquishCollide`.
pub(crate) fn can_squish(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    can_crush_or_squish_test(list, ctx, object, other, true, false)
}

/// `Object::canCrushOrSquish` with `TEST_CRUSH_ONLY`: squishing aside.
pub(crate) fn can_crush(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> bool {
    can_crush_or_squish_test(list, ctx, object, other, false, true)
}

fn can_crush_or_squish_test(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
    squish: bool,
    crush: bool,
) -> bool {
    let o = &list.objects[object];
    let crusher = ctx.things.templates[o.template].crusher_level;
    if o.disabled_mask & DISABLED_UNMANNED != 0
        || relationship(list, ctx, object, other) == Relationship::Allies
        || crusher == 0
    {
        return false;
    }
    let them = &list.objects[other];
    let thing = &ctx.things.templates[them.template];
    let squishable = squish
        && them.modules.iter().any(|m| match m.kind {
            ModuleKind::Behavior(i) => thing.behavior_modules[i].name == b"SquishCollide",
            _ => false,
        });
    squishable || crush && crusher > thing.crushable_level
}

/// `Pathfinder::checkDestination`: whether the unit can claim the cells around one. An aircraft that adjusts its
/// destination minds only other aircraft's goals; others need cells on
/// the map, passable, and not an ally's goal, nor an enemy's it stands
/// on, unless it can crush the enemy; the cells of the AI's ignored
/// obstacle, and a goal that is its, do not count.
pub fn check_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    cell: [i32; 2],
    layer: u8,
    radius: i32,
    center: bool,
) -> io::Result<bool> {
    let above = radius + i32::from(center);
    let id = list.objects[object].id;
    let ignore = ai(list, object).map_or(INVALID_ID, |ai| ai.ignore_obstacle);
    let check_for_aircraft =
        ai(list, object).is_some_and(|ai| is_aircraft_that_adjusts_destination(ctx, ai));
    for i in cell[0] - radius..cell[0] + above {
        for j in cell[1] - radius..cell[1] + above {
            let Some(c) = list.pathfinder.cell_on(layer, i, j) else {
                return Ok(false);
            };
            if check_for_aircraft {
                if !c.aircraft_goal || c.info.is_some_and(|info| info.goal_aircraft == id) {
                    continue;
                }
                return Ok(false);
            }
            if c.kind == CellType::Obstacle {
                if is_obstacle_present(c, ignore, list.pathfinder.failover.use_fixed) {
                    continue;
                }
                return Ok(false);
            }
            if is_impassable(c.kind) {
                return Ok(false);
            }
            if c.flags == CellFlags::NoUnits {
                continue;
            }
            let goal = c.goal_unit();
            if goal == id || goal == ignore || goal == INVALID_ID {
                continue;
            }
            let Some(unit) = list.find(goal) else {
                continue;
            };
            if relationship(list, ctx, object, unit) == Relationship::Allies {
                return Ok(false);
            }
            if c.flags == CellFlags::UnitPresentFixed
                && !can_crush_or_squish(list, ctx, object, unit)
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `Pathfinder::checkDestination` for no object: nobody's goal or position, and
/// no obstacle or impassable cell, around the cell.
fn check_destination_for_anyone(
    list: &ObjectList,
    cell: [i32; 2],
    layer: u8,
    radius: i32,
    center: bool,
) -> bool {
    let above = radius + i32::from(center);
    for i in cell[0] - radius..cell[0] + above {
        for j in cell[1] - radius..cell[1] + above {
            let Some(c) = list.pathfinder.cell_on(layer, i, j) else {
                return false;
            };
            if c.kind == CellType::Obstacle {
                if is_obstacle_present(c, INVALID_ID, list.pathfinder.failover.use_fixed) {
                    continue;
                }
                return false;
            }
            if is_impassable(c.kind) {
                return false;
            }
            if c.flags != CellFlags::NoUnits && c.goal_unit() != INVALID_ID {
                return false;
            }
        }
    }
    true
}

/// `Pathfinder::checkForLanding`: no cliff or water, and nobody there.
fn check_for_landing(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    cell: [i32; 2],
    layer: u8,
    radius: i32,
    center: bool,
    dest: &mut [f32; 3],
) -> io::Result<bool> {
    let Some(c) = list.pathfinder.cell_on(layer, cell[0], cell[1]) else {
        return Ok(false);
    };
    if matches!(
        c.kind,
        CellType::Cliff | CellType::Water | CellType::Impassable
    ) {
        return Ok(false);
    }
    if check_destination_for_anyone(list, cell, layer, radius, center) {
        *dest = adjust_coord_to_cell(list, ctx, cell, center, layer)?;
        return Ok(true);
    }
    Ok(false)
}

/// `Pathfinder::adjustToLandingDestination`: the nearest spot to land at,
/// spiralling out over up to 400 cells. A unit off the map going off the map
/// is a scripted setup, and goes there.
pub(crate) fn adjust_to_landing_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    dest: &mut [f32; 3],
) -> io::Result<bool> {
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let hi = crate::pathfind::maximum_pathfind_extent(ctx);
    let inside = |p: [f32; 3]| p[0] >= 0.0 && p[1] >= 0.0 && p[0] <= hi[0] && p[1] <= hi[1];
    if !inside(*dest) && !inside(o.position) {
        return Ok(true);
    }
    let mut adjust = *dest;
    if !center {
        adjust[0] += PATHFIND_CELL_SIZE_F / 2.0;
        adjust[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (start, _) = world_to_cell(list, adjust);
    let [mut i, mut j] = start;
    let layer = layer_for_destination(list, ctx, *dest)?;
    if check_for_landing(list, ctx, [i, j], layer, radius, center, dest)? {
        return Ok(true);
    }
    let mut limit = 400;
    let mut delta = 1;
    while limit > 0 {
        for (di, dj, grow) in [(1, 0, false), (0, 1, true), (-1, 0, false), (0, -1, true)] {
            for _ in 0..delta {
                i += di;
                j += dj;
                limit -= 1;
                if check_for_landing(list, ctx, [i, j], layer, radius, center, dest)? {
                    return Ok(true);
                }
            }
            if grow {
                delta += 1;
            }
        }
    }
    Ok(false)
}

/// `PathfindCell::isObstaclePresent`: an obstacle cell of that object.
/// With the crash-fixed pathfinding (`fixed`), the cell's own obstacle.
pub(crate) fn is_obstacle_present(cell: &PathfindCell, id: ObjectId, fixed: bool) -> bool {
    id != INVALID_ID && cell.kind == CellType::Obstacle && cell.obstacle_id(fixed) == id
}

/// The zones must be known to compare them.
pub(crate) fn known_zones(list: &ObjectList) -> io::Result<()> {
    let pathfinder = &list.pathfinder;
    if !pathfinder.map_ready {
        return Err(unsupported(
            "the pathfinder's cells, which a destination is adjusted on, are not known",
        ));
    }
    match &pathfinder.zones.unknown {
        Some(reason) => Err(unsupported(reason)),
        None => Ok(()),
    }
}

/// `Pathfinder::checkForPossible`: a passable cell in
/// the zone (its terrain zone for a unit starting in an obstacle) moves
/// the destination there, whether or not the unit can claim it.
#[allow(clippy::too_many_arguments)]
fn check_for_possible(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    from_zone: u16,
    center: bool,
    surfaces: u32,
    cell: [i32; 2],
    layer: u8,
    dest: &mut [f32; 3],
    starting_in_obstacle: bool,
) -> io::Result<bool> {
    let Some(goal) = list.pathfinder.cell_on(layer, cell[0], cell[1]) else {
        return Ok(false);
    };
    if is_impassable(goal.kind) {
        return Ok(false);
    }
    let zones = &list.pathfinder.zones;
    let mut zone = zones.effective_zone(surfaces, crusher, goal.zone);
    if starting_in_obstacle {
        zone = zones.effective_terrain_zone(zone);
    }
    if zone != from_zone {
        return Ok(false);
    }
    *dest = adjust_coord_to_cell(list, ctx, cell, center, layer)?;
    Ok(true)
}

/// `Pathfinder::adjustToPossibleDestination`: the destination stands if the unit can claim it and it is in the unit's
/// zone (for its locomotors' surfaces, as a crusher if it is one; from
/// an obstacle, its terrain zone's). Otherwise the cells around it are
/// tried in a square spiral (right, down, then two left and up, and so
/// on), at most 400, for one in the zone, which becomes the destination
/// even if the unit cannot claim it, and the first the unit can claim
/// ends the search. A destination off the map fails at once.
pub fn adjust_to_possible_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    dest: &mut [f32; 3],
) -> io::Result<bool> {
    known_zones(list)?;
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let mut adjust = *dest;
    if !center {
        adjust[0] += PATHFIND_CELL_SIZE_F / 2.0;
        adjust[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (goal_cell, overflow) = world_to_cell(list, adjust);
    if overflow {
        return Ok(false);
    }
    let destination_layer = layer_for_destination(list, ctx, *dest)?;
    let pathfinder = &list.pathfinder;
    let goal = *pathfinder
        .cell_on(destination_layer, goal_cell[0], goal_cell[1])
        .expect("a clipped cell");
    let (start, _) = world_to_cell(list, o.position);
    let Some(parent) = pathfinder.cell_on(o.layer, start[0], start[1]) else {
        return Ok(false);
    };
    let crusher = ctx.things.templates[o.template].crusher_level > 0;
    let surfaces = ai(list, object).map_or(0, |ai| ai.locomotor_set.valid_surfaces);
    let zones = &pathfinder.zones;
    let mut zone1 = zones.effective_zone(surfaces, crusher, parent.zone);
    let is_obstacle = parent.kind == CellType::Obstacle;
    if is_obstacle {
        zone1 = zones.effective_terrain_zone(zone1);
        zone1 = zones.effective_zone(surfaces, crusher, zone1);
    }
    let zone2 = zones.effective_zone(surfaces, crusher, goal.zone);
    if zone1 == zone2
        && check_destination(
            list,
            ctx,
            object,
            goal_cell,
            destination_layer,
            radius,
            center,
        )?
    {
        return Ok(true);
    }
    let mut limit = MAX_CELLS_TO_TRY;
    let [mut i, mut j] = goal_cell;
    let mut delta = 1;
    while limit > 0 {
        for (step, grows) in [
            ([1, 0], false),
            ([0, 1], true),
            ([-1, 0], false),
            ([0, -1], true),
        ] {
            for _ in 0..delta {
                i += step[0];
                j += step[1];
                limit -= 1;
                let possible = check_for_possible(
                    list,
                    ctx,
                    crusher,
                    zone1,
                    center,
                    surfaces,
                    [i, j],
                    destination_layer,
                    dest,
                    is_obstacle,
                )?;
                if possible
                    && check_destination(
                        list,
                        ctx,
                        object,
                        [i, j],
                        destination_layer,
                        radius,
                        center,
                    )?
                {
                    return Ok(true);
                }
            }
            if grows {
                delta += 1;
            }
        }
    }
    Ok(false)
}

/// `Pathfinder::validMovementPosition` at a point on a layer
/// (`REAL_TO_INT`, truncating, of the point over the cell size): a cell
/// on the map that is the obstacle the pathfinder ignores, or whose type
/// the surfaces cross.
pub(crate) fn valid_movement_position(
    list: &ObjectList,
    crusher: bool,
    layer: u8,
    surfaces: u32,
    pos: [f32; 3],
) -> bool {
    let x = real_to_int(pos[0] * INV_PATHFIND_CELL_SIZE_F);
    let y = real_to_int(pos[1] * INV_PATHFIND_CELL_SIZE_F);
    let Some(cell) = list.pathfinder.cell_on(layer, x, y) else {
        return false;
    };
    let fixed = list.pathfinder.failover.use_fixed;
    if is_obstacle_present(cell, list.pathfinder.ignore_obstacle, fixed) {
        return true;
    }
    if crusher && cell.kind == CellType::Obstacle && cell.is_obstacle_fence(fixed) {
        return true;
    }
    valid_surfaces_for_cell_type(cell.kind) & surfaces != 0
}

/// `Pathfinder::getClippedCell`.
fn clipped_cell(list: &ObjectList, layer: u8, pos: [f32; 3]) -> PathfindCell {
    let (cell, _) = world_to_cell(list, pos);
    *list
        .pathfinder
        .cell_on(layer, cell[0], cell[1])
        .expect("a clipped cell")
}

/// `Pathfinder::clientSafeQuickDoesPathExist`, on the layers at the two
/// points: whether the terrain joins the two points for the surfaces, the goal
/// being passable and not a cliff. Through an obstacle at either end,
/// the zones are compared as terrain; from an obstacle whose zone is not
/// known yet, a path is taken to exist.
pub(crate) fn client_safe_quick_does_path_exist(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    surfaces: u32,
    from: [f32; 3],
    to: [f32; 3],
) -> io::Result<bool> {
    let destination_layer = layer_for_destination(list, ctx, to)?;
    if !valid_movement_position(list, false, destination_layer, surfaces, to) {
        return Ok(false);
    }
    let from_layer = layer_for_destination(list, ctx, from)?;
    let parent = clipped_cell(list, from_layer, from);
    let goal = clipped_cell(list, destination_layer, to);
    if goal.kind == CellType::Cliff {
        return Ok(false);
    }
    let zones = &list.pathfinder.zones;
    let mut zone1 = zones.effective_zone(surfaces, false, parent.zone);
    let mut terrain = false;
    if parent.kind == CellType::Obstacle {
        terrain = true;
        if zone1 == UNINITIALIZED_ZONE {
            return Ok(true);
        }
    }
    let mut zone2 = zones.effective_zone(surfaces, false, goal.zone);
    if goal.kind == CellType::Obstacle {
        terrain = true;
    }
    if terrain {
        let as_terrain = |zone: u16| {
            let zone = zones.effective_terrain_zone(zone);
            let zone = zones.effective_zone(surfaces, false, zone);
            zones.effective_terrain_zone(zone)
        };
        zone1 = as_terrain(parent.zone);
        zone2 = as_terrain(goal.zone);
    }
    Ok(zone1 == zone2)
}

/// `Pathfinder::clientSafeQuickDoesPathExistForUI`: like [`client_safe_quick_does_path_exist`], but the zones are always
/// compared as terrain, and either unknown zone means a path may exist.
pub(crate) fn client_safe_quick_does_path_exist_for_ui(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    surfaces: u32,
    from: [f32; 3],
    to: [f32; 3],
) -> io::Result<bool> {
    let destination_layer = layer_for_destination(list, ctx, to)?;
    let from_layer = layer_for_destination(list, ctx, from)?;
    let parent = clipped_cell(list, from_layer, from);
    let goal = clipped_cell(list, destination_layer, to);
    if goal.kind == CellType::Cliff {
        return Ok(false);
    }
    let zones = &list.pathfinder.zones;
    if zones.effective_zone(surfaces, false, parent.zone) == UNINITIALIZED_ZONE
        || zones.effective_zone(surfaces, false, goal.zone) == UNINITIALIZED_ZONE
    {
        return Ok(true);
    }
    let as_terrain = |zone: u16| {
        let zone = zones.effective_terrain_zone(zone);
        let zone = zones.effective_zone(surfaces, false, zone);
        zones.effective_terrain_zone(zone)
    };
    let zone1 = as_terrain(parent.zone);
    Ok(zone1 == UNINITIALIZED_ZONE || zone1 == as_terrain(goal.zone))
}

/// `Pathfinder::checkForAdjust`, with no group destination: a cell on the map, not a cliff, within the logical
/// extent for a human player's unit, that the unit can claim and reach
/// (from where it is, or from the destination when it cannot reach
/// that) becomes the destination.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_for_adjust(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    is_human: bool,
    cell: [i32; 2],
    layer: u8,
    radius: i32,
    center: bool,
    dest: &mut [f32; 3],
) -> io::Result<bool> {
    let Some(c) = list.pathfinder.cell_on(layer, cell[0], cell[1]) else {
        return Ok(false);
    };
    if c.kind == CellType::Cliff {
        return Ok(false);
    }
    if is_human {
        let [lo, hi] = list.pathfinder.logical_extent;
        if cell[0] < lo[0] || cell[1] < lo[1] || cell[0] > hi[0] || cell[1] > hi[1] {
            return Ok(false);
        }
    }
    if !check_destination(list, ctx, object, cell, layer, radius, center)? {
        return Ok(false);
    }
    let on = list
        .pathfinder
        .cell_layer(layer, cell[0], cell[1])
        .expect("a cell on the map");
    let adjusted = adjust_coord_to_cell(list, ctx, cell, center, on)?;
    let o = &list.objects[object];
    let reachable = if kind_of!(&ctx.things.templates[o.template], "AIRCRAFT") {
        true
    } else {
        let surfaces = ai(list, object).map_or(0, |ai| ai.locomotor_set.valid_surfaces);
        let from = o.position;
        let path_exists = client_safe_quick_does_path_exist(list, ctx, surfaces, from, *dest)?;
        client_safe_quick_does_path_exist(list, ctx, surfaces, from, adjusted)?
            || (!path_exists
                && client_safe_quick_does_path_exist(list, ctx, surfaces, *dest, adjusted)?)
    };
    if reachable {
        *dest = adjusted;
    }
    Ok(reachable)
}

/// `Pathfinder::adjustDestination`, with no group destination: projectiles go anywhere; otherwise the destination's
/// cell, then a square spiral of up to 400 cells around it, for one
/// `check_for_adjust` takes. A computer player's unit may leave the
/// logical extent.
pub fn adjust_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    dest: &mut [f32; 3],
) -> io::Result<bool> {
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "PROJECTILE") {
        return Ok(true);
    }
    known_zones(list)?;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    let (radius, center) = radius_and_center(&o.geometry);
    let mut adjust = *dest;
    if !center {
        adjust[0] += PATHFIND_CELL_SIZE_F / 2.0;
        adjust[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let ([mut i, mut j], _) = world_to_cell(list, adjust);
    let layer = layer_for_destination(list, ctx, *dest)?;
    if check_for_adjust(
        list,
        ctx,
        object,
        is_human,
        [i, j],
        layer,
        radius,
        center,
        dest,
    )? {
        return Ok(true);
    }
    let mut limit = MAX_CELLS_TO_TRY;
    let mut delta = 1;
    while limit > 0 {
        for (step, grows) in [
            ([1, 0], false),
            ([0, 1], true),
            ([-1, 0], false),
            ([0, -1], true),
        ] {
            for _ in 0..delta {
                i += step[0];
                j += step[1];
                limit -= 1;
                if check_for_adjust(
                    list,
                    ctx,
                    object,
                    is_human,
                    [i, j],
                    layer,
                    radius,
                    center,
                    dest,
                )? {
                    return Ok(true);
                }
            }
            if grows {
                delta += 1;
            }
        }
    }
    Ok(false)
}

/// `checkForAdjust` with a group's destination: a cell that would do comes
/// as near the group's destination as a line reaches, and is refused if the
/// way there is much longer than the way it looks.
#[allow(clippy::too_many_arguments)]
fn check_for_group_adjust(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    is_human: bool,
    cell: [i32; 2],
    layer: u8,
    radius: i32,
    center: bool,
    dest: &mut [f32; 3],
    group_dest: [f32; 3],
) -> io::Result<bool> {
    let mut adjusted = *dest;
    if !check_for_adjust(
        list,
        ctx,
        object,
        is_human,
        cell,
        layer,
        radius,
        center,
        &mut adjusted,
    )? {
        return Ok(false);
    }
    super::search::tighten_path(list, ctx, object, &mut adjusted, group_dest)?;
    let cost = super::search::check_path_cost(list, ctx, object, group_dest, adjusted)?;
    let dx = (group_dest[0] - adjusted[0]) as i32;
    let dy = (group_dest[1] - adjusted[1]) as i32;
    if 1.4 * ((dx.abs() + dy.abs()) as f32) < cost as f32 {
        return Ok(false);
    }
    *dest = adjusted;
    Ok(true)
}

/// `Pathfinder::adjustDestination` with a group's destination, whose layer
/// it stays on; failing every cell, the destination is adjusted as a lone
/// unit's is.
pub(crate) fn adjust_destination_for_group(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    dest: &mut [f32; 3],
    group_dest: [f32; 3],
) -> io::Result<bool> {
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "PROJECTILE") {
        return Ok(true);
    }
    known_zones(list)?;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    let (radius, center) = radius_and_center(&o.geometry);
    let mut adjust = *dest;
    if !center {
        adjust[0] += PATHFIND_CELL_SIZE_F / 2.0;
        adjust[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let ([mut i, mut j], _) = world_to_cell(list, adjust);
    let layer = layer_for_destination(list, ctx, group_dest)?;
    if check_for_group_adjust(
        list,
        ctx,
        object,
        is_human,
        [i, j],
        layer,
        radius,
        center,
        dest,
        group_dest,
    )? {
        return Ok(true);
    }
    let mut limit = MAX_CELLS_TO_TRY;
    let mut delta = 1;
    while limit > 0 {
        for (step, grows) in [
            ([1, 0], false),
            ([0, 1], true),
            ([-1, 0], false),
            ([0, -1], true),
        ] {
            for _ in 0..delta {
                i += step[0];
                j += step[1];
                limit -= 1;
                if check_for_group_adjust(
                    list,
                    ctx,
                    object,
                    is_human,
                    [i, j],
                    layer,
                    radius,
                    center,
                    dest,
                    group_dest,
                )? {
                    return Ok(true);
                }
            }
            if grows {
                delta += 1;
            }
        }
    }
    // "Didn't work, so just do simple adjust": the spiral again without the
    // group's destination, from the same starting destination.
    adjust_destination(list, ctx, object, dest)
}

/// `Pathfinder::snapPosition`: the middle (or, for a unit between cells,
/// the corner) of the cell it is in, on the ground layer.
pub(crate) fn snap_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
) -> io::Result<[f32; 3]> {
    let (_, center) = radius_and_center(&list.objects[object].geometry);
    let mut adjust = pos;
    if !center {
        adjust[0] += PATHFIND_CELL_SIZE_F / 2.0;
        adjust[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (cell, _) = world_to_cell(list, adjust);
    adjust_coord_to_cell(list, ctx, cell, center, LAYER_GROUND)
}

/// `Pathfinder::snapClosestGoalPosition`: the destination goes to its cell, then to the first cell around it (by
/// column) the unit can claim; failing that, a unit claiming a single
/// cell takes the first around it that is no one else's goal, then the
/// first no one stands on as their goal.
pub fn snap_closest_goal_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: &mut [f32; 3],
) -> io::Result<()> {
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let mut adjust = *pos;
    if !center {
        adjust[0] += PATHFIND_CELL_SIZE_F / 2.0;
        adjust[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let layer = layer_for_destination(list, ctx, *pos)?;
    let (cell, _) = world_to_cell(list, adjust);
    *pos = adjust_coord_to_cell(list, ctx, cell, center, LAYER_GROUND)?;
    if check_destination(list, ctx, object, cell, layer, radius, center)? {
        return Ok(());
    }
    let around =
        || (cell[0] - 1..cell[0] + 2).flat_map(|i| (cell[1] - 1..cell[1] + 2).map(move |j| [i, j]));
    for c in around() {
        if check_destination(list, ctx, object, c, layer, radius, center)? {
            *pos = adjust_coord_to_cell(list, ctx, c, center, layer)?;
            return Ok(());
        }
    }
    if radius != 0 {
        return Ok(());
    }
    let id = o.id;
    for c in around() {
        if let Some(cell) = list.pathfinder.cell_on(layer, c[0], c[1]) {
            let goal = cell.goal_unit();
            if goal == INVALID_ID || goal == id {
                *pos = adjust_coord_to_cell(list, ctx, c, center, layer)?;
                return Ok(());
            }
        }
    }
    for c in around() {
        if let Some(cell) = list.pathfinder.cell_on(layer, c[0], c[1]) {
            if cell.flags != CellFlags::UnitPresentFixed {
                *pos = adjust_coord_to_cell(list, ctx, c, center, layer)?;
                return Ok(());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::BodyGlobals;
    use crate::minefield::MinefieldGlobals;
    use crate::object::ObjectList;
    use crate::player::PlayerList;
    use crate::team::TeamFactory;
    use crate::terrain::{Bridge, BridgeInfo, Terrain};
    use iron_dunes_core::name_key::NameKeyGenerator;
    use iron_dunes_core::random::Random;
    use iron_dunes_data::GameData;
    use iron_dunes_map::height_map::WorldHeightMap;

    /// `adjustCoordToCell` calls `getLayerHeight` clipped: a bridge layer
    /// outside the bridge's footprint is ground, not the bridge plane's
    /// height (`reference/ea-W3DTerrainLogic.cpp:321-349`,
    /// `reference/ea-TerrainLogic.cpp:1671-1684`).
    #[test]
    fn a_bridge_layer_outside_the_bridge_uses_the_ground_height() {
        let data = GameData::default();
        let mut keys = NameKeyGenerator::default();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut random = Random::new(1);
        let height_map = WorldHeightMap {
            width: 20,
            height: 20,
            data: vec![0; 20 * 20],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let info = BridgeInfo {
            from: [0.0, 0.0, 10.0],
            to: [10.0, 10.0, 10.0],
            bridge_width: 10.0,
            from_left: [0.0, 0.0, 10.0],
            from_right: [10.0, 0.0, 10.0],
            to_left: [0.0, 10.0, 10.0],
            to_right: [10.0, 10.0, 10.0],
        };
        let mut bridge = Bridge::new(b"TestBridge".to_vec(), info);
        bridge.layer = 3;
        let mut list = ObjectList::default();
        list.bridges.push(bridge);
        let ctx = NewObjectContext {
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

        assert_eq!(
            adjust_coord_to_cell(&list, &ctx, [0, 0], true, 3).unwrap(),
            [5.0, 5.0, 10.0]
        );
        assert_eq!(
            adjust_coord_to_cell(&list, &ctx, [50, 50], true, 3).unwrap(),
            [505.0, 505.0, 0.0]
        );
    }
}
