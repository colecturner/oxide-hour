// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Path::optimize` (smoothing a path by line of sight),
//! `Pathfinder::tightenPath` and `checkPathCost` (AIPathfind.cpp).

use super::*;

/// `Path::optimize`: from each anchor, the farthest node (before the
/// last, not past one that cannot be optimized, nor more than three steps
/// past a change of layer, the first change setting the layer the lines
/// are looked at on, though not from the first anchor) back toward it
/// that it can reach in a passable line, or over a cliff that is not
/// pinched, or by a straight run of steps along an axis or
/// diagonal, becomes its next optimized node; otherwise the next node
/// does.
pub(super) fn optimize(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    path: &mut Path,
    blocked: bool,
) -> io::Result<()> {
    let mut anchor = path.first().expect("a node");
    let last = path.last().expect("a node");
    let pos = |path: &Path, n: usize| path.nodes[n].position;
    const ALLOWED_STEPS: i32 = 3;
    let first_layer = path.nodes[anchor].layer;
    let mut first_node = true;
    while anchor != last {
        let mut optimized_segment = false;
        let mut layer = path.nodes[anchor].layer;
        let mut cur_layer = layer;
        let mut count = 0;
        let mut node = path.nodes[anchor].next.expect("a next node");
        while let Some(next) = path.nodes[node].next {
            count += 1;
            if cur_layer == LAYER_GROUND {
                if path.nodes[node].layer != cur_layer {
                    layer = path.nodes[node].layer;
                    if count > ALLOWED_STEPS {
                        break;
                    }
                }
            } else if path.nodes[next].layer != cur_layer && count > ALLOWED_STEPS {
                break;
            }
            cur_layer = path.nodes[node].layer;
            if !path.nodes[node].can_optimize {
                break;
            }
            node = next;
        }
        if first_node {
            layer = first_layer;
            first_node = false;
        }
        while node != anchor {
            let (a, n) = (pos(path, anchor), pos(path, node));
            let mut passable =
                is_line_passable(list, ctx, object, surfaces, layer, a, n, blocked, false)?;
            let (cell, overflow) = world_to_cell(list, n);
            if !overflow {
                let c = list
                    .pathfinder
                    .cell_on(layer, cell[0], cell[1])
                    .expect("a cell");
                if c.kind == CellType::Cliff && !c.pinched {
                    passable = true;
                }
            }
            if !passable {
                let dx = (n[0] - a[0]) as i32;
                let dy = (n[1] - a[1]) as i32;
                if dx.abs() == PATHFIND_CELL_SIZE_F as i32
                    && dy.abs() == PATHFIND_CELL_SIZE_F as i32
                {
                    passable = true;
                }
                if straight_run(path, anchor, node) {
                    passable = true;
                }
            }
            if passable {
                path.set_next_optimized(anchor, Some(node));
                anchor = node;
                optimized_segment = true;
                break;
            }
            node = path.nodes[node].prev.expect("a previous node");
        }
        if !optimized_segment {
            let next = path.nodes[anchor].next;
            path.set_next_optimized(anchor, next);
            anchor = next.expect("a next node");
        }
    }
    path.is_optimized = true;
    Ok(())
}

/// `Pathfinder::tightenPath`: the last cell a move might stop at along the
/// line from a destination to where it wants to be, if any. The callback's
/// starting position is uninitialized in the original until a cell is found
/// (near zero; the community build zeroes it) and the last one found after.
pub(crate) fn tighten_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    from: &mut [f32; 3],
    to: [f32; 3],
) -> io::Result<()> {
    let (radius, center) = radius_and_center(&list.objects[object].geometry);
    let layer = layer_for_destination(list, ctx, *from)?;
    let (start, _) = world_to_cell(list, *from);
    let (end, _) = world_to_cell(list, to);
    let pathfinder = &list.pathfinder;
    let mut found = None;
    iterate_cells_along_line(pathfinder, start, end, |_, cell| {
        let at = pathfinder
            .on(layer, cell[0], cell[1])
            .expect("a cell on the line");
        if pathfinder.layer_of(at) != layer {
            return Ok(0);
        }
        // `tightenPathCallback` starts from the last destination it found
        // (zero before the first), which the reachability test reads.
        let mut pos = found.unwrap_or([0.0; 3]);
        if check_for_adjust(
            list, ctx, object, true, cell, layer, radius, center, &mut pos,
        )? {
            found = Some(pos);
        }
        Ok(0)
    })?;
    if let Some(pos) = found {
        *from = pos;
    }
    Ok(())
}

