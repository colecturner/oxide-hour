// Based on EA's AIPathfind.cpp and .h, AIUpdate.cpp and Object.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Where a unit may end a move: the cells around a destination it can
//! claim (`checkDestination`), and the search outward from the
//! destination for the nearest such cell in the unit's zone
//! (`adjustToPossibleDestination`).
use super::{ai_module, radius_and_center, unsupported, CellFlags, CellType, PATHFIND_CELL_SIZE_F};
use crate::contain::relationship;
use crate::module::{AiState, ModuleState};
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::partition::real_to_int_floor;
use crate::physics::DISABLED_UNMANNED;
use crate::player::Relationship;
use crate::terrain::ground_height;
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
        let v = real_to_int_floor(pos[axis] / PATHFIND_CELL_SIZE_F);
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

/// `Pathfinder::adjustCoordToCell` on the ground layer: the middle of the
/// cell, or near its corner, on the ground.
pub(crate) fn adjust_coord_to_cell(
    ctx: &NewObjectContext<'_>,
    cell: [i32; 2],
    center: bool,
) -> [f32; 3] {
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
    [x, y, ground_height(ctx.terrain, x, y)]
}

/// `Object::canCrushOrSquish(TEST_CRUSH_OR_SQUISH)`, as far as it is
/// ported: an unmanned vehicle, an ally or an object that crushes
/// nothing cannot.
fn can_crush_or_squish(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    let o = &list.objects[object];
    if o.disabled_mask & DISABLED_UNMANNED != 0
        || relationship(list, ctx, object, other) == Relationship::Allies
        || ctx.things.templates[o.template].crusher_level == 0
    {
        return Ok(false);
    }
    Err(unsupported(
        "whether a crusher can crush or squish a unit is not ported",
    ))
}

/// `Pathfinder::checkDestination` on the ground layer: whether the unit
/// can claim the cells around one. An aircraft that adjusts its
/// destination minds only other aircraft's goals; others need cells on
/// the map, passable, and not an ally's goal, nor an enemy's it stands
/// on, unless it can crush the enemy. The AI's ignored obstacle is never
/// set as a game starts.
pub fn check_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    cell: [i32; 2],
    radius: i32,
    center: bool,
) -> io::Result<bool> {
    let above = radius + i32::from(center);
    let id = list.objects[object].id;
    let check_for_aircraft =
        ai(list, object).is_some_and(|ai| is_aircraft_that_adjusts_destination(ctx, ai));
    for i in cell[0] - radius..cell[0] + above {
        for j in cell[1] - radius..cell[1] + above {
            let Some(c) = list.pathfinder.cell(i, j) else {
                return Ok(false);
            };
            if check_for_aircraft {
                if !c.aircraft_goal || c.info.is_some_and(|info| info.goal_aircraft == id) {
                    continue;
                }
                return Ok(false);
            }
            if c.kind == CellType::Obstacle || is_impassable(c.kind) {
                return Ok(false);
            }
            if c.flags == CellFlags::NoUnits {
                continue;
            }
            let goal = c.goal_unit();
            if goal == id || goal == INVALID_ID {
                continue;
            }
            let Some(unit) = list.find(goal) else {
                continue;
            };
            if relationship(list, ctx, object, unit) == Relationship::Allies {
                return Ok(false);
            }
            if c.flags == CellFlags::UnitPresentFixed
                && !can_crush_or_squish(list, ctx, object, unit)?
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The zones must be known to compare them.
fn known_zones(list: &ObjectList) -> io::Result<()> {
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

/// `Pathfinder::checkForPossible` on the ground layer: a passable cell in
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
    dest: &mut [f32; 3],
    starting_in_obstacle: bool,
) -> bool {
    let Some(goal) = list.pathfinder.cell(cell[0], cell[1]) else {
        return false;
    };
    if is_impassable(goal.kind) {
        return false;
    }
    let zones = &list.pathfinder.zones;
    let mut zone = zones.effective_zone(surfaces, crusher, goal.zone);
    if starting_in_obstacle {
        zone = zones.effective_terrain_zone(zone);
    }
    if zone != from_zone {
        return false;
    }
    *dest = adjust_coord_to_cell(ctx, cell, center);
    true
}

/// `Pathfinder::adjustToPossibleDestination` on the ground layer: the
/// destination stands if the unit can claim it and it is in the unit's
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
    let pathfinder = &list.pathfinder;
    let goal = *pathfinder
        .cell(goal_cell[0], goal_cell[1])
        .expect("a clipped cell");
    let (start, _) = world_to_cell(list, o.position);
    let Some(parent) = pathfinder.cell(start[0], start[1]) else {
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
    if zone1 == zone2 && check_destination(list, ctx, object, goal_cell, radius, center)? {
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
                    dest,
                    is_obstacle,
                );
                if possible && check_destination(list, ctx, object, [i, j], radius, center)? {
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
