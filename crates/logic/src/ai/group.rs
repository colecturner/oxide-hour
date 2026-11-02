// Based on EA's AIGroup.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIGroup`: orders to a team's members as one. Formations belong to a human
//! player's orders; a script's groups have none. Columns moving along a shared
//! ground path are not ported, and stop the map when a group would use one.

use super::moving::ai_move_to_position;
use super::{ai, layer_height, unsupported};
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{CommandSource, ModuleState};
use crate::object::{layer_for_destination, NewObjectContext, ObjectList, LAYER_GROUND};
use crate::partition::active_extent_hi;
use crate::pathfind::destination::adjust_destination_for_group;
use crate::pathfind::search::is_line_passable;
use crate::pathfind::{remove_goal, update_goal, PATHFIND_CELL_SIZE_F};
use crate::physics::is_doing_ground_movement;
use std::io;

/// `DISABLED_HELD`.
const DISABLED_HELD: u32 = 1 << 3;
/// `STD_WAYPOINT_CLAMP_MARGIN` and `STD_AIRCRAFT_EXTRA_MARGIN`, as integers.
const STD_WAYPOINT_CLAMP_MARGIN: i32 = (PATHFIND_CELL_SIZE_F * 4.0) as i32;
const STD_AIRCRAFT_EXTRA_MARGIN: f32 = PATHFIND_CELL_SIZE_F * 10.0;

fn ai_at(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

/// `AIGroup::add` of the members of a team: those with an AI, structures and
/// what is always selectable.
pub(crate) fn team_group(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> Vec<usize> {
    ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .filter(|&member| {
            let thing = &ctx.things.templates[list.objects[member].template];
            ai_at(list, member).is_some()
                || is_kind_of(thing, "STRUCTURE")
                || is_kind_of(thing, "ALWAYS_SELECTABLE")
        })
        .collect()
}

/// `getMinMaxAndCenter`: of members with an AI who are not held.
fn min_max_and_center(list: &ObjectList, group: &[usize]) -> ([f32; 2], [f32; 2], [f32; 3]) {
    let (mut min, mut max) = ([1e10f32; 2], [-1e10f32; 2]);
    let mut center = [0.0f32; 3];
    let mut count = 0;
    for &member in group {
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0 || ai_at(list, member).is_none() {
            continue;
        }
        for (sum, value) in center.iter_mut().zip(o.position) {
            *sum += value;
        }
        for axis in 0..2 {
            min[axis] = min[axis].min(o.position[axis]);
            max[axis] = max[axis].max(o.position[axis]);
        }
        count += 1;
    }
    (min, max, center.map(|v| v / count as f32))
}

/// `friend_computeGroundPath`, as far as whether a group would have a path:
/// spread out or on foot or wheels in numbers, or close enough together to
/// walk as one. Each member's goal is removed on the way.
fn wants_ground_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
) -> io::Result<bool> {
    let (min, max, group_center) = min_max_and_center(list, group);
    let data = ctx.ai_data;
    let sqr = |v: f32| v * v;
    let mut dist_sqr = 4.0 * sqr(data.distance_requires_group);
    let (mut infantry, mut vehicles) = (0, 0);
    let mut center_unit = None;
    let mut center_dist_sqr = dist_sqr * 10.0;
    for &member in group {
        remove_goal(list, ctx, member)?;
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0 || ai_at(list, member).is_none() {
            continue;
        }
        let thing = &ctx.things.templates[o.template];
        if is_kind_of(thing, "INFANTRY") {
            infantry += 1;
        } else if is_kind_of(thing, "VEHICLE") {
            if is_kind_of(thing, "AIRCRAFT") {
                continue;
            }
            vehicles += 1;
        } else {
            continue;
        }
        let (dx, dy) = (o.position[0] - pos[0], o.position[1] - pos[1]);
        dist_sqr = dist_sqr.min(dx * dx + dy * dy);
        let (dx, dy) = (
            o.position[0] - group_center[0],
            o.position[1] - group_center[1],
        );
        if center_unit.is_none() || dx * dx + dy * dy < center_dist_sqr {
            center_unit = Some(member);
            center_dist_sqr = dx * dx + dy * dy;
        }
    }
    let Some(center_unit) = center_unit else {
        return Ok(false);
    };
    let center = list.objects[center_unit].position;
    let (dx, dy) = (max[0] - min[0], max[1] - min[1]);
    if dx * dx + dy * dy > sqr(data.distance_requires_group) {
        dist_sqr = dx * dx + dy * dy;
    }
    if dist_sqr < sqr(data.min_distance_for_group) {
        return Ok(false);
    }
    if dist_sqr > sqr(data.distance_requires_group) || infantry > 6 || vehicles > 4 {
        return Ok(true);
    }
    // All on foot with an open line to the center are close enough.
    let mut passable = true;
    for &member in group {
        let o = &list.objects[member];
        if !is_kind_of(&ctx.things.templates[o.template], "INFANTRY") {
            continue;
        }
        if let Some(module) = ai_at(list, member) {
            let surfaces = ai(list, member, module).locomotor_set.valid_surfaces;
            if !is_line_passable(
                list, ctx, member, surfaces, o.layer, o.position, center, false, true,
            )? {
                passable = false;
            }
        }
    }
    Ok(passable)
}

/// `clampWaypointPosition`.
fn clamp_waypoint_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: &mut [f32; 3],
    margin: i32,
) {
    let hi = active_extent_hi(list.partition.active_boundary, ctx.terrain);
    let margin = margin as f32;
    let (lo, hi) = ([margin; 2], [hi[0] - margin, hi[1] - margin]);
    let inside = (lo[0]..=hi[0]).contains(&pos[0]) && (lo[1]..=hi[1]).contains(&pos[1]);
    if !inside {
        for axis in 0..2 {
            if pos[axis] > hi[axis] {
                pos[axis] = hi[axis];
            } else if pos[axis] < lo[axis] {
                pos[axis] = lo[axis];
            }
        }
        pos[2] = crate::terrain::ground_height(ctx.terrain, pos[0], pos[1]);
    }
}

