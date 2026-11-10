// Based on EA's AISkirmishPlayer.cpp and TerrainLogic.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Skirmish AI base-defense placement (`AISkirmishPlayer::buildAIBaseDefense`
//! and `buildAIBaseDefenseStructure`). The defenses ring the base center on
//! the circle of its radius plus the side's extra distance, starting at the
//! `Center` approach path for the front and alternating the `Backdoor` and
//! `Flank` paths for the flanks. The client's bib feedback is omitted.
use crate::build_assistant::{is_location_legal_to_build, NO_OBJECT_OVERLAP, TERRAIN_RESTRICTIONS};
use crate::minefield::bounding_circle_radius;
use crate::object::{NewObjectContext, ObjectList};
use crate::player::{AiKind, PlayerType};
use std::io;

/// `PI`, as the original's `Real` arithmetic uses it.
const PI: f32 = std::f32::consts::PI;

/// `SKIRMISH_CENTER`.
const SKIRMISH_CENTER: &str = "Center";
/// `SKIRMISH_FLANK`.
const SKIRMISH_FLANK: &str = "Flank";
/// `SKIRMISH_BACKDOOR`.
const SKIRMISH_BACKDOOR: &str = "Backdoor";

/// `AISkirmishPlayer::buildAIBaseDefense`: the side's first base-defense
/// structure, placed on the front or flank. A campaign AI, a player with no
/// AI, a side with no `SideInfo` or a side info with no defense template does
/// nothing (the campaign AI's own override only logs in the original).
pub fn build_ai_base_defense(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    flank: bool,
) -> io::Result<()> {
    if !is_skirmish_ai(ctx, player) {
        return Ok(());
    }
    let template_name = ctx
        .ai_data
        .side_info(&ctx.players.players[player].side)
        .map(|info| info.base_defense_structure1.clone());
    let Some(template_name) = template_name else {
        return Ok(());
    };
    if template_name.is_empty() {
        return Ok(());
    }
    build_ai_base_defense_structure(list, ctx, player, &template_name, flank)
}

/// `getClosestWaypointOnPath`: the first of the nearest in the list, its
/// labels compared case-insensitively. An empty label finds none.
fn closest_waypoint_on_path(
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
    label: &str,
) -> Option<usize> {
    if label.is_empty() {
        return None;
    }
    let mut closest: Option<(usize, f32)> = None;
    for (i, way) in ctx.terrain?.waypoints.iter().enumerate() {
        if !way
            .path_labels
            .iter()
            .any(|l| l.eq_ignore_ascii_case(label.as_bytes()))
        {
            continue;
        }
        let [x, y, _] = way.location;
        let dist = (x - pos[0]) * (x - pos[0]) + (y - pos[1]) * (y - pos[1]);
        if closest.is_none_or(|(_, best)| dist < best) {
            closest = Some((i, dist));
        }
    }
    closest.map(|(i, _)| i)
}

/// `AISkirmishPlayer::getMyEnemyPlayerIndex`: the current enemy, else the
/// first human player (none when there is no human, whose structure bounds
/// are then the original's zero bounds).
fn my_enemy_player_index(ctx: &NewObjectContext<'_>, player: usize) -> Option<usize> {
    if let Some(enemy) = ctx.players.players[player].current_enemy {
        return Some(enemy);
    }
    (0..ctx.players.player_count)
        .find(|&index| ctx.players.players[index].player_type == PlayerType::Human)
}

fn is_skirmish_ai(ctx: &NewObjectContext<'_>, player: usize) -> bool {
    ctx.players.players[player]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == AiKind::Skirmish)
}

