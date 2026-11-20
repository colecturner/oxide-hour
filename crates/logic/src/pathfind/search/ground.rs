// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Pathfinder::findGroundPath`: the search for wide ground units, which
//! asks of each cell whether it is clear for the unit's diameter
//! (`clearCellForDiameter`), and its own optimization (AIPathfind.cpp).

use super::*;

/// `Pathfinder::clearCellForDiameter`: the widest diameter up to the one asked
/// for, stepping down by two, whose square around a cell (without its outside
/// corners above a radius of one) is clear of obstacles, fences a crusher
/// cannot pass and fixed units that cannot be crushed; 0 for off the map. A
/// diameter of nothing that is clear answers 1.
pub(super) fn clear_cell_for_diameter(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    cell_x: i32,
    cell_y: i32,
    layer: u8,
    diameter: i32,
) -> i32 {
    let pf = &list.pathfinder;
    // A ground square inside the map, and so every smaller one, reads its
    // cells straight from the map (port-only: the same cells `getCell`
    // answers, without the layer and bounds tests of each).
    if layer == LAYER_GROUND {
        let radius = diameter / 2;
        let above = if radius == 0 { 1 } else { radius };
        let [hx, hy] = pf.extent_hi;
        if cell_x - radius >= 0
            && cell_y - radius >= 0
            && cell_x + above - 1 <= hx
            && cell_y + above - 1 <= hy
        {
            let column = (hy + 1) as usize;
            let memo = &pf.movement_memo.clear;
            let key = memo.key(diameter, crusher);
            let slot = key.map(|_| &memo.answers[cell_x as usize * column + cell_y as usize]);
            if let (Some(key), Some(slot)) = (key, slot) {
                let known = slot.get();
                if known & !0x7fff == key {
                    let answer = (known & 0x7fff) as i32;
                    #[cfg(debug_assertions)]
                    assert_eq!(
                        answer,
                        clear_square_for_diameter(
                            list,
                            ctx,
                            crusher,
                            cell_x,
                            cell_y,
                            diameter,
                            |i, j| { pf.on(layer, i, j).map(|at| pf.c(at)) }
                        ),
                        "a ground search's clear diameter"
                    );
                    return answer;
                }
            }
            let answer =
                clear_square_for_diameter(list, ctx, crusher, cell_x, cell_y, diameter, |i, j| {
                    Some(&pf.cells[i as usize * column + j as usize])
                });
            if let (Some(key), Some(slot)) = (key, slot) {
                if (0..0x8000).contains(&answer) {
                    slot.set(key | answer as u64);
                }
            }
            return answer;
        }
    }
    clear_square_for_diameter(list, ctx, crusher, cell_x, cell_y, diameter, |i, j| {
        pf.on(layer, i, j).map(|at| pf.c(at))
    })
}

/// [`clear_cell_for_diameter`]'s walk, with the cell at a place (none off
/// the map).
#[inline(always)]
pub(super) fn clear_square_for_diameter<'a>(
    list: &'a ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    cell_x: i32,
    cell_y: i32,
    mut diameter: i32,
    cell_at: impl Fn(i32, i32) -> Option<&'a PathfindCell>,
) -> i32 {
    let pf = &list.pathfinder;
    loop {
        let radius = diameter / 2;
        let above = if radius == 0 { 1 } else { radius };
        let cut_corners = radius > 1;
        let mut clear = true;
        for i in cell_x - radius..cell_x + above {
            let x_edge = i == cell_x - radius || i == cell_x + above - 1;
            for j in cell_y - radius..cell_y + above {
                let y_edge = j == cell_y - radius || j == cell_y + above - 1;
                if x_edge && y_edge && cut_corners {
                    continue;
                }
                let Some(cell) = cell_at(i, j) else {
                    return 0;
                };
                if cell.kind != CellType::Clear {
                    let fence = cell.kind == CellType::Obstacle
                        && cell.is_obstacle_fence(pf.failover.use_fixed);
                    if !fence || !crusher {
                        clear = false;
                    }
                }
                if cell.flags == CellFlags::UnitPresentFixed && diameter >= 2 {
                    let unit = cell.info.map_or(INVALID_ID, |i| i.pos_unit);
                    if let Some(unit) = list.find(unit) {
                        let level =
                            ctx.things.templates[list.objects[unit].template].crushable_level;
                        if level > i32::from(crusher) as _ {
                            clear = false;
                        }
                    }
                }
                if !clear {
                    break;
                }
            }
        }
        if clear {
            return if radius == 0 { 1 } else { 2 * radius };
        }
        if diameter < 2 {
            return 0;
        }
        diameter -= 2;
    }
}

