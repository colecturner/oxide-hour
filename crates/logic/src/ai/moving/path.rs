// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Paths for a unit: `doPathfind` as the pathfinder's queue reaches it,
//! `computePath`, `computeQuickPath`, `destroyPath`, and allies moved off the
//! path (`moveAllies`, `moveAlliesAwayFromDestination`) (AIUpdate.cpp,
//! AIPathfind.cpp).

use super::*;

/// `AIUpdateInterface::doPathfind`, as the pathfinder's queue reaches
/// the unit: a unit still waiting computes its path to the destination
/// it asked for (no safe, approach or attack path is ever asked for),
/// claims the path's end if that is its final goal and it moves on the
/// ground, waits again if it is to queue later, and otherwise wakes. An
/// attack path settled claims its end and stays one; otherwise it paths
/// near the victim, which it now ignores as an obstacle.
pub(crate) fn do_pathfind(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if !ai(list, object, module).waiting_for_path {
        return Ok(());
    }
    ai_mut(list, object, module).waiting_for_path = false;
    if ai(list, object, module).is_safe_path {
        destroy_path(list, object, module);
        let [first, second] = ai(list, object, module).repulsors;
        let mut pos1 = [-1000.0, -1000.0, 0.0];
        if let Some(repulsor) = list.find(first) {
            pos1 = list.objects[repulsor].position;
        }
        let mut pos2 = pos1;
        if let Some(repulsor) = list.find(second) {
            pos2 = list.objects[repulsor].position;
        }
        let radius = list.objects[object].vision_range + ctx.ai_data.repulsed_distance;
        let path = crate::pathfind::search::find_safe_path(list, ctx, object, pos1, pos2, radius)?;
        ai_mut(list, object, module).path = path;
        return Ok(());
    }
    let state = ai(list, object, module);
    if state.is_approach_path && !is_doing_ground_movement(list, ctx, object, state)? {
        ai_mut(list, object, module).is_approach_path = false;
    }
    if ai(list, object, module).is_approach_path {
        destroy_path(list, object, module);
        let state = ai(list, object, module);
        let (surfaces, downhill, blocked) = (
            state.locomotor_set.valid_surfaces,
            state.locomotor_set.downhill_only,
            state.is_blocked_and_stuck,
        );
        let mut to = state.requested_destination;
        let pos = list.objects[object].position;
        let path = crate::pathfind::search::find_closest_path(
            list, ctx, object, surfaces, downhill, pos, &mut to, blocked, 0.2,
        )?;
        let state = ai_mut(list, object, module);
        state.requested_destination = to;
        state.path = path;
        let state = ai(list, object, module);
        if is_doing_ground_movement(list, ctx, object, state)? {
            if let Some(path) = &state.path {
                let last = &path.nodes[path.last().expect("a node")];
                let (position, layer) = (last.position, last.layer);
                update_goal(list, ctx, object, position, layer)?;
            }
        }
        return Ok(());
    }
    let mut destination = ai(list, object, module).requested_destination;
    if ai(list, object, module).is_attack_path {
        let requested = ai(list, object, module).requested_victim;
        let victim = list.find(requested);
        if crate::ai::chase::compute_attack_path(list, ctx, object, module, victim, destination)? {
            if let Some(path) = &ai(list, object, module).path {
                let last = &path.nodes[path.last().expect("a node")];
                let (position, layer) = (last.position, last.layer);
                update_goal(list, ctx, object, position, layer)?;
            }
            // `computeAttackPath` destroyed the old path, which cleared the
            // flag; the new one is an attack path (`ea-AIUpdate.cpp:441-453`).
            ai_mut(list, object, module).is_attack_path = true;
            return Ok(());
        }
        ai_mut(list, object, module).is_attack_path = false;
        if let Some(victim) = victim {
            destination = list.objects[victim].position;
            adjust_to_possible_destination(list, ctx, object, &mut destination)?;
            let state = ai_mut(list, object, module);
            state.requested_destination = destination;
            state.ignore_obstacle = requested;
        }
    }
    compute_path(list, ctx, object, module, destination)?;
    let state = ai(list, object, module);
    if state.is_final_goal && is_doing_ground_movement(list, ctx, object, state)? {
        if let Some(path) = &state.path {
            let last = &path.nodes[path.last().expect("a node")];
            let (position, layer) = (last.position, last.layer);
            update_goal(list, ctx, object, position, layer)?;
        }
    }
    let state = ai_mut(list, object, module);
    if state.queue_for_path_frame > ctx.frame {
        state.waiting_for_path = true;
    }
    if !state.waiting_for_path {
        wake_up_now(list, ctx, object, module);
    }
    Ok(())
}