/// `computeIndividualDestination`, not in a formation: the unit's offset from
/// the center, no more than six of its radii, at the group's destination.
fn compute_individual_destination(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    group_dest: [f32; 3],
    center: [f32; 3],
) -> io::Result<[f32; 3]> {
    let o = &list.objects[object];
    let (mut vx, mut vy) = (o.position[0] - center[0], o.position[1] - center[1]);
    let radius = bounding_circle_radius(&o.geometry);
    let length = (vx * vx + vy * vy).sqrt();
    let wanted = length.min(6.0 * radius);
    if length != 0.0 {
        vx = vx / length * wanted;
        vy = vy / length * wanted;
    }
    let layer = layer_for_destination(list, ctx, group_dest)?;
    let (x, y) = (group_dest[0] + vx, group_dest[1] + vy);
    let mut dest = [x, y, layer_height(list, ctx, x, y, layer)?];
    if let Some(module) = ai_at(list, object) {
        if is_doing_ground_movement(list, ctx, object, ai(list, object, module))? {
            adjust_destination_for_group(list, ctx, object, &mut dest, group_dest)?;
            update_goal(list, ctx, object, dest, LAYER_GROUND)?;
        }
    }
    Ok(dest)
}

/// `AIGroup::groupMoveToPosition` without a waypoint to add to: the nearest
/// to the destination first, each to its own place there. A script's group is
/// never told to tighten.
pub(crate) fn group_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    if wants_ground_path(list, ctx, group, pos)? {
        return Err(unsupported(
            "a group moving along a ground path is not ported",
        ));
    }
    let mut extra_margin = 0.0f32;
    for &member in group {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        if is_kind_of(thing, "PRODUCED_AT_HELIPAD") {
            extra_margin = extra_margin.max(o.geometry.major_radius);
        } else if is_kind_of(thing, "AIRCRAFT") {
            extra_margin = extra_margin.max(STD_AIRCRAFT_EXTRA_MARGIN);
        }
    }
    let mut goal = pos;
    let margin = (STD_WAYPOINT_CLAMP_MARGIN as f32 + extra_margin) as i32;
    clamp_waypoint_position(list, ctx, &mut goal, margin);
    let mut movers = Vec::new();
    for &member in group {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        if o.disabled_mask & DISABLED_HELD != 0
            || is_kind_of(thing, "IMMOBILE")
            || ai_at(list, member).is_none()
        {
            continue;
        }
        remove_goal(list, ctx, member)?;
        let o = &list.objects[member];
        let (dx, dy) = (o.position[0] - goal[0], o.position[1] - goal[1]);
        movers.push((dx * dx + dy * dy, member));
    }
    movers.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The nearest is the center each offset is measured from.
    let Some(center) = movers.first().map(|&(_, m)| list.objects[m].position) else {
        return Ok(());
    };
    for (_, member) in movers {
        let dest = compute_individual_destination(list, ctx, member, goal, center)?;
        let module = ai_at(list, member).expect("a mover has an AI");
        ai_move_to_position(list, ctx, member, module, dest, source)?;
    }
    Ok(())
}

/// `AIGroup::getCenter`: of those with an AI not held inside something.
pub(crate) fn group_center(list: &ObjectList, group: &[usize]) -> [f32; 3] {
    let mut sum = [0.0; 3];
    let mut count = 0;
    for &member in group {
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0 || ai_at(list, member).is_none() {
            continue;
        }
        for (s, v) in sum.iter_mut().zip(o.position) {
            *s += v;
        }
        count += 1;
    }
    if count == 0 {
        return group
            .first()
            .map_or([0.0; 3], |&member| list.objects[member].position);
    }
    sum.map(|v| v / count as f32)
}

/// `AIGroup::recompute`'s speed: the slowest of those that can move, leaving
/// out any slowed by damage, who fall out of formation.
pub(crate) fn group_speed(list: &ObjectList, ctx: &NewObjectContext<'_>, group: &[usize]) -> f32 {
    let mut speed = 9_999_999_999.9f32;
    for &member in group {
        let o = &list.objects[member];
        if is_kind_of(&ctx.things.templates[o.template], "IMMOBILE")
            || o.disabled_mask & DISABLED_HELD != 0
        {
            continue;
        }
        let Some(module) = ai_at(list, member) else {
            continue;
        };
        let max = super::locomotion::current_locomotor_speed(list, ctx, member, module);
        let damage = crate::body::damage_state(list, member);
        if speed > max && damage < ctx.minefield.movement_penalty_damage_state {
            speed = max;
        }
    }
    speed
}