/// `Pathfinder::groundCellsCallback`: a cell in the line to the goal, as wide
/// as the path and not yet looked at, opens as a step from the one before.
#[allow(clippy::too_many_arguments)]
pub(super) fn examine_ground_cell_on_line(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    layer: u8,
    from: Option<[i32; 2]>,
    to: [i32; 2],
    crusher: bool,
    diameter: i32,
    goal: usize,
) -> i32 {
    let pf = &list.pathfinder;
    let Some(at) = pf.on(layer, to[0], to[1]) else {
        return 1;
    };
    let Some(from) = from.and_then(|f| pf.on(layer, f[0], f[1])) else {
        return 0;
    };
    if pf.on_list(at) {
        return 1;
    }
    // The width is the cell's own layer's: a line walked on a bridge's layer
    // that leaves the bridge reads the ground's cells, and their width.
    let to_layer = pf.layer_of(at);
    if clear_cell_for_diameter(list, ctx, crusher, to[0], to[1], to_layer, diameter) != diameter {
        return 1;
    }
    let pf = &mut list.pathfinder;
    if !pf.allocate(at) {
        return 1;
    }
    let cost = (f32::from(pf.info(from).cost_so_far) + 0.5 * COST_ORTHOGONAL as f32) as u32;
    let remaining = pf.cost_to_goal(at, goal);
    pf.set_blocked_by_ally(at, false);
    let info = pf.info_mut(at);
    info.cost_so_far = cost as u16;
    info.total_cost = (cost + remaining) as u16;
    pf.set_parent(at, from);
    pf.put_on_sorted_open_list(at);
    0
}

/// `Pathfinder::isGroundPathPassable`: each cell along the line, on its own
/// layer, is as wide as the path, or follows another of its bridge's
/// (`groundPathPassableCallback`). The line is looked at on `layer`, which
/// the optimizer has already set to the layer being optimized onto, so the
/// cells before a transition still report the ground's layer and must be as
/// wide as the path: only a clear bridge cell following another cell of the
/// same bridge gets past the width check.
pub(super) fn is_ground_path_passable(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    start: [f32; 3],
    layer: u8,
    end: [f32; 3],
    diameter: i32,
) -> io::Result<bool> {
    let (start, _) = world_to_cell(list, start);
    let (end, _) = world_to_cell(list, end);
    let ret = iterate_cells_along_line(&list.pathfinder, start, end, |from, to| {
        let Some(at) = list.pathfinder.on(layer, to[0], to[1]) else {
            return Ok(0);
        };
        let to_layer = list.pathfinder.layer_of(at);
        let wide = clear_cell_for_diameter(list, ctx, crusher, to[0], to[1], to_layer, diameter);
        if wide == diameter {
            return Ok(0);
        }
        if let Some(from) = from {
            if to_layer != LAYER_GROUND {
                if let Some(f) = list.pathfinder.on(layer, from[0], from[1]) {
                    if list.pathfinder.layer_of(f) == to_layer {
                        return Ok(0);
                    }
                }
            }
        }
        Ok(1)
    })?;
    Ok(ret == 0)
}

