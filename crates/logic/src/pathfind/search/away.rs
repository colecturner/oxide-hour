// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Pathfinder::getMoveAwayFromPath` and `findSafePath`: paths that take a
//! unit out of another's way or out of a repulsor's reach (AIPathfind.cpp).

use super::*;

/// Whether the unit's box over a cell touches the optimized segments of
/// a path it is moving away from.
pub(super) fn overlaps_path(path: &Path, bounds: [[f32; 2]; 2]) -> bool {
    let mut node = path.first();
    while let Some(n) = node {
        let Some(next) = path.nodes[n].next_optimized else {
            break;
        };
        let (a, b) = (path.nodes[n].position, path.nodes[next].position);
        if line_in_region([a[0], a[1]], [b[0], b[1]], bounds) {
            return true;
        }
        node = Some(next);
    }
    false
}

/// `Pathfinder::getMoveAwayFromPath`: an A* search with no goal from the unit to the nearest cell it can claim where it
/// stays clear of the paths it is moving away from, and at least a cell
/// from where it starts. The search starts from indexes half a cell
/// twice along x (as the original adds them) from a unit between cells,
/// which its start's info holds, though the cell is the unit's own.
pub(crate) fn get_move_away_from_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
    avoid: &Path,
    avoid2: Option<&Path>,
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let o = &list.objects[object];
    let layer = o.layer;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    let (other_radius, other_center) = radius_and_center(&list.objects[other].geometry);
    let (radius, center) = radius_and_center(&o.geometry);
    let from = o.position;
    let mut start_pos = from;
    if !center {
        start_pos[0] += PATHFIND_CELL_SIZE_F * 0.5;
        start_pos[0] += PATHFIND_CELL_SIZE_F * 0.5;
    }
    let (start, _) = world_to_cell(list, start_pos);
    let (cell, _) = world_to_cell(list, from);
    let Some(module) = ai_module(list, object) else {
        return Ok(None);
    };
    let crate::module::ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let (surfaces, downhill_only) = (
        ai.locomotor_set.valid_surfaces,
        ai.locomotor_set.downhill_only,
    );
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
    let pf = &mut list.pathfinder;
    pf.set_all_passable(true);
    let first = pf.on(layer, cell[0], cell[1]).expect("a clipped cell");
    pf.is_tunneling = !valid_movement_cell(
        pf.c(first),
        pf.ignore_obstacle,
        s.crusher,
        surfaces,
        pf.failover.use_fixed,
    );
    let mut info = Movement::default();
    if !check_for_movement(list, ctx, &s, layer, start, false, &mut info) || info.enemy_fixed {
        list.pathfinder.is_tunneling = true;
    }
    // `allocateInfo` keeps an existing cell info's own coordinates; only a
    // newly allocated one takes the adjusted start cell. A unit standing on
    // the start cell therefore searches from that cell, not from the
    // half-cell offset the original adds for a unit between cells.
    let first_had_info = list.pathfinder.c(first).info.is_some();
    let pf = &mut list.pathfinder;
    if !pf.allocate(first) {
        return Ok(None);
    }
    pf.start_alias = (!first_had_info && start != cell).then_some((first, start));
    pf.start_pathfind(first, None);
    pf.open_with(first);
    pf.closed_list = None;
    let mut box_half_width = radius as f32 * PATHFIND_CELL_SIZE_F - PATHFIND_CELL_SIZE_F / 4.0;
    if center {
        box_half_width += PATHFIND_CELL_SIZE_F / 2.0;
    }
    box_half_width += other_radius as f32 * PATHFIND_CELL_SIZE_F;
    if other_center {
        box_half_width += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let mut last_parent = first;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let parent_xy = list.pathfinder.xy(parent);
        let parent_layer = list.pathfinder.layer_of(parent);
        let at = adjust_coord_to_cell(list, ctx, parent_xy, center, parent_layer)?;
        let bounds = [
            [at[0] - box_half_width, at[1] - box_half_width],
            [at[0] + box_half_width, at[1] + box_half_width],
        ];
        let overlap = overlaps_path(avoid, bounds)
            || avoid2.is_some_and(|path| overlaps_path(path, bounds))
            // It didn't move: it always moves at least a cell.
            || parent_xy == start;
        if !overlap
            && check_destination(list, ctx, object, parent_xy, parent_layer, radius, center)?
        {
            list.pathfinder.is_tunneling = false;
            let path = build_actual_path(list, ctx, object, surfaces, from, parent, center, false)?;
            let pf = &mut list.pathfinder;
            pf.start_alias = None;
            pf.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        examine_neighboring_cells(list, ctx, &s, downhill_only, parent, None, start, 0)?;
    }
    let pf = &mut list.pathfinder;
    pf.start_alias = None;
    pf.is_tunneling = false;
    pf.clean_open_and_closed_lists();
    if pf.failover.use_fixed {
        pf.release(last_parent);
    }
    Ok(None)
}

