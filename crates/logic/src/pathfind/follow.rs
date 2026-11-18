// Based on EA's AIPathfind.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Following a path: `Path::computePointOnPath`, where
//! along its optimized path a unit heads and how far it has to go.
use super::path::{Path, PointOnPath, MAX_CPOP};
use super::search::is_line_passable;
use super::PATHFIND_CELL_SIZE_F;
use crate::logic_crc::with_crc_debug;
use crate::object::{NewObjectContext, ObjectList, LAYER_GROUND};
use std::io;

/// `PATHFIND_CLOSE_ENOUGH`.
pub const PATHFIND_CLOSE_ENOUGH: f32 = 1.0;

/// `isReallyClose`: within a tenth on each axis.
fn is_really_close(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= 0.1)
}

/// `DebugDescribeObject`
/// (`reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Object.cpp:155-177`).
pub(crate) fn debug_describe_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> String {
    let o = &list.objects[object];
    let template = String::from_utf8_lossy(&ctx.things.templates[o.template].name);
    let team = &ctx.teams.teams[o.team];
    let player = ctx.teams.prototypes[team.prototype].owner;
    let display_name = ctx
        .players
        .players
        .get(player)
        .map(|p| String::from_utf16_lossy(&p.display_name))
        .unwrap_or_default();
    if o.name.is_empty() {
        format!(
            "Object {} [{template}, owned by player {player} ({display_name})]",
            o.id
        )
    } else {
        format!(
            "Object {} ({}) [{template}, owned by player {player} ({display_name})]",
            o.id,
            String::from_utf8_lossy(&o.name)
        )
    }
}

/// One `dumpCoord3D` line
/// (`reference/checkouts/community/Core/GameEngine/Source/Common/CRCDebug.cpp:287-295`).
pub(crate) fn dump_coord_3d(name: &str, value: [f32; 3], file: &str, line: u32) {
    with_crc_debug(|debug| {
        if let Some(debug) = debug {
            debug.log(format!(
                "dumpCoord3D() {file}:{line} {name} {:08X} {:08X} {:08X}",
                value[0].to_bits(),
                value[1].to_bits(),
                value[2].to_bits()
            ));
        }
    });
}

/// One `CRCDEBUG_LOG` line from `Path::computePointOnPath`, made only when
/// a CRC debug log is open.
fn path_log(line: impl FnOnce() -> String) {
    with_crc_debug(|debug| {
        if let Some(debug) = debug {
            debug.log(line());
        }
    });
}

