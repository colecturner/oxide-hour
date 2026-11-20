// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Pathfinder::checkForMovement`: whether a unit may enter a cell, given
//! the units standing or moving in it, and `validMovementPosition` for one
//! cell (AIPathfind.cpp).

use super::*;

/// `costToGoal` between two cells' places: ten a cell along the longer
/// axis, five along the shorter.
#[inline]
pub(super) fn cost_to_goal_xy([x, y]: [i32; 2], [gx, gy]: [i32; 2]) -> u32 {
    let (dx, dy) = ((x - gx).unsigned_abs(), (y - gy).unsigned_abs());
    if dx > dy {
        COST_ORTHOGONAL * dx + (COST_ORTHOGONAL * dy) / 2
    } else {
        COST_ORTHOGONAL * dy + (COST_ORTHOGONAL * dx) / 2
    }
}

/// `AIUpdateInterface::getIgnoredObstacleID` of a unit's AI.
pub(super) fn ignored_obstacle(list: &ObjectList, object: usize) -> ObjectId {
    ai_module(list, object).map_or(INVALID_ID, |m| {
        match &list.objects[object].modules[m].state {
            crate::module::ModuleState::Ai(ai) => ai.ignore_obstacle,
            _ => INVALID_ID,
        }
    })
}

/// `AIUpdateInterface::canPathThroughUnits` of a unit's AI.
pub(super) fn ai_can_path_through_units(list: &ObjectList, object: usize) -> bool {
    ai_module(list, object).is_some_and(|m| match &list.objects[object].modules[m].state {
        crate::module::ModuleState::Ai(ai) => ai.can_path_through_units,
        _ => false,
    })
}

/// `Pathfinder::validMovementPosition` from one cell to another on the
/// ground layer: the cells of the obstacle the pathfinder ignores may
/// be crossed, and a crusher crosses fences; otherwise the cell's type
/// must take one of the surfaces.
pub(super) fn valid_movement_cell(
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
pub(super) fn check_for_movement(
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
pub(super) fn search_check_for_movement(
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
    list.pathfinder.cells[at].movement = crate::pathfind::MovementSlot {
        stamp: generation,
        passes,
        line: LINE_UNKNOWN,
        movement: *out,
    };
    passes
}