/// `AIUpdateInterface::computePath` on the ground: the old path goes
/// (unless the unit is blocked and stuck, whose path is patched), and the
/// pathfinder finds a path to a
/// destination the unit can stand on. An ultra-accurate locomotor ends
/// the path exactly at the destination. The locomotor heads along the
/// path, and allies blocking it are moved out of the way. A unit that
/// flies, or one off the map going off it, cannot search and takes a
/// straight path ([`compute_quick_path`]); one going part of the way in a clear line takes
/// one too ([`compute_quick_path`]), as does a unit leaving its factory through other units takes one
/// ([`compute_quick_path`]), moving allies away along it. A unit with
/// no path takes the closest one, its requested destination moving to
/// that path's end, and tries again later. The pathfinder ignores the
/// unit's ignored obstacle for the search. A stuck unit whose patch fails
/// gives up its old path, waits a second for another, snaps its final
/// position and clears the blocking.
pub(in crate::ai) fn compute_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> io::Result<()> {
    if !ai(list, object, module).is_blocked_and_stuck {
        destroy_path(list, object, module);
    }
    let state = ai(list, object, module);
    let surfaces = state.locomotor_set.valid_surfaces;
    if surfaces & surface!("AIR") != 0 && !is_doing_ground_movement(list, ctx, object, state)? {
        return compute_quick_path(list, ctx, object, module, destination);
    }
    ai_mut(list, object, module).retry_path = false;
    let hi = maximum_pathfind_extent(ctx);
    let inside = |p: [f32; 3]| 0.0 < p[0] && p[0] < hi[0] && 0.0 < p[1] && p[1] < hi[1];
    let pos = list.objects[object].position;
    if !inside(destination) && !inside(pos) {
        return compute_quick_path(list, ctx, object, module, destination);
    }
    let state = ai(list, object, module);
    let exiting = matches!(
        &state.machine.as_ref().expect("a machine").state,
        AiStateId::FollowPath(FollowPathState {
            exit_production: true,
            ..
        })
    );
    if exiting && state.can_path_through_units {
        // The special case of exiting a factory: a quick path, the allies
        // on its line moved away, no more pathing through units, and the
        // goal set to the destination (from the AI, as given).
        compute_quick_path(list, ctx, object, module, destination)?;
        move_allies_away_from_destination(list, ctx, object, module, destination)?;
        ai_mut(list, object, module).can_path_through_units = false;
        machine(list, object, module).goal_position = destination;
        return Ok(());
    }
    // Pathfinder::setIgnoreObstacleID, for this search alone.
    list.pathfinder.ignore_obstacle = state.ignore_obstacle;
    let state = ai(list, object, module);
    if !state.is_final_goal
        && is_line_passable(
            list,
            ctx,
            object,
            surfaces,
            list.objects[object].layer,
            pos,
            destination,
            false,
            true,
        )?
    {
        // As in the original, the ignored obstacle stays set.
        return compute_quick_path(list, ctx, object, module, destination);
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let crusher = thing.crusher_level > 0;
    let mut new_path = None;
    let destination_layer = layer_for_destination(list, ctx, destination)?;
    if valid_movement_position(list, crusher, destination_layer, surfaces, destination) {
        let state = ai(list, object, module);
        let downhill = state.locomotor_set.downhill_only;
        if state.is_blocked_and_stuck {
            let old_path = state.path.clone();
            new_path = match &old_path {
                Some(old_path) => {
                    patch_path(list, ctx, object, surfaces, downhill, old_path, true)?
                }
                None => None,
            };
        } else {
            new_path = find_path(list, ctx, object, surfaces, downhill, pos, destination)?;
        }
    }
    if new_path.is_none() && ai(list, object, module).path.is_none() {
        // The destination is the requested one, moved to the cell
        // nearest it the unit can reach.
        let state = ai(list, object, module);
        let (downhill, blocked) = (
            state.locomotor_set.downhill_only,
            state.is_blocked_and_stuck,
        );
        let mut to = destination;
        new_path = find_closest_path(
            list, ctx, object, surfaces, downhill, pos, &mut to, blocked, 0.0,
        )?;
        let state = ai_mut(list, object, module);
        state.requested_destination = to;
        state.retry_path = true;
    }
    list.pathfinder.ignore_obstacle = INVALID_ID;
    if let Some(mut path) = new_path {
        let state = ai(list, object, module);
        let ultra_accurate = state
            .current_locomotor
            .is_some_and(|c| state.locomotor_set.locomotors[c].flags & ULTRA_ACCURATE != 0);
        if ultra_accurate {
            path.update_last_node(destination, layer_for_destination(list, ctx, destination)?);
        }
        let no_collide = kind_of!(thing, "NO_COLLIDE");
        let state = ai_mut(list, object, module);
        state.path = Some(path);
        state.locomotor_goal = LocomotorGoalType::PositionOnPath;
        if !no_collide {
            move_allies(list, ctx, object, module)?;
        }
    } else if ai(list, object, module).path.is_some()
        && ai(list, object, module).is_blocked_and_stuck
    {
        // Keep using the old path: give it up, wait a second for another,
        // snap the final position and stop.
        let goal = list.objects[object].position;
        destroy_path(list, object, module);
        ai_mut(list, object, module).queue_for_path_frame = ctx.frame + LOGICFRAMES_PER_SECOND;
        // `setFinalPosition` keeps the snapped position, which the move
        // states have no field for yet.
        snap_position(list, ctx, object, goal)?;
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
    }
    let state = ai_mut(list, object, module);
    state.path_timestamp = ctx.frame;
    state.blocked_frames = 0;
    state.is_blocked_and_stuck = false;
    Ok(())
}

/// `AIUpdateInterface::computeQuickPath`: a path already ending within
/// half a unit of the destination (only a blocked and stuck unit keeps
/// one) stays; otherwise the unit goes straight there, from where it
/// stands at the destination's height (on its layer) to the destination
/// on the ground layer (an aircraft's path is not ported). The path's
/// time is now, and the unit is no longer blocked.
pub(super) fn compute_quick_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> io::Result<()> {
    if let Some(path) = &ai(list, object, module).path {
        if let Some(last) = path.last() {
            let node = &path.nodes[last];
            if node.next_optimized.is_none() {
                let d = [0, 1, 2].map(|i| destination[i] - node.position[i]);
                if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 0.25 {
                    return Ok(());
                }
            }
        }
    }
    destroy_path(list, object, module);
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if kind_of!(thing, "AIRCRAFT") && !kind_of!(thing, "PROJECTILE") {
        let state = ai(list, object, module);
        let wings = state.current_locomotor.is_some_and(|c| {
            let locomotor = &state.locomotor_set.locomotors[c];
            APPEARANCE_NAMES[ctx.locomotors.templates[&locomotor.template].appearance] == "WINGS"
        });
        let path = crate::pathfind::search::aircraft_path(list, ctx, object, wings, destination)?;
        crate::trace_obj!(
            ctx.frame,
            list.objects[object].id,
            "aircraft path to {destination:?} nodes {:?}",
            std::iter::successors(path.head, |&i| path.nodes[i].next)
                .map(|i| path.nodes[i].position)
                .collect::<Vec<_>>()
        );
        let state = ai_mut(list, object, module);
        state.path = Some(path);
        state.path_timestamp = ctx.frame;
        state.blocked_frames = 0;
        state.is_blocked_and_stuck = false;
        return Ok(());
    }
    let mut path = Path {
        cpop_countdown: crate::pathfind::path::MAX_CPOP,
        ..Path::default()
    };
    path.prepend_node(destination, crate::object::LAYER_GROUND);
    let pos = [o.position[0], o.position[1], destination[2]];
    path.prepend_node(pos, o.layer);
    let first = path.first().expect("a node");
    let next = path.nodes[first].next;
    path.set_next_optimized(first, next);
    let state = ai_mut(list, object, module);
    state.path = Some(path);
    state.path_timestamp = ctx.frame;
    state.blocked_frames = 0;
    state.is_blocked_and_stuck = false;
    Ok(())
}

/// `Pathfinder::moveAlliesAwayFromDestination`: along the line of cells
/// from the unit to the destination (on the ground; another layer is not
/// ported), an idle ally standing there, other than the unit and the one
/// it ignores, not busy nor using an ability, moves away from the unit.
pub(super) fn move_allies_away_from_destination(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> io::Result<()> {
    let o = &list.objects[object];
    let mut layer = o.layer;
    if layer == LAYER_GROUND {
        layer = layer_for_destination(list, ctx, destination)?;
    }
    let id = o.id;
    let ignore = ai(list, object, module).ignore_obstacle;
    let cells = crate::pathfind::search::line_cells(list, o.position, destination)?;
    for [x, y] in cells {
        let cell = list
            .pathfinder
            .cell_on(layer, x, y)
            .expect("a cell on the line");
        let pos_unit = cell.info.map_or(INVALID_ID, |info| info.pos_unit);
        if pos_unit == INVALID_ID || pos_unit == id || pos_unit == ignore {
            continue;
        }
        let Some(other) = list.find(pos_unit) else {
            continue;
        };
        if relationship(list, ctx, object, other) != Relationship::Allies {
            continue;
        }
        let Some(m) = ai_module(list, other) else {
            continue;
        };
        if ai(list, other, m).is_moving() {
            continue;
        }
        if ai(list, other, m).is_busy()
            || list.objects[other].status & OBJECT_STATUS_IS_USING_ABILITY != 0
        {
            continue;
        }
        ai_move_away_from_unit(list, ctx, other, m, object)?;
    }
    Ok(())
}

/// `AIUpdateInterface::isMovingAwayFrom`: in its temporary state, away
/// from this unit.
pub(crate) fn is_moving_away_from(state: &crate::module::AiState, id: ObjectId) -> bool {
    // Only `AI_MOVE_OUT_OF_THE_WAY` counts, not a temporary move, busy
    // or exit-production path (`ea-AIUpdate.cpp:3180-3188`).
    state.machine.as_ref().is_some_and(|m| {
        m.temporary
            .as_ref()
            .is_some_and(|t| !t.is_move_to && !t.busy && t.follow.is_none())
    }) && state.move_out_of_way.contains(&id)
}

/// The source of commands the AI gives its own units.
pub(super) fn source_ai() -> CommandSource {
    CommandSource::Ai
}

/// `AIUpdateInterface::destroyPath`, its goal cleared through the virtual
/// `setLocomotorGoalNone` (a jet taking off flies on ahead). The path it
/// had is no longer an attack path (`ea-AIUpdate.cpp:2025-2036`), so an
/// approach left without one stops again as soon as it can fire.
pub(crate) fn destroy_path(list: &mut ObjectList, object: usize, module: usize) {
    clear_path(ai_mut(list, object, module));
    crate::ai::jet::set_locomotor_goal_none(list, object, module);
}

/// [`destroy_path`] of an object being destroyed, whose goal no longer
/// matters.
pub(crate) fn clear_path(state: &mut crate::module::AiState) {
    state.path = None;
    state.waiting_for_path = false;
    state.is_attack_path = false;
    state.locomotor_goal = LocomotorGoalType::None;
}

/// `Pathfinder::moveAllies`: only for a path blocked by allies (or any
/// dozer's or harvester's), and not over two calls deep, the allies
/// standing on the cells around its nodes, from the end back to before
/// the first, move out of the way: not infantry by infantry, nor vehicles
/// by infantry unless the path is blocked, nor the one it ignores, nor
/// allies moving, attacking, busy or using an ability.
pub(in crate::ai) fn move_allies(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let path: Path = ai(list, object, module).path.clone().expect("a path");
    if !kind_of!(thing, "DOZER") && !kind_of!(thing, "HARVESTER") && !path.blocked_by_ally {
        return Ok(());
    }
    list.pathfinder.move_allies_depth += 1;
    let result = if list.pathfinder.move_allies_depth > 2 {
        Ok(())
    } else {
        move_allies_on_path(list, ctx, object, module, &path)
    };
    list.pathfinder.move_allies_depth -= 1;
    result
}

pub(super) fn move_allies_on_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: &Path,
) -> io::Result<()> {
    let o = &list.objects[object];
    let id = o.id;
    let thing = &ctx.things.templates[o.template];
    let ignore = ai(list, object, module).ignore_obstacle;
    let (radius, center) = radius_and_center(&o.geometry);
    let above = radius + i32::from(center);
    let infantry = kind_of!(thing, "INFANTRY");
    let mut node = path.last();
    while let Some(n) = node {
        if Some(n) == path.first() {
            break;
        }
        let (cell, _) = world_to_cell(list, path.nodes[n].position);
        for i in cell[0] - radius..cell[0] + above {
            for j in cell[1] - radius..cell[1] + above {
                let Some(c) = list.pathfinder.cell_on(path.nodes[n].layer, i, j) else {
                    continue;
                };
                let pos_unit = c.info.map_or(INVALID_ID, |info| info.pos_unit);
                if pos_unit == INVALID_ID || pos_unit == id || pos_unit == ignore {
                    continue;
                }
                let Some(other) = list.find(pos_unit) else {
                    continue;
                };
                if relationship(list, ctx, object, other) != Relationship::Allies {
                    continue;
                }
                let them = &ctx.things.templates[list.objects[other].template];
                if infantry && kind_of!(them, "INFANTRY") {
                    continue;
                }
                if infantry && !path.blocked_by_ally {
                    continue;
                }
                let Some(their_module) = ai_module(list, other) else {
                    continue;
                };
                let theirs = ai(list, other, their_module);
                // Zero Hour leaves alone allies that are attacking (8/14/2003),
                // using an ability or busy (Patch 1.01's Black Lotus fix).
                if theirs.is_moving()
                    || crate::ai::mood::is_in_attack_state(list, other, their_module)
                    || list.objects[other].status & OBJECT_STATUS_IS_USING_ABILITY != 0
                    || ai(list, other, their_module).is_busy()
                {
                    continue;
                }
                ai_move_away_from_unit(list, ctx, other, their_module, object)?;
            }
        }
        node = path.nodes[n].prev;
    }
    Ok(())
}
