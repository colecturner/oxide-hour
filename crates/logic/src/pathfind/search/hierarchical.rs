// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Pathfinder::findHierarchicalPath`: an A* search over the zone blocks
//! that marks which blocks the cell search may cross cheaply
//! (AIPathfind.cpp).

use super::*;

/// `Pathfinder::internal_findHierarchicalPath`: an A* search from the
/// start's cell to the goal's block, stepping from block to block
/// through the cells on their edges, or from a bridge's one end to its
/// other in the block of either. Its path marks the blocks it crosses
/// passable, and those around its start. With `closest_ok`, a goal it
/// cannot reach (in its zone) gives the path to the cell it searched
/// nearest the goal.
#[allow(clippy::too_many_arguments)]
pub(super) fn find_hierarchical_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    is_human: bool,
    surfaces: u32,
    from: [f32; 3],
    raw_to: [f32; 3],
    crusher: bool,
    closest_ok: bool,
) -> io::Result<Option<Path>> {
    if raw_to[0] == 0.0 && raw_to[1] == 0.0 {
        return Ok(None);
    }
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    // The start cell is the clipped start's; the path is built from the
    // start as given.
    let (clip_from, raw_to) = clip(list, from, raw_to);
    list.pathfinder.is_tunneling = false;
    let destination_layer = layer_for_destination(list, ctx, raw_to)?;
    let from_layer = layer_for_destination(list, ctx, from)?;
    let (cell, _) = world_to_cell(list, raw_to);
    let (start, _) = world_to_cell(list, clip_from);
    let pf = &mut list.pathfinder;
    let goal = pf
        .on(destination_layer, cell[0], cell[1])
        .expect("a clipped cell");
    if !pf.allocate(goal) {
        return Ok(None);
    }
    let parent = pf
        .on(from_layer, start[0], start[1])
        .expect("a clipped cell");
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(None);
    }
    let zone1 = pf.zones.effective_zone(surfaces, false, pf.c(parent).zone);
    let zone2 = pf.zones.effective_zone(surfaces, false, pf.c(goal).zone);
    if zone1 != zone2 {
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    pf.start_pathfind(parent, Some(goal));
    pf.closed_list = None;
    // A goal on a bridge is reached in that bridge's zone, in any block.
    let (goal_block_zone, goal_block) = if pf.layer_of(goal) == LAYER_GROUND {
        (
            pf.block_zone(surfaces, crusher, cell[0], cell[1]),
            Some([cell[0] / ZONE_BLOCK_SIZE, cell[1] / ZONE_BLOCK_SIZE]),
        )
    } else {
        (pf.c(goal).zone, None)
    };
    let mut closest = None;
    let mut closest_dist_sqr = 1_000_000.0f32 * 1_000_000.0;
    pf.open_with(parent);
    let start_layer = pf.layer_of(parent);
    if start_layer != LAYER_GROUND {
        // Starting on a bridge: on to the land at its ends.
        let layer = &pf.layers[start_layer as usize];
        let (ndx, to_ndx) = (layer.start_cell, layer.end_cell);
        if let (Some(to_cell), Some(start_cell)) =
            (pf.index(to_ndx[0], to_ndx[1]), pf.index(ndx[0], ndx[1]))
        {
            pf.remove_from_open_list(parent);
            pf.put_on_closed_list(parent);
            for end in [start_cell, to_cell] {
                if !pf.allocate(end) {
                    pf.out_of_hierarchical_infos(goal);
                    return Ok(None);
                }
                let cur_cost = pf.cost_to_hier_goal(end, parent);
                let rem_cost = pf.cost_to_hier_goal(end, goal);
                let info = pf.info_mut(end);
                info.cost_so_far = cur_cost as u16;
                info.total_cost = rem_cost as u16;
                pf.set_parent(end, parent);
                pf.put_on_sorted_open_list(end);
            }
        }
    }
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let pf = &mut list.pathfinder;
        let [px, py] = pf.xy(parent);
        let parent_zone = if pf.layer_of(parent) == LAYER_GROUND {
            pf.block_zone(surfaces, crusher, px, py)
        } else {
            pf.c(parent).zone
        };
        let block = [px / ZONE_BLOCK_SIZE, py / ZONE_BLOCK_SIZE];
        let mut reached_goal =
            parent_zone == goal_block_zone && goal_block.is_none_or(|goal| goal == block);
        let zones = &pf.zones;
        if !reached_goal
            && zones.blocks[(block[0] * zones.block_extent[1] + block[1]) as usize]
                .interacts_with_bridge
        {
            for l in 0..pf.layers.len() {
                let layer = &pf.layers[l];
                if layer.is_unused() || layer.destroyed {
                    continue;
                }
                let block_of = |c: [i32; 2]| [c[0] / ZONE_BLOCK_SIZE, c[1] / ZONE_BLOCK_SIZE];
                let (mut ndx, mut to_ndx) = (layer.start_cell, layer.end_cell);
                if block_of(ndx) != block {
                    (to_ndx, ndx) = (layer.start_cell, layer.end_cell);
                }
                if ndx[0] < 0 || ndx[1] < 0 || to_ndx[0] < 0 || to_ndx[1] < 0 {
                    continue;
                }
                if block_of(ndx) != block {
                    continue;
                }
                // The bridge connects to this block.
                if pf.block_zone(surfaces, crusher, ndx[0], ndx[1]) != parent_zone {
                    continue;
                }
                if layer.zone == goal_block_zone {
                    reached_goal = true;
                    break;
                }
                let Some(to_cell) = pf.index(to_ndx[0], to_ndx[1]) else {
                    continue;
                };
                if pf.on_list(to_cell) {
                    continue;
                }
                let Some(start_cell) = pf.index(ndx[0], ndx[1]) else {
                    continue;
                };
                if start_cell != parent {
                    if !pf.allocate(start_cell) {
                        pf.out_of_hierarchical_infos(goal);
                        return Ok(None);
                    }
                    pf.set_parent(start_cell, parent);
                    if !pf.on_list(start_cell) {
                        pf.put_on_closed_list(start_cell);
                    }
                }
                if !pf.allocate(to_cell) {
                    pf.out_of_hierarchical_infos(goal);
                    return Ok(None);
                }
                let cur_cost = pf.cost_to_hier_goal(to_cell, start_cell);
                let rem_cost = pf.cost_to_hier_goal(to_cell, goal);
                let cost = u32::from(pf.info(start_cell).cost_so_far) + cur_cost;
                let info = pf.info_mut(to_cell);
                info.cost_so_far = cost as u16;
                info.total_cost = (cost + rem_cost) as u16;
                pf.set_parent(to_cell, start_cell);
                pf.put_on_sorted_open_list(to_cell);
            }
        }
        if reached_goal {
            if parent != goal {
                pf.set_parent(goal, parent);
            }
            list.pathfinder.is_tunneling = false;
            let path = build_hierarchical_path(list, ctx, from, goal)?;
            let pf = &mut list.pathfinder;
            if !pf.failover.use_fixed {
                if pf.c(goal).info.is_some() && !pf.on_list(goal) {
                    pf.release(goal);
                }
                pf.release(parent);
                pf.clean_open_and_closed_lists();
            } else {
                pf.clean_open_and_closed_lists();
                pf.release(parent);
                pf.release(goal);
            }
            return Ok(Some(path));
        }
        let dist_sqr = (sqr_index_distance(cell, [px, py])) as f32;
        if dist_sqr < closest_dist_sqr {
            closest = Some(parent);
            closest_dist_sqr = dist_sqr;
        }
        pf.put_on_closed_list(parent);
        let extent = pf.zones.block_extent;
        let [bx, by] = block;
        let mut examined = Vec::with_capacity(ZONE_BLOCK_SIZE as usize);
        // Left, right, top and bottom: the edge's cells from its middle
        // outward, each stepping out of the block.
        let sides = [
            (bx > 0, [-1, 0]),
            (bx < extent[0] - 1, [1, 0]),
            (by > 0, [0, -1]),
            (by < extent[1] - 1, [0, 1]),
        ];
        for (side, (present, delta)) in sides.into_iter().enumerate() {
            if !present {
                continue;
            }
            // The left side counts on from no zones examined; each other
            // side starts again.
            if side > 0 {
                examined.clear();
            }
            for i in 1..=ZONE_BLOCK_SIZE {
                let mut offset = i >> 1;
                if i & 1 != 0 {
                    offset = -offset;
                }
                let edge = |b: i32, far: bool| {
                    b * ZONE_BLOCK_SIZE + if far { ZONE_BLOCK_SIZE - 1 } else { 0 }
                };
                let middle = |b: i32| b * ZONE_BLOCK_SIZE + ZONE_BLOCK_SIZE / 2 + offset;
                let scan = if delta[0] != 0 {
                    [edge(bx, delta[0] > 0), middle(by)]
                } else {
                    [middle(bx), edge(by, delta[1] > 0)]
                };
                let pf = &list.pathfinder;
                let Some(at) = pf.index(scan[0], scan[1]) else {
                    continue;
                };
                if pf.on_list(at)
                    && parent_zone == pf.block_zone(surfaces, crusher, scan[0], scan[1])
                {
                    break;
                }
                if is_human {
                    let [lo, hi] = pf.logical_extent;
                    if scan[0] < lo[0] || scan[0] > hi[0] || scan[1] < lo[1] || scan[1] > hi[1] {
                        continue;
                    }
                }
                process_hierarchical_cell(
                    &mut list.pathfinder,
                    scan,
                    delta,
                    parent,
                    goal,
                    parent_zone,
                    &mut examined,
                    crusher,
                );
            }
        }
    }
    if let (true, Some(closest)) = (closest_ok, closest) {
        list.pathfinder.is_tunneling = false;
        let path = build_hierarchical_path(list, ctx, from, closest)?;
        let pf = &mut list.pathfinder;
        if !pf.failover.use_fixed {
            if pf.c(goal).info.is_some() && !pf.on_list(goal) {
                pf.release(goal);
            }
            pf.clean_open_and_closed_lists();
        } else {
            pf.clean_open_and_closed_lists();
            pf.release(last_parent);
            pf.release(goal);
        }
        return Ok(Some(path));
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.end_search(last_parent, goal);
    Ok(None)
}

