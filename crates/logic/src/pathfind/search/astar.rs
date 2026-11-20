// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The cell A* search the path searches share: `internalFindPath`,
//! `examineNeighboringCells`, and `buildActualPath`, which builds the path
//! back from the goal (AIPathfind.cpp).

use super::*;

/// `Pathfinder::checkChangeLayers`: a cell leading onto or off a layer
/// opens the cell at its place on the other, at the same cost, its next
/// step in the search.
pub(super) fn check_change_layers(pf: &mut Pathfinder, parent: usize) {
    let connect = pf.c(parent).connect_layer;
    if connect == LAYER_INVALID {
        return;
    }
    let [x, y] = pf.xy(parent);
    let Some(new) = pf.on(connect, x, y) else {
        return;
    };
    if pf.on_list(new) || !pf.allocate(new) {
        return;
    }
    pf.set_parent(new, parent);
    let (cost, total) = (pf.info(parent).cost_so_far, pf.info(parent).total_cost);
    let info = pf.info_mut(new);
    info.cost_so_far = cost;
    info.total_cost = total;
    pf.put_on_sorted_open_list(new);
}

/// `Pathfinder::prependCells`: from the goal back to the start, a node
/// in each cell (its middle or corner, on its layer) whose block is
/// marked passable; a step onto or off a cliff cannot be optimized past,
/// and a step between layers gives the node after it the layer above the
/// ground. The start's cell gets a node only when it is the goal; the
/// unit's own position heads the path.
pub(super) fn prepend_cells(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    path: &mut Path,
    from: [f32; 3],
    goal: usize,
    center: bool,
) -> io::Result<()> {
    let pf = &list.pathfinder;
    let goal_null = pf.parent_of(goal).is_none();
    let (mut cell, mut prev): (usize, Option<usize>) = (goal, None);
    while let Some(parent) = list.pathfinder.parent_of(cell) {
        let pf = &mut list.pathfinder;
        let [x, y] = pf.xy(cell);
        let layer = pf.layer_of(cell);
        pf.set_passable(x, y, true);
        if let Some(p) = prev.filter(|&p| pf.xy(p) == [x, y]) {
            // Transitioning layers.
            let node_layer = if layer == LAYER_GROUND {
                pf.layer_of(p)
            } else {
                layer
            };
            let head = path.first().expect("a node");
            path.nodes[head].layer = node_layer;
            cell = parent;
            continue;
        }
        let mut can_optimize = true;
        let kind = pf.c(cell).kind;
        let prev_kind = prev.map(|p| pf.c(p).kind);
        if kind == CellType::Cliff {
            if prev_kind.is_some_and(|k| k != CellType::Cliff) {
                if let Some(head) = path.first() {
                    path.nodes[head].can_optimize = false;
                }
            }
        } else if prev_kind == Some(CellType::Cliff) {
            can_optimize = false;
        }
        let pos = adjust_coord_to_cell(list, ctx, [x, y], center, layer)?;
        path.prepend_node(pos, layer);
        let head = path.first().expect("a node");
        path.nodes[head].can_optimize = can_optimize;
        let pf = &mut list.pathfinder;
        if pf.is_blocked_by_ally(cell) {
            path.blocked_by_ally = true;
        }
        if let Some(p) = prev {
            pf.info_mut(p).path_parent = Link::NONE;
        }
        prev = Some(cell);
        cell = parent;
    }
    let pf = &mut list.pathfinder;
    // A start reached through a dangling parent has no info, whose place
    // retail would crash reading: the community build ends the path at
    // the cell before it and switches to the crash-fixed pathfinding
    // (community `AIPathfind.cpp:5311-5339`).
    let switch = !pf.failover.use_fixed && pf.c(cell).info.is_none();
    if switch {
        cell = prev.unwrap_or(cell);
    }
    let [x, y] = pf.xy(cell);
    let layer = pf.layer_of(cell);
    pf.set_passable(x, y, true);
    if goal_null {
        let pos = adjust_coord_to_cell(list, ctx, [x, y], center, layer)?;
        path.prepend_node(pos, layer);
    }
    let head = path.nodes[path.first().expect("a node")].position;
    if from[0] != head[0] || from[1] != head[1] {
        path.prepend_node(from, layer);
    }
    if switch {
        list.pathfinder.switch_to_fixed();
    }
    Ok(())
}