/// `Path::computePointOnPath` (the start of the search is always the path's head, `CPOP_STARTS_FROM_PREV_SEG` being
/// off). The same point as last time, if the unit is really close to
/// where it was, comes back up to `MAX_CPOP` times. Otherwise the
/// closest point on the optimized path is found, segment by segment (a
/// point past a segment's end that is not the last is left to the
/// next), and the unit heads from the start of that segment: to its end
/// if it reaches it in a passable line, or the middle of the next
/// segment if past half way (or within a unit of the end) and that is
/// passable too and the end can be optimized past; else, far off the
/// path, half way along what is left of the segment if passable; else
/// farther along the segment the closer it is to the path, or the node
/// after next when it is right on the point. The distance left is the
/// path's length past the closest point, or the straight distance to
/// the point headed for if longer (beyond `PATHFIND_CLOSE_ENOUGH`).
pub(crate) fn compute_point_on_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    surfaces: u32,
    path: &mut Path,
    pos: [f32; 3],
) -> io::Result<PointOnPath> {
    path_log(|| {
        format!(
            "Path::computePointOnPath() for {}",
            debug_describe_object(list, ctx, object)
        )
    });
    let mut out = PointOnPath {
        layer: LAYER_GROUND,
        ..PointOnPath::default()
    };
    let Some(head) = path.head else {
        path.cpop_valid = false;
        return Ok(out);
    };
    out.layer = path.nodes[head].layer;
    if path.cpop_valid && path.cpop_countdown > 0 && is_really_close(pos, path.cpop_in) {
        path.cpop_countdown -= 1;
        path_log(|| "Path::computePointOnPath() end because we're really close".to_string());
        return Ok(path.cpop_out);
    }
    path.cpop_countdown = MAX_CPOP;
    let at = |n: usize| path.nodes[n].position;
    let segment = |n: usize| {
        (
            path.nodes[n].next_optimized_dir,
            path.nodes[n].next_optimized_dist,
        )
    };
    out.pos_on_path = at(path.tail.expect("a last node"));
    let mut close_node = None;
    let mut close_dist_sqr = 99_999_999.9f32;
    let mut total_path_length = 0.0f32;
    let mut length_along_path_to_pos = 0.0f32;
    let mut prev = head;
    let (mut dir, mut len) = segment(prev);
    let mut node = path.nodes[prev].next_optimized;
    while let Some(n) = node {
        let (prev_pos, node_pos) = (at(prev), at(n));
        let to_pos = [pos[0] - prev_pos[0], pos[1] - prev_pos[1]];
        let mut along = dir[0] * to_pos[0] + dir[1] * to_pos[1];
        let point;
        if along < 0.0 {
            along = 0.0;
            point = prev_pos;
        } else if along > len {
            if path.nodes[n].next_optimized.is_none() {
                along = len;
                point = node_pos;
            } else {
                total_path_length += len;
                prev = n;
                (dir, len) = segment(n);
                node = path.nodes[n].next_optimized;
                continue;
            }
        } else {
            point = [
                prev_pos[0] + along * dir[0],
                prev_pos[1] + along * dir[1],
                0.0,
            ];
        }
        let offset = [pos[0] - point[0], pos[1] - point[1]];
        let offset_dist_sqr = offset[0] * offset[0] + offset[1] * offset[1];
        if offset_dist_sqr < close_dist_sqr {
            close_dist_sqr = offset_dist_sqr;
            close_node = Some(prev);
            out.pos_on_path = point;
            length_along_path_to_pos = total_path_length + along;
        }
        total_path_length += len;
        prev = n;
        dump_coord_3d("&pointOnPath", point, "path.cpp", 655);
        (dir, len) = segment(n);
        node = path.nodes[n].next_optimized;
    }
    if let Some((close, next)) =
        close_node.and_then(|c| path.nodes[c].next_optimized.map(|next| (c, next)))
    {
        // A layer above the ground, among the nodes around it, is the
        // unit's.
        if path.nodes[close]
            .prev
            .is_some_and(|p| path.nodes[p].layer > LAYER_GROUND)
            || path.nodes[close].layer > LAYER_GROUND
        {
            out.layer = path.nodes[close].layer;
        }
        if path.nodes[next].layer > LAYER_GROUND {
            out.layer = path.nodes[next].layer;
        }
        let (dir, len) = segment(close);
        let (next_pos, close_pos) = (at(next), at(close));
        let to_pos = [pos[0] - close_pos[0], pos[1] - close_pos[1]];
        let mut along = dir[0] * to_pos[0] + dir[1] * to_pos[1];
        if along < 0.0 {
            along = 0.0;
        }
        let to_dist_sqr = to_pos[0] * to_pos[0] + to_pos[1] * to_pos[1];
        let offset_dist_sq = to_dist_sqr - along * along;
        let offset_dist = if offset_dist_sq <= 0.0 {
            0.0
        } else {
            offset_dist_sq.sqrt()
        };
        let max_path_error_inv = 1.0 / (3.0 * PATHFIND_CELL_SIZE_F);
        let mut k = (offset_dist * max_path_error_inv).min(1.0);
        let mut got_pos = false;
        path_log(|| "Path::computePointOnPath() calling isLinePassable() 1".to_string());
        if is_line_passable(
            list, ctx, object, surfaces, out.layer, pos, next_pos, false, true,
        )? {
            out.pos_on_path = next_pos;
            got_pos = true;
            let mut try_ahead = along > len * 0.5;
            if !path.nodes[next].can_optimize
                || path.nodes[close].layer != path.nodes[next].layer
                || list.objects[object].layer != LAYER_GROUND
            {
                try_ahead = false;
            }
            let mut very_close = false;
            if len - along < 1.0 {
                try_ahead = true;
                very_close = true;
            }
            if try_ahead {
                if let Some(after) = path.nodes[next].next_optimized {
                    let after_pos = at(after);
                    let middle = |a: usize| (next_pos[a] + after_pos[a]) * 0.5;
                    let try_pos = [middle(0), middle(1), next_pos[2]];
                    path_log(|| {
                        "Path::computePointOnPath() calling isLinePassable() 2".to_string()
                    });
                    if very_close
                        || is_line_passable(
                            list,
                            ctx,
                            object,
                            surfaces,
                            path.nodes[next].layer,
                            pos,
                            try_pos,
                            false,
                            true,
                        )?
                    {
                        out.pos_on_path = try_pos;
                    }
                }
            }
        } else if k > 0.5 {
            let try_dist = along + 0.5 * (len - along);
            out.pos_on_path = [
                close_pos[0] + try_dist * dir[0],
                close_pos[1] + try_dist * dir[1],
                close_pos[2],
            ];
            path_log(|| "Path::computePointOnPath() calling isLinePassable() 3".to_string());
            if is_line_passable(
                list,
                ctx,
                object,
                surfaces,
                out.layer,
                pos,
                out.pos_on_path,
                false,
                true,
            )? {
                k = 0.5;
                got_pos = true;
            }
        }
        along += (1.0 - k) * (len - along);
        if !got_pos {
            if along > len {
                out.pos_on_path = next_pos;
            } else {
                out.pos_on_path = [
                    close_pos[0] + along * dir[0],
                    close_pos[1] + along * dir[1],
                    close_pos[2],
                ];
                let dx = (pos[0] - out.pos_on_path[0]).abs();
                let dy = (pos[1] - out.pos_on_path[1]).abs();
                if dx < 1.0 && dy < 1.0 {
                    if let Some(after) = path.nodes[next].next_optimized {
                        out.pos_on_path = at(after);
                    }
                }
            }
        }
    }
    out.dist_along_path = total_path_length - length_along_path_to_pos;
    let delta = [out.pos_on_path[0] - pos[0], out.pos_on_path[1] - pos[1]];
    let len_delta = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
    if len_delta > out.dist_along_path && out.dist_along_path > PATHFIND_CLOSE_ENOUGH {
        out.dist_along_path = len_delta;
    }
    path.cpop_in = pos;
    path.cpop_out = out;
    path.cpop_valid = true;
    path_log(|| "Path::computePointOnPath() end".to_string());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic_crc::{set_crc_debug, take_crc_debug, CrcDebug};

    /// The community build's `dumpCoord3D` text, as the Kana trace writes it
    /// (`DebugFrame_000004.txt`: `... &pointOnPath 45287000 44FE6000 00000000`).
    #[test]
    fn dump_coord_uses_the_retail_text() {
        set_crc_debug(Some(CrcDebug::new(4)));
        dump_coord_3d(
            "&pointOnPath",
            [
                f32::from_bits(0x4528_7000),
                f32::from_bits(0x44FE_6000),
                0.0,
            ],
            "path.cpp",
            655,
        );
        path_log(|| "Path::computePointOnPath() end".to_string());
        let debug = take_crc_debug().expect("the sink is installed");
        assert_eq!(
            debug.lines,
            [
                "dumpCoord3D() path.cpp:655 &pointOnPath 45287000 44FE6000 00000000",
                "Path::computePointOnPath() end",
            ]
        );
    }
}
