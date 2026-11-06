//! Skirmish AI supply-center placement and nearest-team building.
//!
//! Ports `AIPlayer::buildBySupplies` (`reference/ea-AIPlayer.cpp:1850-1968`)
//! and `AIPlayer::buildSpecificBuildingNearestTeam`
//! (`reference/ea-AIPlayer.cpp:2077-2172`), including their shared square
//! wiggle search and the retail quirk that an initially legal team position
//! adds no build-list entry.

use crate::ai_player::{find_supply_center, get_ai_enemy, player_structure_bounds};
use crate::build_assistant::{
    is_location_legal_to_build, CLEAR_PATH, NO_OBJECT_OVERLAP, TERRAIN_RESTRICTIONS,
};
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::object::{NewObjectContext, ObjectList};
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::player::{add_to_priority_build_list, AiKind};
use crate::script_engine::skirmish_enemy_player;
use std::io;

/// `SUPPLY_CENTER_CLOSE_DIST`: the original's twenty pathfind cells.
const SUPPLY_CENTER_CLOSE_DIST: f32 = 20.0 * PATHFIND_CELL_SIZE_F;

/// `Coord2D::normalize`: a zero vector is left alone.
fn normalize_2d(v: [f32; 2]) -> [f32; 2] {
    let length = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if length != 0.0 {
        [v[0] / length, v[1] / length]
    } else {
        v
    }
}

/// The square wiggle shared by `buildBySupplies` and
/// `buildSpecificBuildingNearestTeam`: from the centre out to
/// `2 * SUPPLY_CENTER_CLOSE_DIST`, in steps of two pathfind cells, trying
/// the horizontal then the vertical edge of each square. Each probe is a
/// `NO_OBJECT_OVERLAP` check with terrain and path restrictions; the first
/// legal probe wins. `buildSpecificBuildingNearestTeam`'s second probe of
/// each pair does not break its inner loop, so `stop_on_second_probe`
/// distinguishes that original difference. `None` is the original's
/// `valid == false`.
fn wiggle_location(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    location: [f32; 3],
    plan: usize,
    angle: f32,
    player: usize,
    stop_on_second_probe: bool,
) -> io::Result<Option<[f32; 3]>> {
    let mut valid = false;
    let mut new_pos = location;
    let mut pos_offset = 0.0f32;
    while pos_offset < 2.0 * SUPPLY_CENTER_CLOSE_DIST {
        let offset = pos_offset / 2.0;
        let y = location[1] - offset;
        let mut x_pos = location[0] - offset;
        while x_pos <= location[0] + offset {
            new_pos[0] = x_pos;
            new_pos[1] = y;
            valid = is_location_legal_to_build(
                list,
                ctx,
                new_pos,
                plan,
                angle,
                CLEAR_PATH | TERRAIN_RESTRICTIONS | NO_OBJECT_OVERLAP,
                None,
                player,
            )?;
            if valid {
                break;
            }
            new_pos[1] = y + pos_offset;
            valid = is_location_legal_to_build(
                list,
                ctx,
                new_pos,
                plan,
                angle,
                CLEAR_PATH | TERRAIN_RESTRICTIONS | NO_OBJECT_OVERLAP,
                None,
                player,
            )?;
            if stop_on_second_probe && valid {
                break;
            }
            x_pos += PATHFIND_CELL_SIZE_F;
        }
        if valid {
            break;
        }
        x_pos = location[0] - offset;
        let mut y_pos = location[1] - offset;
        while y_pos <= location[1] + offset {
            new_pos[0] = x_pos;
            new_pos[1] = y_pos;
            valid = is_location_legal_to_build(
                list,
                ctx,
                new_pos,
                plan,
                angle,
                CLEAR_PATH | TERRAIN_RESTRICTIONS | NO_OBJECT_OVERLAP,
                None,
                player,
            )?;
            if valid {
                break;
            }
            new_pos[0] = x_pos + pos_offset;
            valid = is_location_legal_to_build(
                list,
                ctx,
                new_pos,
                plan,
                angle,
                CLEAR_PATH | TERRAIN_RESTRICTIONS | NO_OBJECT_OVERLAP,
                None,
                player,
            )?;
            if stop_on_second_probe && valid {
                break;
            }
            y_pos += PATHFIND_CELL_SIZE_F;
        }
        if valid {
            break;
        }
        pos_offset += 2.0 * PATHFIND_CELL_SIZE_F;
    }
    Ok(valid.then_some(new_pos))
}

