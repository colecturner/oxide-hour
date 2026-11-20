// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The searches the AI's move states ask for: `Pathfinder::findPath`,
//! `findClosestPath` and `patchPath` (AIPathfind.cpp).

use super::*;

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
pub(super) const COST_TO_DISTANCE_FACTOR_SQR: f32 = (1.0 / 10.0) * (1.0 / 10.0);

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
pub(super) const PATCH_CELL_LIMIT: i32 = 2000;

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
pub(super) fn sqr_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}
