// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Pathfinder::findAttackPath`: a path to a place from which a weapon can
//! hit its target (AIPathfind.cpp).

use super::*;

/// `ATTACK_CELL_LIMIT`: an attack path is a rather expensive search.
pub(super) const ATTACK_CELL_LIMIT: i32 = 2500;

/// `Pathfinder::findAttackPath`: a short path to a place the unit can attack
/// its victim from. First a couple of cells straight at the victim. Then a
/// search over the blocks of the hierarchical path to as near the victim as
/// it goes, for the first cell the unit can claim that is in range and in
/// view, never its own. A vehicle stops short of what blocks the last dozen
/// cells of the way. A victim high above the terrain needs no view.
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_attack_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    victim: usize,
    victim_pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<Option<Path>> {
    find_attack_path_inner(
        list,
        ctx,
        object,
        surfaces,
        from,
        Some(victim),
        victim_pos,
        weapon,
    )
}

/// `Pathfinder::findAttackPath` with no victim: a short path to a place the
/// unit can attack a fixed position from. The position stands in for the
/// victim's place: its range and view checks have no target object, the
/// search's goal cell is the position's, and a position always needs the
/// view. This is `computeAttackPath(pathfinder, NULL, victimPos)`.
#[allow(clippy::too_many_arguments)]
pub fn find_attack_path_to_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    position: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<Option<Path>> {
    find_attack_path_inner(list, ctx, object, surfaces, from, None, position, weapon)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn find_attack_path_inner(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    from: [f32; 3],
    victim: Option<usize>,
    victim_pos: [f32; 3],
    weapon: &WeaponTemplate,
) -> io::Result<Option<Path>> {
    known_zones(list)?;
    if !list.pathfinder.map_ready {
        return Ok(None);
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let crusher = thing.crusher_level > 0;
    let layer = o.layer;
    let (radius, center) = radius_and_center(&o.geometry);
    // Quick check: see if moving a couple of cells toward the victim will do.
    let cur = o.position;
    // `victim ? victim->getPosition() : *victimPos`.
    let goal_pos = victim.map_or(victim_pos, |v| list.objects[v].position);
    let mut delta = [goal_pos[0] - cur[0], goal_pos[1] - cur[1]];
    let length = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
    if length != 0.0 {
        delta = [delta[0] / length, delta[1] / length];
    }
    delta = [
        delta[0] * PATHFIND_CELL_SIZE_F,
        delta[1] * PATHFIND_CELL_SIZE_F,
    ];
    for i in 1..10 {
        let step = i as f32 * 0.5;
        let test = [cur[0] + delta[0] * step, cur[1] + delta[1] * step, cur[2]];
        let (xy, _) = world_to_cell(list, test);
        let Some(cell) = list.pathfinder.on(layer, xy[0], xy[1]) else {
            break;
        };
        let pf = &list.pathfinder;
        if !valid_movement_cell(
            pf.c(cell),
            pf.ignore_obstacle,
            crusher,
            surfaces,
            pf.failover.use_fixed,
        ) || !check_destination(list, ctx, object, xy, layer, radius, center)?
        {
            break;
        }
        let in_range = match victim {
            Some(victim) => {
                is_goal_pos_within_attack_range(list, ctx, object, test, victim, weapon)?
            }
            None => goal_pos_within_attack_range_to_position(
                list, ctx, object, test, victim_pos, weapon,
            )?,
        };
        let blocked = match victim {
            Some(victim) => is_attack_view_blocked_at(list, ctx, object, test, victim, victim_pos)?,
            None => is_attack_view_blocked_at_position(list, ctx, object, test, victim_pos)?,
        };
        if !in_range || blocked {
            continue;
        }
        let mut path = Path {
            cpop_countdown: crate::pathfind::path::MAX_CPOP,
            ..Path::default()
        };
        path.prepend_node(test, layer);
        path.prepend_node(cur, layer);
        let first = path.first().expect("a node");
        let next = path.nodes[first].next;
        path.set_next_optimized(first, next);
        return Ok(Some(path));
    }
    let player = controlling_player(list, ctx, object);
    let is_human = ctx.players.players[player].player_type != PlayerType::Computer;
    list.pathfinder.set_all_passable(false);
    if find_hierarchical_path(
        list, ctx, is_human, surfaces, from, victim_pos, crusher, true,
    )?
    .is_none()
    {
        list.pathfinder.set_all_passable(true);
    }
    let attack_distance = match victim {
        Some(victim) => attack_distance(list, ctx, object, victim, weapon)?,
        None => attack_distance_to_position(list, ctx, object, weapon)?,
    } as i32
        + 3 * PATHFIND_CELL_SIZE_F as i32;
    let mut obj_pos = list.objects[object].position;
    if center {
        obj_pos[0] += PATHFIND_CELL_SIZE_F / 2.0;
        obj_pos[1] += PATHFIND_CELL_SIZE_F / 2.0;
    }
    let (start, _) = world_to_cell(list, obj_pos);
    let start_cell = list
        .pathfinder
        .on(layer, start[0], start[1])
        .expect("a clipped cell");
    if !list.pathfinder.allocate(start_cell) {
        return Ok(None);
    }
    list.pathfinder.start_pathfind(start_cell, None);
    let (victim_xy, _) = world_to_cell(list, goal_pos);
    let Some(goal) = list.pathfinder.on(LAYER_GROUND, victim_xy[0], victim_xy[1]) else {
        return Ok(None);
    };
    if goal != start_cell && !list.pathfinder.allocate(goal) {
        return Ok(None);
    }
    list.pathfinder.open_with(start_cell);
    list.pathfinder.closed_list = None;
    let s = Searcher {
        object,
        ignore: ignored_obstacle(list, object),
        surfaces,
        crusher,
        is_human,
        radius,
        center,
        infantry: is_infantry(list, ctx, object),
    };
    // `!victim` is always a view check; a victim high above the terrain needs
    // no view.
    let check_los = victim.is_none_or(|v| !is_significantly_above_terrain(list, ctx, v));
    let release = |pf: &mut Pathfinder, parent: usize| {
        if !pf.failover.use_fixed {
            if pf.c(goal).info.is_some() && !pf.on_list(goal) {
                pf.release(goal);
            }
            pf.clean_open_and_closed_lists();
        } else {
            pf.clean_open_and_closed_lists();
            pf.release(parent);
            pf.release(goal);
        }
    };
    let mut count = 0;
    let mut last_parent = start_cell;
    while let Some(mut parent) = list.pathfinder.pop_open() {
        last_parent = parent;
        let xy = list.pathfinder.xy(parent);
        let on = list.pathfinder.layer_of(parent);
        let cell_center = adjust_coord_to_cell(list, ctx, xy, center, on)?;
        let in_range = match victim {
            Some(victim) => {
                is_goal_pos_within_attack_range(list, ctx, object, cell_center, victim, weapon)?
            }
            None => goal_pos_within_attack_range_to_position(
                list,
                ctx,
                object,
                cell_center,
                victim_pos,
                weapon,
            )?,
        };
        if in_range && check_destination(list, ctx, object, xy, on, radius, center)? {
            let mut blocked = check_los
                && match victim {
                    Some(victim) => is_attack_view_blocked_at(
                        list,
                        ctx,
                        object,
                        cell_center,
                        victim,
                        victim_pos,
                    )?,
                    None => is_attack_view_blocked_at_position(
                        list,
                        ctx,
                        object,
                        cell_center,
                        victim_pos,
                    )?,
                };
            if parent == start_cell {
                blocked = true;
            } else {
                let (dx, dy) = (cell_center[0] - obj_pos[0], cell_center[1] - obj_pos[1]);
                let half = PATHFIND_CELL_SIZE_F * 0.5;
                if dx * dx + dy * dy < half * half {
                    blocked = true;
                }
            }
            if !blocked {
                list.pathfinder.put_on_closed_list(parent);
                if kind_of!(thing, "VEHICLE") {
                    parent = strip_blocked_end(list, ctx, &s, parent);
                }
                let path =
                    build_actual_path(list, ctx, object, surfaces, from, parent, center, false)?;
                release(&mut list.pathfinder, parent);
                return Ok(Some(path));
            }
        }
        list.pathfinder.put_on_closed_list(parent);
        if count < ATTACK_CELL_LIMIT {
            check_change_layers(&mut list.pathfinder, parent);
            count += examine_neighboring_cells(
                list,
                ctx,
                &s,
                false,
                parent,
                Some(goal),
                start,
                attack_distance,
            )?;
        }
    }
    list.pathfinder.is_tunneling = false;
    release(&mut list.pathfinder, last_parent);
    Ok(None)
}

/// The end of a vehicle's attack path: back along the last dozen cells, past
/// the last one it cannot use, with its full radius past one blocked. A unit
/// standing idle there does not count, as it will move away.
pub(super) fn strip_blocked_end(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    s: &Searcher,
    parent: usize,
) -> usize {
    let mut last_blocked = None;
    let mut cur = Some(parent);
    let mut use_large_radius = false;
    let mut limit = 12;
    while let Some(at) = cur {
        limit -= 1;
        if limit < 0 {
            break;
        }
        let pf = &list.pathfinder;
        let probe = Searcher {
            object: s.object,
            ignore: s.ignore,
            surfaces: s.surfaces,
            crusher: s.crusher,
            is_human: s.is_human,
            radius: if use_large_radius { s.radius } else { 0 },
            center: if use_large_radius { s.center } else { true },
            infantry: is_infantry(list, ctx, s.object),
        };
        let unit_idle = pf.c(at).info.is_some_and(|info| {
            list.find(info.pos_unit).is_some_and(|unit| {
                ai_module(list, unit).is_some_and(|m| {
                    matches!(
                        &list.objects[unit].modules[m].state,
                        ModuleState::Ai(state) if state.is_idle()
                    )
                })
            })
        });
        let mut info = Movement::default();
        let movable = check_for_movement(
            list,
            ctx,
            &probe,
            pf.layer_of(at),
            pf.xy(at),
            false,
            &mut info,
        );
        let by_allies = !unit_idle && (info.ally_fixed_count > 0 || info.ally_goal);
        if !movable || info.enemy_fixed || by_allies {
            last_blocked = Some(at);
            use_large_radius = true;
        } else {
            use_large_radius = false;
        }
        cur = pf.parent_of(at);
    }
    last_blocked.map_or(parent, |blocked| {
        list.pathfinder.parent_of(blocked).unwrap_or(blocked)
    })
}