/// `Pathfinder::internalFindPath`: an A* search over the cells from the
/// unit's (on its layer) to the destination's (on the layer there), which the unit
/// must be able to claim, reach in its zone (as terrain, from inside an
/// obstacle) and stand on. A unit off the cells its surfaces cross
/// tunnels out, ignoring them until it reaches one it can stand on.
pub(super) fn internal_find_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    downhill_only: bool,
    from: [f32; 3],
    raw_to: [f32; 3],
) -> io::Result<Option<Path>> {
    let o = &list.objects[object];
    let (radius, center) = radius_and_center(&o.geometry);
    let player = controlling_player(list, ctx, object);
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher: ctx.things.templates[o.template].crusher_level > 0,
        is_human: ctx.players.players[player].player_type != PlayerType::Computer,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    if raw_to[0] == 0.0 && raw_to[1] == 0.0 {
        return Ok(None);
    }
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    // The start cell is the clipped start's; the start's validity and
    // the path are the start as given.
    let (clip_from, mut to) = clip(list, from, raw_to);
    if !center {
        to[0] += PATHFIND_CELL_SIZE_F / 2.0;
        to[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    list.pathfinder.is_tunneling = false;
    let (cell, overflow) = world_to_cell(list, to);
    if overflow {
        return Ok(None);
    }
    let destination_layer = layer_for_destination(list, ctx, to)?;
    if !check_destination(list, ctx, object, cell, destination_layer, radius, center)? {
        return Ok(None);
    }
    let (start, _) = world_to_cell(list, clip_from);
    let layer = list.objects[object].layer;
    let pf = &mut list.pathfinder;
    let goal = pf
        .on(destination_layer, cell[0], cell[1])
        .expect("a cell on the map");
    let parent = pf.on(layer, start[0], start[1]).expect("a clipped cell");
    if !pf.allocate(goal) {
        return Ok(None);
    }
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(None);
    }
    pf.is_tunneling = pf.c(parent).kind == CellType::Obstacle;
    let zones = &pf.zones;
    let mut zone1 = zones.effective_zone(surfaces, s.crusher, pf.c(parent).zone);
    let mut zone2 = zones.effective_zone(surfaces, s.crusher, pf.c(goal).zone);
    if (layer == LAYER_WALL && zone1 == 0) || (destination_layer == LAYER_WALL && zone2 == 0) {
        // Retail returns here without releasing either cell, whose infos
        // stay out of the pool; the crash-fixed pathfinding releases them.
        if pf.failover.use_fixed {
            pf.release(goal);
            pf.release(parent);
        }
        return Ok(None);
    }
    // Into or out of a building, its terrain's zones.
    if is_obstacle_present(pf.c(goal), pf.ignore_obstacle, pf.failover.use_fixed) || pf.is_tunneling
    {
        zone2 = zones.effective_zone(surfaces, s.crusher, zones.effective_terrain_zone(zone2));
        zone1 = zones.effective_zone(surfaces, s.crusher, zones.effective_terrain_zone(zone1));
    }
    if zone1 != zone2 {
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    if !valid_movement_position(list, s.crusher, destination_layer, surfaces, to) {
        let pf = &mut list.pathfinder;
        pf.is_tunneling = false;
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    if !valid_movement_position(list, s.crusher, layer, surfaces, from) {
        list.pathfinder.is_tunneling = true;
    }
    let pf = &mut list.pathfinder;
    pf.start_pathfind(parent, Some(goal));
    pf.open_with(parent);
    pf.closed_list = None;
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        if parent == goal {
            list.pathfinder.is_tunneling = false;
            let path = build_actual_path(list, ctx, object, surfaces, from, goal, center, false)?;
            list.pathfinder.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        examine_neighboring_cells(list, ctx, &s, downhill_only, parent, Some(goal), start, 0)?;
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.end_search(last_parent, goal);
    Ok(None)
}

/// `Pathfinder::examineNeighboringCells` toward a goal: first the cells
/// in a straight line to the goal (`examineCellsCallback`), each opened
/// as a step from the one before while the way is clear; then the eight
/// neighbors, a diagonal only beside an open orthogonal one. A neighbor
/// costs more for each turn, for a pinch, a cliff no higher than a
/// cell, allies standing in it or moving near the start, a block not
/// marked passable, or an obstacle. With no goal, no line is tried and
/// no cost remains. The count of cells newly given infos.
#[allow(clippy::too_many_arguments)]
pub(super) fn examine_neighboring_cells(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    downhill_only: bool,
    parent: usize,
    goal: Option<usize>,
    start: [i32; 2],
    attack_distance: i32,
) -> io::Result<i32> {
    let thing = &ctx.things.templates[list.objects[s.object].template];
    let can_path_through_units = ai_can_path_through_units(list, s.object);
    let parent_layer = list.pathfinder.layer_of(parent);
    if let Some(goal) =
        goal.filter(|_| attack_distance == 0 && !list.pathfinder.is_tunneling && !downhill_only)
    {
        let (from, to) = (list.pathfinder.xy(parent), list.pathfinder.xy(goal));
        // The line's cells are visited in order; each is examined as the
        // callback would, the search's lists changing as it goes.
        let mut line = LineWalk::new(from, to);
        // Whether this generation's line verdicts may be read, asked as
        // `examine_cell_on_line` would at the first step it reaches the
        // check, and again after each step it examines in full.
        let mut memo = None;
        while let Some((prev, cell)) = line.next(&list.pathfinder, LAYER_GROUND) {
            // The walk's handles are the parent layer's when that is the
            // ground's.
            if parent_layer == LAYER_GROUND && prev.is_some() && !list.pathfinder.is_tunneling {
                let usable = *memo.get_or_insert_with(|| list.pathfinder.line_memo_usable(s));
                let from_cell = line.prev_cell.expect("a cell before");
                let known = usable
                    .then(|| list.pathfinder.line_step_known(from_cell, line.cell))
                    .flatten();
                if let Some(stop) = known {
                    #[cfg(debug_assertions)]
                    assert_eq!(
                        cell_passes_line(list, ctx, s, from_cell, line.cell, cell).0,
                        !stop,
                        "a search's line verdict"
                    );
                    if stop {
                        break;
                    }
                    continue;
                }
                memo = None;
            }
            let known = (parent_layer == LAYER_GROUND).then_some((line.prev_cell, line.cell));
            if examine_cell_on_line(list, ctx, s, parent_layer, prev, cell, to, known) != 0 {
                break;
            }
        }
    }
    let mut cell_count = 0;
    let mut neighbor_flags = [false; 8];
    const ADJACENT: [usize; 5] = [0, 1, 2, 3, 0];
    let [px, py] = list.pathfinder.xy(parent);
    // What `costSoFar` and `costToGoal` read of the parent and the goal,
    // which the neighbors do not change.
    let parent_prev = {
        let pf = &list.pathfinder;
        pf.prev_of(parent)
    };
    let goal_xy = goal.map(|goal| list.pathfinder.xy(goal));
    for (i, delta) in DELTA.iter().enumerate() {
        neighbor_flags[i] = false;
        let coord = [px + delta[0], py + delta[1]];
        let Some(new) = list.pathfinder.on(parent_layer, coord[0], coord[1]) else {
            continue;
        };
        let pf = &list.pathfinder;
        if s.is_human {
            let [lo, hi] = pf.logical_extent;
            if coord[0] < lo[0] || coord[1] < lo[1] || coord[0] > hi[0] || coord[1] > hi[1] {
                continue;
            }
        }
        if pf.on_list(new) {
            continue;
        }
        if i >= 4 && !neighbor_flags[ADJACENT[i - 4]] && !neighbor_flags[ADJACENT[i - 3]] {
            continue;
        }
        // Asked of every neighbor in the original; it reads only the zone
        // blocks, so the cells skipped above need not ask it.
        let not_zone_passable =
            pf.layer_of(new) == LAYER_GROUND && !pf.is_passable(coord[0], coord[1]);
        if downhill_only {
            let height = |c: [i32; 2]| {
                let (x, y) = (
                    c[0] as f32 * PATHFIND_CELL_SIZE_F,
                    c[1] as f32 * PATHFIND_CELL_SIZE_F,
                );
                ground_height(ctx.terrain, x, y)
            };
            if height([px, py]) < height(coord) {
                continue;
            }
        }
        let mut movement_valid = true;
        let mut dozer_hack = false;
        if !valid_movement_cell(
            pf.c(new),
            pf.ignore_obstacle,
            s.crusher,
            s.surfaces,
            pf.failover.use_fixed,
        ) {
            movement_valid = false;
            if kind_of!(thing, "DOZER") && pf.c(new).kind == CellType::Obstacle {
                let obstacle = pf.c(new).obstacle_id(pf.failover.use_fixed);
                if let Some(obstacle) = list.find(obstacle) {
                    if relationship(list, ctx, s.object, obstacle) != Relationship::Enemies {
                        movement_valid = true;
                        dozer_hack = true;
                    }
                }
            }
            if !movement_valid && !pf.is_tunneling {
                continue;
            }
        }
        if !dozer_hack {
            neighbor_flags[i] = true;
        }
        let mut info = Movement::default();
        let dx = (coord[0] - start[0]).abs();
        let dy = (coord[1] - start[1]).abs();
        if !search_check_for_movement(list, ctx, s, parent_layer, coord, &mut info)
            || info.enemy_fixed
        {
            if !list.pathfinder.is_tunneling {
                continue;
            }
            movement_valid = false;
        }
        let pf = &mut list.pathfinder;
        if movement_valid && !pf.c(new).pinched {
            pf.is_tunneling = false;
        }
        let new_xy = pf.xy_at(new, coord);
        if pf.c(new).info.is_none() {
            if !pf.allocate_xy(new, new_xy) {
                return Ok(cell_count);
            }
            cell_count += 1;
        }
        let mut new_cost = pf.cost_so_far_xy(new, new_xy, parent, [px, py], parent_prev);
        if info.ally_moving && dx < 10 && dy < 10 {
            new_cost += 3 * COST_DIAGONAL;
        }
        let pinched = pf.c(new).pinched;
        if pf.c(new).kind == CellType::Cliff && !pinched {
            let height = |c: [i32; 2]| {
                let (x, y) = (
                    c[0] as f32 * PATHFIND_CELL_SIZE_F,
                    c[1] as f32 * PATHFIND_CELL_SIZE_F,
                );
                ground_height(ctx.terrain, x, y)
            };
            if (height([px, py]) - height(coord)).abs() < PATHFIND_CELL_SIZE_F {
                new_cost += 7 * COST_DIAGONAL;
            }
        } else if pinched {
            new_cost += COST_ORTHOGONAL;
        }
        pf.set_blocked_by_ally(new, false);
        if info.ally_fixed_count > 0 {
            if !can_path_through_units {
                pf.set_blocked_by_ally(new, true);
            }
            new_cost += 3 * COST_DIAGONAL;
        }
        let mut cost_remaining = goal_xy.map_or(0, |goal_xy| cost_to_goal_xy(new_xy, goal_xy));
        if let (Some([gx, gy]), true) = (goal_xy, attack_distance != 0) {
            // Near enough to shoot costs nothing more, and an ally's goal
            // is worth going around.
            let (dx, dy) = (coord[0] - gx, coord[1] - gy);
            let cost = (COST_ORTHOGONAL as f32 * ((dx * dx + dy * dy) as f32).sqrt()) as i32;
            cost_remaining = (cost - attack_distance / 2).max(0) as u32;
            if info.ally_goal {
                new_cost += if kind_of!(thing, "VEHICLE") {
                    3 * COST_ORTHOGONAL
                } else {
                    COST_ORTHOGONAL
                };
            }
        }
        if not_zone_passable {
            new_cost += 100 * COST_ORTHOGONAL;
        }
        if pf.c(new).kind == CellType::Obstacle {
            new_cost += 100 * COST_ORTHOGONAL;
        }
        if pf.is_tunneling
            && !valid_movement_cell(
                pf.c(new),
                pf.ignore_obstacle,
                s.crusher,
                s.surfaces,
                pf.failover.use_fixed,
            )
        {
            new_cost += 10 * COST_ORTHOGONAL;
        }
        pf.info_mut(new).cost_so_far = new_cost as u16;
        pf.set_parent(new, parent);
        if pf.is_tunneling {
            cost_remaining = 0;
        }
        pf.info_mut(new).total_cost = (new_cost + cost_remaining) as u16;
        if pf.info(new).closed {
            pf.remove_from_closed_list(new);
        }
        if pf.info(new).open {
            pf.remove_from_open_list(new);
        }
        pf.put_on_sorted_open_list(new);
    }
    Ok(cell_count)
}

/// `Pathfinder::buildActualPath`: a pinched goal reached from a cell
/// that is not gives way to that cell; the path is built back from it
/// and optimized (around moving units too, when `blocked`).
#[allow(clippy::too_many_arguments)]
pub(super) fn build_actual_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    mut goal: usize,
    center: bool,
    blocked: bool,
) -> io::Result<Path> {
    let pf = &list.pathfinder;
    if let Some(parent) = pf.parent_of(goal) {
        if pf.c(goal).pinched && !pf.c(parent).pinched {
            goal = parent;
        }
    }
    let mut path = Path::default();
    prepend_cells(list, ctx, &mut path, from, goal, center)?;
    optimize(list, ctx, object, surfaces, &mut path, blocked)?;
    Ok(path)
}

/// `Path::optimize`'s and `optimizeGroundPath`'s check for horizontal,
/// vertical and diagonal runs of steps, each of which is passable. Each run's
/// check leaves its last step's difference in dx or dy for the checks after
/// it, as the original's does.
pub(super) fn straight_run(path: &Path, anchor: usize, node: usize) -> bool {
    let pos = |n: usize| path.nodes[n].position;
    let (a, n) = (pos(anchor), pos(node));
    let mut dx = (n[0] - a[0]) as i32;
    let mut dy = (n[1] - a[1]) as i32;
    let mut might_be_passable = false;
    let steps = |f: &mut dyn FnMut(i32, i32) -> bool| {
        let mut ok = true;
        let mut tmp = path.nodes[node].prev;
        while let Some(t) = tmp {
            if t == anchor {
                break;
            }
            let next = path.nodes[t].next.expect("a next node");
            let (tp, np) = (pos(t), pos(next));
            if !f((np[0] - tp[0]) as i32, (np[1] - tp[1]) as i32) {
                ok = false;
            }
            tmp = path.nodes[t].prev;
        }
        ok
    };
    if dx == 0 {
        might_be_passable = steps(&mut |x, _| {
            dx = x;
            x == 0
        });
    }
    if dy == 0 {
        might_be_passable = steps(&mut |_, y| {
            dy = y;
            y == 0
        });
    }
    if dx == dy {
        might_be_passable = steps(&mut |x, y| {
            dx = x;
            dy = y;
            y == x
        });
    }
    if dx == -dy {
        might_be_passable = steps(&mut |x, y| {
            dx = x;
            dy = y;
            y == -x
        });
    }
    might_be_passable
}