/// `AISkirmishPlayer::buildAIBaseDefenseStructure`: place one defense at the
/// next front or flank angle, then ask the player for a priority build. The
/// counter advances even when the site is blocked; an angle past 60 degrees
/// ends the attempt without advancing it. A template the thing factory does
/// not know does nothing.
pub fn build_ai_base_defense_structure(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    template_name: &[u8],
    flank: bool,
) -> io::Result<()> {
    if !is_skirmish_ai(ctx, player) {
        return Ok(());
    }
    let Some(plan) = ctx.things.find_index(template_name) else {
        return Ok(());
    };
    let structure_radius = bounding_circle_radius(&ctx.things.templates[plan].geometry);
    let placement_angle = ctx.things.templates[plan].placement_view_angle;
    loop {
        let mp_start = ctx.players.players[player].mp_start_index.wrapping_add(1);
        let path_label = if flank {
            let counter = ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a skirmish computer player")
                .cur_flank_base_defense;
            if counter & 1 != 0 {
                format!("{SKIRMISH_FLANK}{mp_start}")
            } else {
                format!("{SKIRMISH_BACKDOOR}{mp_start}")
            }
        } else {
            format!("{SKIRMISH_CENTER}{mp_start}")
        };

        let base_center = ctx.players.players[player]
            .ai
            .as_ref()
            .expect("a skirmish computer player")
            .base_center;
        let mut goal_pos = [base_center[0], base_center[1], 0.0];
        if let Some(way) = closest_waypoint_on_path(ctx, goal_pos, &path_label) {
            goal_pos = ctx
                .terrain
                .expect("the waypoints came from the terrain")
                .waypoints[way]
                .location;
        } else if flank {
            return Ok(());
        } else {
            let (lo, hi) = my_enemy_player_index(ctx, player)
                .filter(|&enemy| enemy < ctx.players.players.len())
                .map_or(([0.0; 2], [0.0; 2]), |enemy| {
                    crate::ai_player::player_structure_bounds(list, ctx, enemy)
                });
            goal_pos[0] = lo[0] + (hi[0] - lo[0]) / 2.0;
            goal_pos[1] = lo[1] + (hi[1] - lo[1]) / 2.0;
        }

        let mut offset = [goal_pos[0] - base_center[0], goal_pos[1] - base_center[1]];
        let length = (offset[0] * offset[0] + offset[1] * offset[1]).sqrt();
        if length != 0.0 {
            offset[0] /= length;
            offset[1] /= length;
        }
        let defense_distance = ctx.players.players[player]
            .ai
            .as_ref()
            .expect("a skirmish computer player")
            .base_radius
            + ctx.ai_data.skirmish_base_defense_extra_distance;
        offset[0] *= defense_distance;
        offset[1] *= defense_distance;

        let base_circumference = 2.0 * PI * defense_distance;
        let angle_offset = 2.0 * PI * (structure_radius * 4.0 / base_circumference);

        let angle = {
            let ai = ctx.players.players[player]
                .ai
                .as_mut()
                .expect("a skirmish computer player");
            if flank {
                let selector = ai.cur_flank_base_defense >> 1;
                if ai.cur_flank_base_defense & 1 != 0 {
                    if selector & 1 != 0 {
                        ai.cur_left_flank_right_defense_angle -= angle_offset;
                        ai.cur_left_flank_right_defense_angle
                    } else {
                        let angle = ai.cur_left_flank_left_defense_angle;
                        ai.cur_left_flank_left_defense_angle += angle_offset;
                        angle
                    }
                } else if selector & 1 != 0 {
                    ai.cur_right_flank_right_defense_angle -= angle_offset;
                    ai.cur_right_flank_right_defense_angle
                } else {
                    let angle = ai.cur_right_flank_left_defense_angle;
                    ai.cur_right_flank_left_defense_angle += angle_offset;
                    angle
                }
            } else {
                let selector = ai.cur_front_base_defense;
                if selector & 1 != 0 {
                    ai.cur_front_right_defense_angle -= angle_offset;
                    ai.cur_front_right_defense_angle
                } else {
                    let angle = ai.cur_front_left_defense_angle;
                    ai.cur_front_left_defense_angle += angle_offset;
                    angle
                }
            }
        };

        if angle > PI / 3.0 {
            break;
        }
        // `buildPos.x += offset.x*c - offset.y*s` evaluates the offset
        // expression first and rounds the sum once when added to the
        // base center (`reference/ea-AISkirmishPlayer.cpp:690-692`). The
        // compiled code keeps `FSIN` and `FCOS` on the x87 stack
        // (`0x76f042`, `0x76f07f`-`0x76f0a7`), and precision control does
        // not round them, so each product takes the extended sine and
        // cosine.
        let (s, c) = iron_dunes_core::fast_math::x87_sin_cos_ext(angle);
        let mul = iron_dunes_core::fast_math::x87_mul_ext;
        let build_pos = [
            base_center[0] + (mul(offset[0], c) - mul(offset[1], s)),
            base_center[1] + (mul(offset[1], c) + mul(offset[0], s)),
            0.0,
        ];
        let can_build = is_location_legal_to_build(
            list,
            ctx,
            build_pos,
            plan,
            placement_angle,
            TERRAIN_RESTRICTIONS | NO_OBJECT_OVERLAP,
            None,
            player,
        )?;
        {
            let ai = ctx.players.players[player]
                .ai
                .as_mut()
                .expect("a skirmish computer player");
            if flank {
                ai.cur_flank_base_defense += 1;
            } else {
                ai.cur_front_base_defense += 1;
            }
        }
        if can_build {
            crate::player::add_to_priority_build_list(
                ctx,
                player,
                template_name,
                build_pos,
                placement_angle,
            );
            break;
        }
    }
    Ok(())
}