/// `Path::optimizeGroundPath`: from each anchor, the farthest node (not more
/// than three steps past a change of layer) it reaches in a line as wide as
/// the path or by a straight run of steps becomes its next optimized node;
/// otherwise the next node does. Then a next node within two cells that is not
/// the last is passed over.
pub(super) fn optimize_ground_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    crusher: bool,
    path: &mut Path,
    diameter: i32,
) -> io::Result<()> {
    const ALLOWED_STEPS: i32 = 3;
    let mut anchor = path.first().expect("a node");
    let last = path.last().expect("a node");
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
            node = next;
        }
        while node != anchor {
            let (a, n) = (path.nodes[anchor].position, path.nodes[node].position);
            if is_ground_path_passable(list, ctx, crusher, a, layer, n, diameter)?
                || straight_run(path, anchor, node)
            {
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
    let mut anchor = path.first();
    while let Some(at) = anchor {
        if let Some(node) = path.nodes[at].next_optimized {
            let after = path.nodes[node].next_optimized;
            if after.is_some() {
                let (a, n) = (path.nodes[at].position, path.nodes[node].position);
                let (dx, dy) = (n[0] - a[0], n[1] - a[1]);
                if dx * dx + dy * dy < PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F * 3.9 {
                    path.set_next_optimized(at, after);
                }
            }
        }
        anchor = path.nodes[at].next_optimized;
    }
    path.is_optimized = true;
    Ok(())
}

/// `Pathfinder::findGroundPath`: a path for a group between two points on the
/// ground, as wide as the diameter where it can be, the goal moved to the
/// nearest cell that wide within eight cells. Only the blocks the hierarchical
/// path crosses (and those within three cells) are searched, if there is one.
pub fn find_ground_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    raw_to: [f32; 3],
    diameter: i32,
    crusher: bool,
) -> io::Result<Option<Path>> {
    let cells = list.pathfinder.cells.len();
    list.pathfinder.movement_memo.clear.begin(cells);
    let path = find_ground_path_unmemoized(list, ctx, from, raw_to, diameter, crusher);
    list.pathfinder.movement_memo.clear.stamp = 0;
    path
}