/// `Pathfinder::findSafePath`: the nearest cell it can stand in beyond the
/// radius of both repulsors, or the farthest so far once the search is big,
/// or the last when it runs out.
pub(crate) fn find_safe_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    repulsor1: [f32; 3],
    repulsor2: [f32; 3],
    repulsor_radius: f32,
) -> io::Result<Option<Path>> {
    /// A rather expensive operation, so the search is limited.
    const MAX_CELLS: i32 = 2000;
    known_zones(list)?;
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let o = &list.objects[object];
    let layer = o.layer;
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    let (radius, center) = radius_and_center(&o.geometry);
    let from = o.position;
    let (start, _) = world_to_cell(list, from);
    let Some(module) = ai_module(list, object) else {
        return Ok(None);
    };
    let crate::module::ModuleState::Ai(ai) = &o.modules[module].state else {
        unreachable!("an AI module");
    };
    let (surfaces, downhill_only) = (
        ai.locomotor_set.valid_surfaces,
        ai.locomotor_set.downhill_only,
    );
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
    let repulsor_dist_sqr = repulsor_radius * repulsor_radius;
    let pf = &mut list.pathfinder;
    pf.set_all_passable(true);
    let first = pf.on(layer, start[0], start[1]).expect("a clipped cell");
    if !pf.allocate(first) {
        return Ok(None);
    }
    pf.start_pathfind(first, None);
    pf.open_with(first);
    pf.closed_list = None;
    let mut cell_count = 0;
    let mut farthest_distance_sqr = 0.0;
    let mut last_parent = first;
    while let Some(parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let parent_xy = list.pathfinder.xy(parent);
        let parent_layer = list.pathfinder.layer_of(parent);
        let at = adjust_coord_to_cell(list, ctx, parent_xy, center, parent_layer)?;
        let dist_sqr_to = |pos: [f32; 3]| {
            let (dx, dy) = (at[0] - pos[0], at[1] - pos[1]);
            dx * dx + dy * dy
        };
        let dist_sqr = dist_sqr_to(repulsor2).min(dist_sqr_to(repulsor1));
        let mut ok = dist_sqr > repulsor_dist_sqr;
        if list.pathfinder.open_list.is_none() && cell_count > 0 {
            // The search space is exhausted: the last cell will do.
            ok = true;
        }
        if dist_sqr > farthest_distance_sqr {
            farthest_distance_sqr = dist_sqr;
            if cell_count > MAX_CELLS {
                ok = true;
            }
        }
        if ok && check_destination(list, ctx, object, parent_xy, parent_layer, radius, center)? {
            let path = build_actual_path(list, ctx, object, surfaces, from, parent, center, false)?;
            list.pathfinder.end_found_search(parent);
            return Ok(Some(path));
        }
        list.pathfinder.put_on_closed_list(parent);
        check_change_layers(&mut list.pathfinder, parent);
        cell_count +=
            examine_neighboring_cells(list, ctx, &s, downhill_only, parent, None, start, 0)?;
    }
    let pf = &mut list.pathfinder;
    pf.is_tunneling = false;
    pf.clean_open_and_closed_lists();
    if pf.failover.use_fixed {
        pf.release(last_parent);
    }
    Ok(None)
}
