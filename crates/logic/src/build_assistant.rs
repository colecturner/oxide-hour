// Based on EA's BuildAssistant.cpp, PartitionManager.cpp and
// DozerAIUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `BuildAssistant`'s question of whether a structure may go somewhere,
//! and `PartitionManager::findPositionAround`, which a builder uses to
//! choose where to work. The bibs their failures show are the client's.
use crate::ai_player::potential_collisions;
use crate::collide::{geom_collides_with_geom, CollideInfo};
use crate::contain::relationship;
use crate::destroy::destroy_object;
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::ModuleState;
use crate::object::{layer_for_destination, NewObjectContext, ObjectList};
use crate::partition::{self, real_to_int_ceil};
use crate::pathfind::destination::{
    client_safe_quick_does_path_exist, client_safe_quick_does_path_exist_for_ui,
};
use crate::pathfind::{
    ai_module, maximum_pathfind_extent, remove_object_from_pathfind_map, CellType,
    PATHFIND_CELL_SIZE_F,
};
use crate::player::{AiKind, Relationship};
use crate::terrain::ground_height;
use crate::upgrade::controlling_player;
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use iron_dunes_map::sides::BuildListInfo;
use std::f32::consts::{PI, TAU};
use std::io;

/// `LocalLegalToBuildOptions`.
pub const TERRAIN_RESTRICTIONS: u32 = 0x01;
pub const CLEAR_PATH: u32 = 0x02;
pub const NO_OBJECT_OVERLAP: u32 = 0x04;
/// Ignored by the port as by retail's `isLocationLegalToBuild`, which
/// always asks `isQuickPathAvailable` for `CLEAR_PATH`.
pub const USE_QUICK_PATHFIND: u32 = 0x08;
pub const SHROUD_REVEALED: u32 = 0x10;
pub const NO_ENEMY_OBJECT_OVERLAP: u32 = 0x20;

/// `OBJECT_STATUS_IS_USING_ABILITY`.
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;

/// `MAP_XY_FACTOR`.
const MAP_XY_FACTOR: f32 = 10.0;

fn geometry_type(name: &str) -> usize {
    GEOMETRY_NAMES
        .iter()
        .position(|n| *n == name)
        .expect("a geometry type")
}

/// A box of the given radii, `set(GEOMETRY_BOX, false, 40, ...)`.
fn box_of(major_radius: f32, minor_radius: f32) -> GeometryInfo {
    GeometryInfo {
        geometry_type: geometry_type("BOX"),
        is_small: false,
        height: 40.0,
        major_radius,
        minor_radius,
    }
}