/// [`find_ground_path`], with its widths kept in the [`ClearMemo`].
pub(super) fn find_ground_path_unmemoized(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    from: [f32; 3],
    raw_to: [f32; 3],
    diameter: i32,
    crusher: bool,
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    let ground = surface!("GROUND");
    list.pathfinder.set_all_passable(false);
    if find_hierarchical_path(list, ctx, true, ground, from, raw_to, false, false)?.is_none() {
        list.pathfinder.set_all_passable(true);
    }
    if raw_to[0] == 0.0 && raw_to[1] == 0.0 {
        return Ok(None);
    }
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let (clip_from, to) = clip(list, from, raw_to);
    list.pathfinder.is_tunneling = false;
    let destination_layer = layer_for_destination(list, ctx, to)?;
    let (mut cell, _) = world_to_cell(list, to);
    let wide = |list: &ObjectList, c: [i32; 2]| {
        clear_cell_for_diameter(list, ctx, crusher, c[0], c[1], destination_layer, diameter)
    };
    if wide(list, cell) != diameter {
        const MAX_OFFSET: i32 = 8;
        let mut found = false;
        let mut offset = 1;
        'search: while offset < MAX_OFFSET {
            let saved = cell;
            let o = offset;
            for step in [
                [o, 0],
                [0, o],
                [-o, 0],
                [-o, 0],
                [0, -o],
                [0, -o],
                [o, 0],
                [o, 0],
            ] {
                cell[0] += step[0];
                cell[1] += step[1];
                if wide(list, cell) == diameter {
                    found = true;
                    break 'search;
                }
            }
            offset += 1;
            cell = saved;
        }
        if !found {
            return Ok(None);
        }
    }
    let from_layer = layer_for_destination(list, ctx, from)?;
    let (start, _) = world_to_cell(list, clip_from);
    let pf = &mut list.pathfinder;
    let Some(goal) = pf.on(destination_layer, cell[0], cell[1]) else {
        return Ok(None);
    };
    if !pf.allocate(goal) {
        return Ok(None);
    }
    let Some(parent) = pf.on(from_layer, start[0], start[1]) else {
        if pf.failover.use_fixed {
            pf.release(goal);
        }
        return Ok(None);
    };
    if parent != goal && !pf.allocate(parent) {
        pf.release(goal);
        return Ok(None);
    }
    let zone1 = pf.zones.effective_zone(ground, false, pf.c(parent).zone);
    let zone2 = pf.zones.effective_zone(ground, false, pf.c(goal).zone);
    if zone1 != zone2 {
        pf.release(goal);
        pf.release(parent);
        return Ok(None);
    }
    pf.start_pathfind(parent, Some(goal));
    pf.open_with(parent);
    pf.closed_list = None;
    // The original declares this outside its loop and does not set it for
    // the goal cell, which takes the last cost worked out.
    let mut new_cost_so_far = 0u32;
    const ADJACENT: [usize; 5] = [0, 1, 2, 3, 0];
    let mut last_parent = parent;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        if parent == goal {
            list.pathfinder.is_tunneling = false;
            let mut path = Path::default();
            prepend_cells(list, ctx, &mut path, from, goal, false)?;
            optimize_ground_path(list, ctx, crusher, &mut path, diameter)?;
            list.pathfinder.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        let layer = list.pathfinder.layer_of(parent);
        let (start, end) = (list.pathfinder.xy(parent), list.pathfinder.xy(goal));
        // `iterateCellsAlongLine` with `groundCellsCallback`: each place is
        // examined as the walk reaches it, and the walk ends at the first
        // that stops it. A place depends only on the map's extent, so the
        // examinations cannot change the walk.
        let mut line = LineWalk::new(start, end);
        while let Some((prev, cell)) = line.next(&list.pathfinder, LAYER_GROUND) {
            if examine_ground_cell_on_line(list, ctx, layer, prev, cell, crusher, diameter, goal)
                != 0
            {
                break;
            }
        }
        let mut neighbor_flags = [false; 8];
        for (i, delta) in DELTA.iter().enumerate() {
            let coord = [start[0] + delta[0], start[1] + delta[1]];
            let Some(new) = list.pathfinder.on(layer, coord[0], coord[1]) else {
                continue;
            };
            let pf = &list.pathfinder;
            if pf.layer_of(new) == LAYER_GROUND
                && !pf.is_passable(coord[0], coord[1])
                && ![[3, 3], [-3, 3], [3, -3], [-3, -3]]
                    .iter()
                    .any(|d: &[i32; 2]| pf.is_passable(coord[0] + d[0], coord[1] + d[1]))
            {
                continue;
            }
            let on_list = pf.on_list(new);
            if new != goal {
                if i >= 4 && !neighbor_flags[ADJACENT[i - 4]] && !neighbor_flags[ADJACENT[i - 3]] {
                    continue;
                }
                // The width is the neighbour's own layer's: a step off a
                // bridge's layer onto the ground reads the ground's cells.
                let new_layer = list.pathfinder.layer_of(new);
                let clear = clear_cell_for_diameter(
                    list, ctx, crusher, coord[0], coord[1], new_layer, diameter,
                );
                let pf = &mut list.pathfinder;
                if pf.c(new).kind != CellType::Clear || pf.c(new).pinched {
                    continue;
                }
                neighbor_flags[i] = true;
                if !pf.allocate(new) {
                    continue;
                }
                new_cost_so_far = pf.cost_so_far(new, parent);
                if clear < diameter {
                    let penalty = 0.6 * ((diameter - clear) as u32 * COST_ORTHOGONAL) as f32;
                    new_cost_so_far = (new_cost_so_far as f32 + penalty) as u32;
                }
                pf.set_blocked_by_ally(new, false);
            }
            let pf = &mut list.pathfinder;
            let remaining = pf.cost_to_goal(new, goal);
            if on_list && u32::from(pf.info(new).cost_so_far) <= new_cost_so_far {
                continue;
            }
            pf.info_mut(new).cost_so_far = new_cost_so_far as u16;
            pf.set_parent(new, parent);
            pf.info_mut(new).total_cost = (new_cost_so_far + remaining) as u16;
            if pf.info(new).closed {
                pf.remove_from_closed_list(new);
            }
            if pf.info(new).open {
                pf.remove_from_open_list(new);
            }
            pf.put_on_sorted_open_list(new);
        }
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.end_search(last_parent, goal);
    Ok(None)
}