/// `Pathfinder::checkPathCost`: the cost in the units of a distance of the
/// way between two points, searching no more than 500 cells beyond the first.
pub(crate) fn check_path_cost(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    from: [f32; 3],
    to: [f32; 3],
) -> io::Result<i32> {
    const MAX_COST: i32 = 0x7fff_0000;
    const MAX_CELL_COUNT: i32 = 500;
    let surfaces = list.objects[object]
        .modules
        .iter()
        .rev()
        .find_map(|m| match &m.state {
            ModuleState::Ai(ai) => Some(ai.locomotor_set.valid_surfaces),
            _ => None,
        })
        .unwrap_or(0);
    let crusher = ctx.things.templates[list.objects[object].template].crusher_level > 0;
    let goal_layer = layer_for_destination(list, ctx, to)?;
    let from_layer = layer_for_destination(list, ctx, from)?;
    let (goal_at, _) = world_to_cell(list, to);
    let (start, _) = world_to_cell(list, from);
    let pf = &mut list.pathfinder;
    let Some(goal) = pf.on(goal_layer, goal_at[0], goal_at[1]) else {
        return Ok(MAX_COST);
    };
    let Some(mut parent) = pf.on(from_layer, start[0], start[1]) else {
        return Ok(MAX_COST);
    };
    if !pf.allocate(goal) {
        return Ok(MAX_COST);
    }
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(MAX_COST);
    }
    if !valid_movement_cell(
        pf.c(parent),
        pf.ignore_obstacle,
        crusher,
        surfaces,
        pf.failover.use_fixed,
    ) {
        pf.release(parent);
        if parent != goal {
            pf.release(goal);
        }
        return Ok(MAX_COST);
    }
    pf.start_pathfind(parent, Some(goal));
    pf.open_with(parent);
    pf.closed_list = None;
    let mut cell_count = 0;
    while let Some(head) = pf.pop_open() {
        parent = head;
        // Retail closes the cell before asking whether it is the goal;
        // the crash-fixed pathfinding after.
        let fixed = pf.failover.use_fixed;
        if !fixed {
            pf.put_on_closed_list(parent);
        }
        if parent == goal {
            let cost = pf.info(parent).total_cost as i32;
            pf.is_tunneling = false;
            pf.clean_open_and_closed_lists();
            if fixed {
                pf.release(parent);
            }
            return Ok(cost);
        }
        if fixed {
            pf.put_on_closed_list(parent);
        }
        if cell_count > MAX_CELL_COUNT {
            continue;
        }
        check_change_layers(pf, parent);
        let [px, py] = pf.xy(parent);
        let parent_layer = pf.layer_of(parent);
        let mut neighbor_flags = [false; 8];
        const ADJACENT: [usize; 5] = [0, 1, 2, 3, 0];
        for (i, delta) in DELTA.iter().enumerate() {
            let Some(new_cell) = pf.on(parent_layer, px + delta[0], py + delta[1]) else {
                continue;
            };
            let on_list = pf.c(new_cell).info.is_some() && pf.on_list(new_cell);
            if i >= 4 && !neighbor_flags[ADJACENT[i - 4]] && !neighbor_flags[ADJACENT[i - 3]] {
                continue;
            }
            if !valid_movement_cell(
                pf.c(new_cell),
                pf.ignore_obstacle,
                crusher,
                surfaces,
                pf.failover.use_fixed,
            ) {
                continue;
            }
            neighbor_flags[i] = true;
            if !pf.allocate(new_cell) {
                // Out of cells for pathing. The lists stay as they are:
                // the next search starts its own, and the cells left on
                // these keep their infos, which `releaseInfo` refuses to
                // give back while they are open or closed. The
                // crash-fixed pathfinding lets go of them.
                if pf.failover.use_fixed {
                    pf.clean_open_and_closed_lists();
                    pf.release(parent);
                    pf.release(goal);
                }
                return Ok(cell_count);
            }
            cell_count += 1;
            let cost_so_far = pf.cost_so_far(new_cell, parent);
            pf.set_blocked_by_ally(new_cell, false);
            if on_list && u32::from(pf.info(new_cell).cost_so_far) <= cost_so_far {
                continue;
            }
            pf.set_parent(new_cell, parent);
            let total = cost_so_far + pf.cost_to_goal(new_cell, goal);
            let info = pf.info_mut(new_cell);
            info.cost_so_far = cost_so_far as u16;
            info.total_cost = total as u16;
            if pf.info(new_cell).closed {
                pf.remove_from_closed_list(new_cell);
            }
            if pf.info(new_cell).open {
                pf.remove_from_open_list(new_cell);
            }
            // A head without an info, which a dangling link put on the
            // open list and retail's insertion would crash on, switches to
            // the crash-fixed pathfinding (community
            // `AIPathfind.cpp:4808-4818`).
            let headless = pf.open_list.is_some_and(|h| pf.c(h).info.is_none());
            if !pf.failover.use_fixed && headless {
                pf.switch_to_fixed();
                return Ok(MAX_COST);
            }
            pf.put_on_sorted_open_list(new_cell);
        }
    }
    pf.is_tunneling = false;
    if !pf.failover.use_fixed {
        if pf.c(goal).info.is_some() && !pf.info(goal).closed && !pf.info(goal).open {
            pf.release(goal);
        }
        pf.clean_open_and_closed_lists();
    } else {
        pf.clean_open_and_closed_lists();
        pf.release(parent);
        pf.release(goal);
    }
    Ok(MAX_COST)
}