/// The squared distance between two cells' indices.
pub(super) fn sqr_index_distance(a: [i32; 2], b: [i32; 2]) -> i32 {
    let (dx, dy) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
    dx * dx + dy * dy
}

/// `Pathfinder::processHierarchicalCell`: from an edge cell in the
/// parent's zone (for ground units) that already has an info and is on
/// no list, a step into the next block's cell in the same global zone,
/// and in a zone not yet stepped into from this side, opens that cell.
/// A pinch at either end costs more, and leaves the zone to be stepped
/// into again.
#[allow(clippy::too_many_arguments)]
pub(super) fn process_hierarchical_cell(
    pf: &mut Pathfinder,
    scan: [i32; 2],
    delta: [i32; 2],
    parent: usize,
    goal: usize,
    parent_zone: u16,
    examined: &mut Vec<u16>,
    crusher: bool,
) {
    let ground = surface!("GROUND");
    let Some(new) = pf.index(scan[0], scan[1]) else {
        return;
    };
    if parent_zone == crate::pathfind::zone::UNINITIALIZED_ZONE {
        return;
    }
    if parent_zone != pf.block_zone(ground, crusher, scan[0], scan[1]) {
        return;
    }
    if pf.c(new).info.is_none() || pf.on_list(new) {
        return;
    }
    if parent_zone != pf.c(new).zone {
        return;
    }
    let adjacent = [scan[0] + delta[0], scan[1] + delta[1]];
    let Some(adj) = pf.index(adjacent[0], adjacent[1]) else {
        return;
    };
    if pf.on_list(adj) {
        return;
    }
    let parent_global = pf.zones.effective_zone(ground, crusher, parent_zone);
    let new_zone = pf.block_zone(ground, crusher, adjacent[0], adjacent[1]);
    let new_global = pf.zones.effective_zone(ground, crusher, new_zone);
    if new_global != parent_global || examined.contains(&new_zone) {
        return;
    }
    if !pf.on_list(new) {
        pf.put_on_closed_list(new);
    }
    if !pf.allocate(adj) {
        return;
    }
    let mut cur_cost = pf.cost_to_hier_goal(adj, parent);
    let rem_cost = pf.cost_to_hier_goal(adj, goal);
    if pf.c(adj).pinched || pf.c(new).pinched {
        cur_cost += 2 * COST_ORTHOGONAL;
    } else {
        examined.push(new_zone);
    }
    let cost = u32::from(pf.info(parent).cost_so_far) + cur_cost;
    let info = pf.info_mut(adj);
    info.cost_so_far = cost as u16;
    info.total_cost = (cost + rem_cost) as u16;
    pf.set_parent(adj, parent);
    pf.put_on_sorted_open_list(adj);
}

/// `Pathfinder::buildHierachicalPath`: the cells' path, then the blocks
/// within a block's width of its start are marked passable.
pub(super) fn build_hierarchical_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    goal: usize,
) -> io::Result<Path> {
    let mut path = Path::default();
    prepend_cells(list, ctx, &mut path, from, goal, true)?;
    let pos = path.nodes[path.first().expect("a node")].position;
    let reach = ZONE_BLOCK_SIZE as f32 * PATHFIND_CELL_SIZE_F;
    let (lo, _) = world_to_cell(list, [pos[0] - reach, pos[1] - reach, pos[2]]);
    let (hi, _) = world_to_cell(list, [pos[0] + reach, pos[1] + reach, pos[2]]);
    for i in lo[0]..=hi[0] {
        for j in lo[1]..=hi[1] {
            list.pathfinder.set_passable(i, j, true);
        }
    }
    Ok(path)
}
