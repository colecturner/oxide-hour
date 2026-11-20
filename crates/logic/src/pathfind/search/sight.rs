// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Lines past obstacles and tall buildings: `isAttackViewBlockedByObstacle`
//! and `isViewBlockedByObstacle`, and `getAircraftPath`, the straight path
//! an aircraft flies, jogging around tall buildings (AIPathfind.cpp).

use super::*;

/// `getSlaverID`.
pub(super) fn slaver_id(list: &ObjectList, object: usize) -> ObjectId {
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
pub(super) fn normal_radial_offset(
    from: [f32; 3],
    to: [f32; 3],
    at: [f32; 3],
    radius: f32,
) -> [f32; 3] {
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
pub(super) fn segment_intersects_tall_building(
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
pub(super) fn circle_clips_tall_building(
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
pub(super) fn building_to_not_path_around(list: &ObjectList, object: usize) -> ObjectId {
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
        cpop_countdown: crate::pathfind::path::MAX_CPOP,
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