/// `AIPlayer::buildBySupplies`: put `template_name` by the best supply
/// warehouse (or the remembered warehouse for a non-cash generator), offset
/// from the warehouse toward the base or, for a defensive structure, toward
/// the enemy's structure centre. A failed `NO_OBJECT_OVERLAP` check runs the
/// square wiggle, but the original still adds the original location when no
/// wiggle position is legal. The entry is always added at the head; the
/// warehouse is remembered afterwards.
pub fn build_by_supplies(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    minimum_cash: i32,
    template_name: &[u8],
) -> io::Result<()> {
    if ctx.players.players[player].ai.is_none() {
        return Ok(());
    }
    let template = ctx.things.find_index(template_name);
    // `findSupplyCenter` asks the virtual `getAiEnemy`: only an
    // `AISkirmishPlayer` acquires one, while the base `AIPlayer` returns
    // null, so a campaign computer applies no 60/40 enemy filter.
    let skirmish = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .kind
        == AiKind::Skirmish;
    let enemy = if skirmish {
        get_ai_enemy(list, ctx, player)
    } else {
        None
    };
    let mut warehouse = find_supply_center(list, ctx, player, minimum_cash, enemy)?;
    let Some(template) = template else {
        return Ok(());
    };
    let cash_generator = is_kind_of(&ctx.things.templates[template], "CASH_GENERATOR");
    if !cash_generator {
        // Build by the current warehouse.
        let current = ctx.players.players[player]
            .ai
            .as_ref()
            .expect("a computer player")
            .cur_warehouse_id;
        if let Some(object) = list.find(current) {
            warehouse = Some(object);
        }
    }
    let Some(warehouse) = warehouse else {
        return Ok(());
    };

    let warehouse_position = list.objects[warehouse].position;
    let base_center = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .base_center;
    // Offset back towards the base.
    let mut offset = normalize_2d([
        warehouse_position[0] - base_center[0],
        warehouse_position[1] - base_center[1],
    ]);
    let mut radius = 3.0 * PATHFIND_CELL_SIZE_F;
    if !cash_generator {
        // It's probably a defensive structure: build towards the enemy.
        // This is the script engine's current player's enemy, or that
        // player's first human fallback, not this AI's own `getAiEnemy`.
        let script_enemy = if list.scripts.is_some() {
            skirmish_enemy_player(list, ctx)
        } else {
            None
        };
        let enemy_center = match script_enemy {
            Some(enemy) => {
                let (lo, hi) = player_structure_bounds(list, ctx, enemy);
                [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5]
            }
            // A script's current player with no enemy falls back to the
            // first human. Only when no such player exists would the
            // original dereference null; keep the arithmetic deterministic
            // at the origin for this port-only case.
            None => [0.0, 0.0],
        };
        offset = normalize_2d([
            warehouse_position[0] - enemy_center[0],
            warehouse_position[1] - enemy_center[1],
        ]);
        radius = bounding_circle_radius(&list.objects[warehouse].geometry);
    }
    let mut location = warehouse_position;
    location[0] -= offset[0] * radius;
    location[1] -= offset[1] * radius;
    let angle = ctx.things.templates[template].placement_view_angle;

    // Validate the position. The original's `valid` starts false and is
    // only set inside the wiggle; an initially legal location therefore
    // keeps the already-offset `location`, exactly as it does.
    if !is_location_legal_to_build(
        list,
        ctx,
        location,
        template,
        angle,
        NO_OBJECT_OVERLAP,
        None,
        player,
    )? {
        if let Some(found) = wiggle_location(list, ctx, location, template, angle, player, true)? {
            location = found;
        }
    }
    // All build list locations are ground relative.
    location[2] = 0.0;
    add_to_priority_build_list(ctx, player, template_name, location, angle);
    ctx.players.players[player]
        .ai
        .as_mut()
        .expect("a computer player")
        .cur_warehouse_id = list.objects[warehouse].id;
    Ok(())
}

/// `AIPlayer::buildSpecificBuildingNearestTeam`: put `template_name` at the
/// team's estimated position, which the original defines as the first member
/// of the team's member list. A missing template or team, and a team with no
/// member, does nothing. Only a wiggle position is added: an initially legal
/// position leaves `valid` false in the original and adds no entry.
pub fn build_specific_building_nearest_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    template_name: &[u8],
    team: usize,
) -> io::Result<()> {
    if ctx.players.players[player].ai.is_none() {
        return Ok(());
    }
    let Some(template) = ctx.things.find_index(template_name) else {
        return Ok(());
    };
    let Some(team) = ctx.teams.teams.get(team) else {
        return Ok(());
    };
    // `Team::getEstimateTeamPosition` returns the first member of the team
    // member list. The Rust list is newest first, like the original's
    // `prependTo_TeamMemberList`, so its first element is the same object.
    let Some(&first) = team.members.first() else {
        return Ok(());
    };
    let Some(object) = list.objects.get(first) else {
        return Ok(());
    };
    let location = object.position;

    let base_center = ctx.players.players[player]
        .ai
        .as_ref()
        .expect("a computer player")
        .base_center;
    // The original computes this offset towards the base but never uses it
    // here; keeping the calculation documents the source order without an
    // observable effect.
    let _offset = normalize_2d([location[0] - base_center[0], location[1] - base_center[1]]);
    let angle = ctx.things.templates[template].placement_view_angle;

    // `valid` starts false and is only set by the wiggle. An initially legal
    // location therefore adds nothing, the retail behaviour.
    if !is_location_legal_to_build(
        list,
        ctx,
        location,
        template,
        angle,
        NO_OBJECT_OVERLAP,
        None,
        player,
    )? {
        // This original's inner loops do not break on their second probe.
        if let Some(mut found) =
            wiggle_location(list, ctx, location, template, angle, player, false)?
        {
            // All build list locations are ground relative.
            found[2] = 0.0;
            add_to_priority_build_list(ctx, player, template_name, found, angle);
        }
    }
    Ok(())
}