/// `BuildAssistant::isLocationClearOfObjects` for a builder, or without
/// one for a scripted placement. Any object the site overlaps blocks it if
/// an ally is using an ability or its AI is in the busy state (Patch 1.01,
/// ea-BuildAssistant.cpp:704-711), or if the
/// object is immobile (only an enemy, when checking only for enemies, and
/// only with a builder), disabled or an enemy of the builder; what building
/// clears, mines and inert things never do. Without a builder the
/// relationship is neutral, so only immobile or disabled objects block and
/// the enemy test does not run. Unless checking only for enemies, no
/// structure's bounds may meet the site's, nor, with an immobile
/// structure, may their factory exits meet each other or the other's
/// bounds. Skirmish players keep some room around their buildings. The
/// original's slip of widening the other's bounds by this site's extra
/// width is kept.
#[allow(clippy::too_many_arguments)]
fn is_location_clear_of_objects(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
    plan: usize,
    angle: f32,
    builder: impl Into<Option<usize>>,
    options: u32,
    player: Option<usize>,
) -> io::Result<bool> {
    let builder: Option<usize> = builder.into();
    let thing = &ctx.things.templates[plan];
    let only_enemies = options == NO_ENEMY_OBJECT_OVERLAP;
    for them in potential_collisions(list, thing.geometry, pos, angle, false)? {
        let rel = match builder {
            Some(builder) => relationship(list, ctx, builder, them),
            None => Relationship::Neutral,
        };
        let o = &list.objects[them];
        let their_thing = &ctx.things.templates[o.template];
        // Patch 1.01: a busy ally (an ability's packing, a hack) is not moved
        // off the site; it blocks it.
        if rel == Relationship::Allies
            && (o.status & OBJECT_STATUS_IS_USING_ABILITY != 0
                || ai_module(list, them).is_some_and(|m| crate::ai::ai(list, them, m).is_busy()))
        {
            return Ok(false);
        }
        if crate::ai_player::is_removable_for_construction(list, ctx, them)
            || is_kind_of(their_thing, "MINE")
            || is_kind_of(their_thing, "INERT")
        {
            continue;
        }
        if is_kind_of(their_thing, "IMMOBILE") {
            if only_enemies && builder.is_some() && rel != Relationship::Enemies {
                continue;
            }
            return Ok(false);
        }
        if o.disabled_mask != 0 || (builder.is_some() && rel == Relationship::Enemies) {
            return Ok(false);
        }
    }
    if only_enemies {
        return Ok(true);
    }

    let own = thing.geometry;
    let range = 2.0 * (own.major_radius + own.minor_radius);
    let structures = partition::objects_in_range_of_position_2d(list, pos, range, |other| {
        Ok(is_kind_of(
            &ctx.things.templates[list.objects[other].template],
            "STRUCTURE",
        ))
    })?;
    let mut my_exit_width = thing.factory_exit_width;
    let mut my_extra_width = thing.factory_extra_bib_width;
    let skirmish = player.is_some_and(|player| {
        ctx.players.players[player]
            .ai
            .as_ref()
            .is_some_and(|ai| ai.kind == AiKind::Skirmish)
    });
    if skirmish && my_extra_width < 3.0 * PATHFIND_CELL_SIZE_F {
        // Skirmish ai adds a little extra around the edges so it doesn't
        // build itself into a corner.
        my_extra_width = 3.0 * PATHFIND_CELL_SIZE_F;
        my_exit_width = (my_exit_width - my_extra_width).max(0.0);
    }
    let is_box = |g: &GeometryInfo| g.geometry_type == geometry_type("BOX");
    let mut my_bounds = own;
    my_bounds.major_radius += my_extra_width;
    if is_box(&my_bounds) {
        my_bounds.minor_radius += my_extra_width;
    } else {
        my_bounds = box_of(my_bounds.major_radius, my_bounds.major_radius);
    }
    let mut my_geom = own;
    if !is_box(&my_geom) {
        my_geom.minor_radius = my_geom.major_radius;
    }
    my_geom.major_radius = my_exit_width / 2.0;
    let check_my_exit = my_exit_width > 0.0;
    let mut my_exit = pos;
    if check_my_exit {
        let offset = own.major_radius + my_exit_width / 2.0;
        // The cosine stays on the x87 stack; the sine is stored first
        // (`0x5ffeaf`-`0x5fff01`).
        my_exit[0] += iron_dunes_core::fast_math::x87_mul_ext(
            offset,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
        );
        my_exit[1] += iron_dunes_core::fast_math::x87_sin(angle) * offset;
    }
    let collide = |a: ([f32; 3], GeometryInfo, f32), b: ([f32; 3], GeometryInfo, f32)| {
        geom_collides_with_geom(
            &CollideInfo {
                position: a.0,
                geom: a.1,
                angle: a.2,
            },
            &CollideInfo {
                position: b.0,
                geom: b.1,
                angle: b.2,
            },
        )
    };
    for them in structures {
        if crate::ai_player::is_removable_for_construction(list, ctx, them) {
            continue;
        }
        let o = &list.objects[them];
        let their_thing = &ctx.things.templates[o.template];
        let his_exit_width = their_thing.factory_exit_width;
        let his_extra_width = their_thing.factory_extra_bib_width;
        let mut his_bounds = o.geometry;
        his_bounds.major_radius += his_extra_width;
        if is_box(&his_bounds) {
            his_bounds.minor_radius += my_extra_width;
        } else {
            his_bounds = box_of(his_bounds.major_radius, his_bounds.major_radius);
        }
        let mut his_geom = o.geometry;
        his_geom.major_radius = his_exit_width / 2.0;
        if !is_box(&his_geom) {
            his_geom.minor_radius = o.geometry.major_radius;
        }
        let check_his_exit = his_exit_width > 0.0;
        let mut his_exit = o.position;
        if check_his_exit {
            let offset = o.geometry.major_radius + his_exit_width / 2.0;
            his_exit[0] += iron_dunes_core::fast_math::x87_mul_ext(
                offset,
                iron_dunes_core::fast_math::x87_sin_cos_ext(o.orientation).1,
            );
            his_exit[1] += iron_dunes_core::fast_math::x87_sin(o.orientation) * offset;
        }
        let him = (o.position, his_bounds, o.orientation);
        if collide(him, (pos, my_bounds, angle)) {
            return Ok(false);
        }
        if !check_my_exit && !check_his_exit && his_extra_width == 0.0 && my_extra_width == 0.0 {
            continue;
        }
        if is_kind_of(their_thing, "IMMOBILE") {
            let his_door = (his_exit, his_geom, o.orientation);
            let my_door = (my_exit, my_geom, angle);
            if (check_my_exit && collide(him, my_door))
                || (check_his_exit && collide(his_door, (pos, my_bounds, angle)))
                || (check_my_exit && check_his_exit && collide(his_door, my_door))
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `BuildAssistant::iterateFootprint`: samples over the site's footprint,
/// going one sample past the edge and snapping back onto it. A round site
/// keeps only the samples within its radius.
fn iterate_footprint(
    geometry: &GeometryInfo,
    angle: f32,
    pos: [f32; 3],
    resolution: f32,
    mut f: impl FnMut(f32, f32),
) {
    let round = geometry.geometry_type != geometry_type("BOX");
    let (half_height, half_width) = if round {
        let radius = bounding_circle_radius(geometry);
        (radius, radius)
    } else {
        (geometry.minor_radius, geometry.major_radius)
    };
    let (c, s) = (
        iron_dunes_core::fast_math::x87_cos(angle),
        iron_dunes_core::fast_math::x87_sin(angle),
    );
    let mut y = -half_height;
    while y < half_height + resolution {
        if y > half_height {
            y = half_height;
        }
        let mut x = -half_width;
        while x < half_width + resolution {
            if x > half_width {
                x = half_width;
            }
            let (vx, vy) = (c * x - s * y + pos[0], s * x + c * y + pos[1]);
            let (dx, dy) = (vx - pos[0], vy - pos[1]);
            if !round || (dx * dx + dy * dy).sqrt() <= half_width {
                f(vx, vy);
            }
            x += resolution;
        }
        y += resolution;
    }
}

/// `TERRAIN_RESTRICTIONS` of `isLocationLegalToBuild`, with its samples
/// (`checkSampleBuildLocation`), first coarse and then fine: none may lie
/// on a tile restricting construction, off the pathfinder's map, on water,
/// a cliff or impassable ground, or too near the map's edge, and the
/// heights among them must be near enough. (The original starts its
/// highest at the extent's lowest, 0, and its lowest at the extent's
/// highest; no height lies beyond them.)
fn terrain_allows(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
    plan: usize,
    angle: f32,
) -> io::Result<bool> {
    if layer_for_destination(list, ctx, pos)? != crate::object::LAYER_GROUND {
        return Ok(false);
    }
    let geometry = ctx.things.templates[plan].geometry;
    let hi = crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
    let edge = ctx.minefield.min_dist_from_edge_of_map_for_build;
    let allowed = ctx.minefield.allowed_height_variation_for_building;
    let mut restricted = false;
    let (mut hi_z, mut lo_z) = (0.0f32, f32::MAX);
    for resolution in [3.0 * MAP_XY_FACTOR, MAP_XY_FACTOR] {
        iterate_footprint(&geometry, angle, pos, resolution, |x, y| {
            if ctx.terrain.is_some_and(|t| t.restricts_construction(x, y)) {
                restricted = true;
            }
            let cell = |v: f32| {
                partition::real_to_int_floor(v * crate::pathfind::INV_PATHFIND_CELL_SIZE_F)
            };
            match list.pathfinder.cell(cell(x), cell(y)) {
                None => restricted = true,
                Some(c) => {
                    if matches!(
                        c.kind,
                        CellType::Water | CellType::Cliff | CellType::Impassable
                    ) {
                        restricted = true;
                    }
                }
            }
            let z = ground_height(ctx.terrain, x, y);
            lo_z = lo_z.min(z);
            hi_z = hi_z.max(z);
            if edge > 0.0 && (x < edge || x > hi[0] - edge || y < edge || y > hi[1] - edge) {
                restricted = true;
            }
        });
        if restricted || hi_z - lo_z > allowed {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `AISkirmishPlayer::newMap`'s build-list choice followed by
/// `adjustBuildList`: the player's side's `SkirmishBuildList` is copied
/// into its build list, then moved from the command center the map gave it
/// to the command center the list wants. The first live object controlling
/// the player with `KINDOF_COMMANDCENTER`, newest first as the original's
/// object list walks, gives the start position; it leaves the pathfinder
/// and is destroyed. Every command-center entry is marked initially built
/// and the last one's position, before transformation, is the old build
/// position. The 3x3 grid index of the start position in the pathfinder
/// extent, from the low corner at the origin, chooses the base rotation
/// when `RotateSkirmishBases` is set; adding 3*PI/4 and rotating each
/// entry's offset from the old build position gives its place around the
/// start. The original's second loop looks up the first entry's template,
/// not the current one, so no entry moves unless the first is a command
/// center; that slip is kept. A side with no list is not adopted. A list
/// with no command-center object is still installed, unadjusted, as the
/// original's `newMap` does.
pub fn adopt_skirmish_build_list(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<bool> {
    let mut build_list: Vec<BuildListInfo> = {
        let side = &ctx.players.players[player].side;
        let Some(side_list) = ctx.ai_data.build_list(side) else {
            return Ok(false);
        };
        side_list
            .build_list
            .iter()
            .map(|info| BuildListInfo {
                building_name: info.building_name.clone(),
                template_name: info.template_name.clone(),
                // `Location` reads only X and Y.
                location: [info.location.x, info.location.y, 0.0],
                angle: info.angle,
                is_initially_built: info.is_initially_built,
                num_rebuilds: info.num_rebuilds as i32,
                automatically_build: info.automatically_build,
                ..BuildListInfo::default()
            })
            .collect()
    };

    // Find our command center location.
    let mut start_pos = None;
    let slots: Vec<usize> = list.slots().collect();
    for object in slots.into_iter().rev() {
        if !list.is_live(object) || controlling_player(list, ctx, object) != player {
            continue;
        }
        if !is_kind_of(
            &ctx.things.templates[list.objects[object].template],
            "COMMANDCENTER",
        ) {
            continue;
        }
        start_pos = Some(list.objects[object].position);
        // `Player::onStructureUndone`.
        crate::score_keeper::remove_object_built(list, ctx, player, object);
        remove_object_from_pathfind_map(list, ctx, object)?;
        destroy_object(list, ctx, object)?;
        break;
    }
    let Some(start_pos) = start_pos else {
        // `adjustBuildList` returns before touching the list, but
        // `newMap` still installs the copy.
        ctx.players.players[player].build_list = build_list;
        return Ok(true);
    };

    // Find the location of the command center in the build list; the
    // last one is where the list's base is.
    let mut build_pos = None;
    for info in &mut build_list {
        let command_center = ctx
            .things
            .find_index(&info.template_name)
            .is_some_and(|plan| is_kind_of(&ctx.things.templates[plan], "COMMANDCENTER"));
        if command_center {
            build_pos = Some(info.location);
            info.is_initially_built = true;
        }
    }
    // calculate section of 3x3 grid:
    // 6 7 8
    // 3 4 5
    // 0 1 2
    let bounds = maximum_pathfind_extent(ctx);
    let mut grid_index = 0;
    // `bounds/3` and `2*bounds/3` in the source; retail multiplies by the
    // rounded constants `1.0f/3` and `2.0f/3` (0x76fcf6-0x76fd48).
    const THIRD: f32 = 1.0 / 3.0;
    const TWO_THIRDS: f32 = 2.0 / 3.0;
    if start_pos[0] > bounds[0] * THIRD {
        grid_index += 1;
    }
    if start_pos[0] > bounds[0] * TWO_THIRDS {
        grid_index += 1;
    }
    if start_pos[1] > bounds[1] * THIRD {
        grid_index += 3;
    }
    if start_pos[1] > bounds[1] * TWO_THIRDS {
        grid_index += 3;
    }

    let mut angle = 0.0;
    if ctx.ai_data.rotate_skirmish_bases {
        angle = match grid_index {
            0 => 0.0,
            1 => PI / 4.0,
            2 => PI / 2.0,
            3 => -PI / 4.0,
            4 => 0.0,
            5 => 3.0 * PI / 4.0,
            6 => -PI / 2.0,
            7 => -3.0 * PI / 4.0,
            8 => PI,
            _ => 0.0,
        };
    }
    angle += 3.0 * PI / 4.0;

    // The original tests the head's template inside the loop.
    let first_is_command_center = build_list
        .first()
        .and_then(|info| ctx.things.find_index(&info.template_name))
        .is_some_and(|plan| is_kind_of(&ctx.things.templates[plan], "COMMANDCENTER"));
    if first_is_command_center {
        let build_pos = build_pos.expect("the first entry is a command center");
        let s = iron_dunes_core::fast_math::x87_sin(angle);
        let c = iron_dunes_core::fast_math::x87_cos(angle);
        for info in &mut build_list {
            let mut cur = info.location;
            cur[0] -= build_pos[0];
            cur[1] -= build_pos[1];
            let new_x = cur[0] * c - cur[1] * s;
            let new_y = cur[1] * c + cur[0] * s;
            cur[0] = new_x + start_pos[0];
            cur[1] = new_y + start_pos[1];
            info.location = cur;
        }
    }

    ctx.players.players[player].build_list = build_list;
    Ok(true)
}

/// `BuildAssistant::isLocationLegalToBuild`, with a builder or without one
/// and without the shroud: on the map, clear of objects as asked, not too
/// near supplies, reachable as terrain for the builder, and on terrain that
/// allows it. A missing builder makes the relationship neutral and skips
/// the clear-path check, as the original's null `builderObject` does.
/// With `SHROUD_REVEALED`, the site's partition cell must be clear for the
/// builder's controlling player (a missing builder sees only shroud). A
/// missing player skips the skirmish AI's extra room.
#[allow(clippy::too_many_arguments)]
pub fn is_location_legal_to_build(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
    plan: usize,
    angle: f32,
    options: u32,
    builder: impl Into<Option<usize>>,
    player: impl Into<Option<usize>>,
) -> io::Result<bool> {
    let builder: Option<usize> = builder.into();
    let player: Option<usize> = player.into();
    let hi = maximum_pathfind_extent(ctx);
    if !(0.0 < pos[0] && pos[0] < hi[0] && 0.0 < pos[1] && pos[1] < hi[1]) {
        return Ok(false);
    }
    // `getShroudStatusForPlayer` answers shrouded for player index -1,
    // which a missing builder gives.
    if options & SHROUD_REVEALED != 0
        && builder.is_none_or(|builder| {
            let viewer = controlling_player(list, ctx, builder);
            crate::client_action::location_shroud(list, viewer, pos)
                != partition::CellShroudStatus::Clear
        })
    {
        return Ok(false);
    }
    if options & (NO_OBJECT_OVERLAP | NO_ENEMY_OBJECT_OVERLAP) != 0
        && !is_location_clear_of_objects(list, ctx, pos, plan, angle, builder, options, player)?
    {
        return Ok(false);
    }
    let thing = &ctx.things.templates[plan];
    let border = ctx.minefield.supply_build_border;
    if is_kind_of(thing, "CANNOT_BUILD_NEAR_SUPPLIES") && border > 0.0 {
        let range = bounding_circle_radius(&thing.geometry) + border * 2.0;
        let close = partition::closest_object_to_position_2d(list, pos, range, |other| {
            Ok(is_kind_of(
                &ctx.things.templates[list.objects[other].template],
                "SUPPLY_SOURCE",
            ))
        })?;
        if let Some(close) = close {
            let o = &list.objects[close];
            let mut geom = o.geometry;
            geom.major_radius += border;
            geom.minor_radius += border;
            if geom_collides_with_geom(
                &CollideInfo {
                    position: pos,
                    geom: thing.geometry,
                    angle,
                },
                &CollideInfo {
                    position: o.position,
                    geom,
                    angle: o.orientation,
                },
            ) {
                return Ok(false);
            }
        }
    }
    if let Some(builder) = builder {
        if options & CLEAR_PATH != 0
            && !is_kind_of(
                &ctx.things.templates[list.objects[builder].template],
                "IMMOBILE",
            )
        {
            let b = &list.objects[builder];
            let Some(module) = ai_module(list, builder) else {
                return Ok(false);
            };
            let ModuleState::Ai(ai) = &b.modules[module].state else {
                return Ok(false);
            };
            if !client_safe_quick_does_path_exist_for_ui(
                list,
                ctx,
                ai.locomotor_set.valid_surfaces,
                b.position,
                pos,
            )? {
                return Ok(false);
            }
        }
    }
    if options & TERRAIN_RESTRICTIONS != 0 && !terrain_allows(list, ctx, pos, plan, angle)? {
        return Ok(false);
    }
    Ok(true)
}

/// `BuildAssistant::buildTiledLocations`: the places of a line of `plan`
/// from `start` towards `end`, `tiling_size` apart, as many as reach the
/// end plus the start (truncated, at most `max_tiles`). The start is
/// always used as given; each later place is on the ground and must be
/// legal for the builder (quick clear path, terrain, no overlap, revealed,
/// with no player for the skirmish room), and the first that is not ends
/// the line. The 2D length and direction are `Coord3D::length` and
/// `Coord3D::normalize` with a zero z.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_tiled_locations(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    plan: usize,
    angle: f32,
    start: [f32; 3],
    end: [f32; 3],
    tiling_size: f32,
    max_tiles: i32,
    builder: Option<usize>,
) -> io::Result<Vec<[f32; 3]>> {
    let placement = [end[0] - start[0], end[1] - start[1], 0.0f32];
    let length = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let placement_length = length(placement);
    let tiles_needed = (partition::real_to_int(placement_length / tiling_size) + 1).min(max_tiles);
    let mut positions = vec![start];
    let len = length(placement);
    let v = if len != 0.0 {
        placement.map(|c| c / len)
    } else {
        placement
    };
    for i in 1..tiles_needed {
        let x = v[0] * (tiling_size * i as f32) + start[0];
        let y = v[1] * (tiling_size * i as f32) + start[1];
        let pos = [x, y, ground_height(ctx.terrain, x, y)];
        if !is_location_legal_to_build(
            list,
            ctx,
            pos,
            plan,
            angle,
            USE_QUICK_PATHFIND
                | TERRAIN_RESTRICTIONS
                | CLEAR_PATH
                | NO_OBJECT_OVERLAP
                | SHROUD_REVEALED,
            builder,
            None,
        )? {
            break;
        }
        positions.push(pos);
    }
    Ok(positions)
}

/// `SUPPLY_CENTER_CLOSE_DIST`: the original's twenty pathfind cells.
const SUPPLY_CENTER_CLOSE_DIST: f32 = 20.0 * PATHFIND_CELL_SIZE_F;

/// `AIPlayer::calcClosestConstructionZoneLocation`: adjust a site that is
/// not legal with `NO_OBJECT_OVERLAP` by the original's increasing square
/// wiggle, the adjusted position still being checked with `CLEAR_PATH`,
/// `TERRAIN_RESTRICTIONS` and `NO_OBJECT_OVERLAP` for a null builder. On
/// success the location takes the found X and Y with its Z unchanged; on
/// failure it is zeroed. The original never sets its `valid` flag from the
/// initial check, so an initially legal site is still zeroed and reported
/// failed; that quirk is kept, as is the unused base-direction offset.
pub fn calc_closest_construction_zone_location(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    plan: usize,
    location: &mut [f32; 3],
) -> io::Result<bool> {
    let angle = ctx.things.templates[plan].placement_view_angle;
    let original = *location;
    let mut new_pos = *location;
    let mut valid = false;
    if !is_location_legal_to_build(
        list,
        ctx,
        original,
        plan,
        angle,
        NO_OBJECT_OVERLAP,
        None,
        player,
    )? {
        const FULL: u32 = CLEAR_PATH | TERRAIN_RESTRICTIONS | NO_OBJECT_OVERLAP;
        let mut pos_offset = 0.0;
        while pos_offset < 2.0 * SUPPLY_CENTER_CLOSE_DIST {
            let offset = pos_offset / 2.0;
            let mut x_pos = original[0] - offset;
            let mut y_pos = original[1] - offset;
            while x_pos <= original[0] + offset {
                new_pos[0] = x_pos;
                new_pos[1] = y_pos;
                valid = is_location_legal_to_build(
                    list, ctx, new_pos, plan, angle, FULL, None, player,
                )?;
                if valid {
                    break;
                }
                new_pos[1] = y_pos + pos_offset;
                valid = is_location_legal_to_build(
                    list, ctx, new_pos, plan, angle, FULL, None, player,
                )?;
                x_pos += PATHFIND_CELL_SIZE_F;
            }
            if valid {
                break;
            }
            x_pos = original[0] - offset;
            y_pos = original[1] - offset;
            while y_pos <= original[1] + offset {
                new_pos[0] = x_pos;
                new_pos[1] = y_pos;
                valid = is_location_legal_to_build(
                    list, ctx, new_pos, plan, angle, FULL, None, player,
                )?;
                if valid {
                    break;
                }
                new_pos[0] = x_pos + pos_offset;
                valid = is_location_legal_to_build(
                    list, ctx, new_pos, plan, angle, FULL, None, player,
                )?;
                y_pos += PATHFIND_CELL_SIZE_F;
            }
            if valid {
                break;
            }
            pos_offset += 2.0 * PATHFIND_CELL_SIZE_F;
        }
    }
    if valid {
        *location = new_pos;
        Ok(true)
    } else {
        *location = [0.0; 3];
        Ok(false)
    }
}

/// `PartitionManager::tryPosition`, without options but the search's: the
/// ground there, within the height allowed, not a cliff, impassable or
/// underwater, clear of all but the source, and where the source can go.
/// `FindPositionOptions`, those of the searches ported.
#[derive(Clone, Copy)]
struct PositionOptions {
    /// `minRadius`, the first ring searched.
    min_radius: f32,
    max_z_delta: f32,
    /// `startAngle`; `None` is `RANDOM_START_ANGLE`.
    start_angle: Option<f32>,
    source: Option<usize>,
    /// `FindPositionOptions::ignoreObject`.
    ignore_object: Option<usize>,
    /// `FPF_IGNORE_ALLY_OR_NEUTRAL_UNITS`, with `relationshipObject`.
    relationship_object: Option<usize>,
}

fn try_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    center: [f32; 3],
    dist: f32,
    angle: f32,
    options: PositionOptions,
) -> io::Result<Option<[f32; 3]>> {
    let PositionOptions {
        max_z_delta,
        source,
        ignore_object,
        relationship_object,
        ..
    } = options;
    let (x, y) = (
        iron_dunes_core::fast_math::x87_mul_ext(
            dist,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
        ) + center[0],
        iron_dunes_core::fast_math::x87_mul_ext(
            dist,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
        ) + center[1],
    );
    let pos = [x, y, ground_height(ctx.terrain, x, y)];
    if (pos[2] - center[2]).abs() > max_z_delta {
        return Ok(None);
    }
    if ctx.terrain.is_some_and(|t| t.is_cliff_cell(x, y)) {
        return Ok(None);
    }
    let cell = |v: f32| partition::real_to_int_floor(v * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    match list.pathfinder.cell(cell(x), cell(y)) {
        Some(c) if c.kind != CellType::Impassable => {}
        _ => return Ok(None),
    }
    if let Some(terrain) = ctx.terrain {
        if terrain.is_underwater(x, y)? {
            return Ok(None);
        }
    }
    let geometry = GeometryInfo {
        geometry_type: geometry_type("SPHERE"),
        is_small: true,
        height: 5.0,
        major_radius: 5.0,
        minor_radius: 5.0,
    };
    if potential_collisions(list, geometry, pos, angle, true)?
        .into_iter()
        .any(|them| {
            if Some(them) == source || Some(them) == ignore_object {
                return false;
            }
            relationship_object.is_none_or(|me| {
                let thing = &ctx.things.templates[list.objects[them].template];
                relationship(list, ctx, me, them) == Relationship::Enemies
                    || !(is_kind_of(thing, "INFANTRY") || is_kind_of(thing, "VEHICLE"))
            })
        })
    {
        return Ok(None);
    }
    let Some(source) = source else {
        return Ok(Some(pos));
    };
    let o = &list.objects[source];
    if let Some(module) = ai_module(list, source) {
        if let ModuleState::Ai(ai) = &o.modules[module].state {
            if !client_safe_quick_does_path_exist(
                list,
                ctx,
                ai.locomotor_set.valid_surfaces,
                o.position,
                pos,
            )? {
                return Ok(None);
            }
        }
    }
    Ok(Some(pos))
}

/// `PartitionManager::findPositionAround`, from no minimum radius and with
/// a random start angle, perhaps for a source that must be able to path
/// there (and is itself in nobody's way):
/// off the map, the center itself; otherwise rings outward, each from the
/// start angle out to both sides, until a spot is found.
/// `FindPositionOptions`' default `maxZDelta`.
pub(crate) const ANY_Z_DELTA: f32 = 1e10;

pub(crate) fn find_position_around(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    max_radius: f32,
    max_z_delta: f32,
    source: Option<usize>,
) -> io::Result<Option<[f32; 3]>> {
    find_position_around_ignoring_object(list, ctx, center, max_radius, max_z_delta, source, None)
}

/// `PartitionManager::findPositionAround` with `ignoreObject`: a dock lets
/// an airborne docker approach over it (`reference/ea-DockUpdate.cpp:476-481`).
pub fn find_position_around_ignoring_object(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    max_radius: f32,
    max_z_delta: f32,
    source: Option<usize>,
    ignore_object: Option<usize>,
) -> io::Result<Option<[f32; 3]>> {
    let options = PositionOptions {
        min_radius: 0.0,
        max_z_delta,
        start_angle: None,
        source,
        ignore_object,
        relationship_object: None,
    };
    position_around(list, ctx, center, max_radius, options)
}

/// `findPositionAround` whose search begins at a fixed angle instead of
/// drawing `RANDOM_START_ANGLE`, with the other defaults of
/// `FindPositionOptions`.
pub(crate) fn find_position_around_from_angle(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    max_radius: f32,
    start_angle: f32,
) -> io::Result<Option<[f32; 3]>> {
    let options = PositionOptions {
        min_radius: 0.0,
        max_z_delta: ANY_Z_DELTA,
        start_angle: Some(start_angle),
        source: None,
        ignore_object: None,
        relationship_object: None,
    };
    position_around(list, ctx, center, max_radius, options)
}

/// `GarrisonContain::validateRallyPoint`'s search: rings from `min_radius`
/// to `max_radius` with `FPF_IGNORE_ALLY_OR_NEUTRAL_UNITS`, ignoring and
/// relative to the garrison itself, from a random start angle.
pub(crate) fn find_rally_position(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    min_radius: f32,
    max_radius: f32,
    garrison: usize,
) -> io::Result<Option<[f32; 3]>> {
    let options = PositionOptions {
        min_radius,
        max_z_delta: ANY_Z_DELTA,
        start_angle: None,
        source: None,
        ignore_object: Some(garrison),
        relationship_object: Some(garrison),
    };
    position_around(list, ctx, center, max_radius, options)
}

/// `findPositionAround` with `FPF_IGNORE_ALLY_OR_NEUTRAL_UNITS`: units
/// that are not the object's enemies do not block a spot.
pub(crate) fn find_position_around_ignoring_allies(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    max_radius: f32,
    relationship_object: usize,
) -> io::Result<Option<[f32; 3]>> {
    let options = PositionOptions {
        min_radius: 0.0,
        max_z_delta: ANY_Z_DELTA,
        start_angle: None,
        source: None,
        ignore_object: None,
        relationship_object: Some(relationship_object),
    };
    position_around(list, ctx, center, max_radius, options)
}

fn position_around(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    max_radius: f32,
    options: PositionOptions,
) -> io::Result<Option<[f32; 3]>> {
    /// `ringSpacing`.
    const RING_SPACING: f32 = 5.0;
    let hi = maximum_pathfind_extent(ctx);
    if !(0.0 < center[0] && center[0] < hi[0] && 0.0 < center[1] && center[1] < hi[1]) {
        return Ok(Some(center));
    }
    let start_angle = match options.start_angle {
        Some(angle) => angle,
        None => ctx.random.real_f32(0.0, TAU),
    };
    let mut dist = options.min_radius;
    while dist <= max_radius {
        let angle_spacing = if dist == options.min_radius {
            TAU
        } else {
            (RING_SPACING / (dist + 1.0)) * (TAU / 6.0)
        };
        let samples = real_to_int_ceil((TAU / angle_spacing) / 2.0);
        for i in 0..samples {
            let turn = angle_spacing * i as f32;
            let tried = try_position(list, ctx, center, dist, start_angle + turn, options)?;
            if tried.is_some() {
                return Ok(tried);
            }
            if i != 0 {
                let tried = try_position(list, ctx, center, dist, start_angle - turn, options)?;
                if tried.is_some() {
                    return Ok(tried);
                }
            }
        }
        dist += RING_SPACING;
    }
    Ok(None)
}
