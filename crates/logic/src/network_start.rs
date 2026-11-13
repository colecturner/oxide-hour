// Based on EA's GameLogic.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The starting network buildings and units of a multiplayer or skirmish
//! game: `GameLogic::placeObjectAtPosition` and
//! `GameLogic::placeNetworkBuildingsForPlayer`
//! (`reference/ea-GameLogic.cpp:499-617`), called for every occupied slot
//! before `PlayerList::newMap` (`reference/ea-GameLogic.cpp:1935-2095`).
//!
//! The starting building is made from the slot's `PlayerTemplate` on the
//! player's default team, at `Player_<startPos+1>_Start`, and its create
//! modules are told it is built. The template's `StartingUnitN` names are
//! then placed around `Player_<startPos+1>_Rally` (or, without it, half a
//! bounding sphere below the command center), each searched for with the
//! partition manager's `findPositionAround`.
use crate::ai_player::{on_structure_produced, potential_collisions};
use crate::build_assistant::ANY_Z_DELTA;
use crate::energy::adjust_power_for_player;
use crate::game_logic::is_kind_of;
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use crate::partition::{self, real_to_int_ceil};
use crate::pathfind::destination::adjust_destination;
use crate::pathfind::{
    add_object_to_pathfind_map, ai_module, maximum_pathfind_extent,
    remove_object_from_pathfind_map, update_goal, CellType,
};
use crate::physics::bounding_sphere_radius;
use crate::terrain::ground_height;
use crate::upgrade::{controlling_player, on_build_complete};
use iron_dunes_data::challenge::ChallengeGenerals;
use iron_dunes_data::player_template::MAX_MP_STARTING_UNITS;
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use iron_dunes_map::terrain_logic::Waypoint;
use std::f32::consts::TAU;
use std::io;

/// One occupied slot's inputs to `placeNetworkBuildingsForPlayer`: the
/// slot's number (for diagnostics), its start position, its player and its
/// `PlayerTemplate`'s index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkStartSlot {
    /// `GameLogic::startNewGame`'s slot index.
    pub slot: usize,
    /// `GameSlot::getStartPos`, which names the waypoints from 1.
    pub start_pos: i32,
    /// The slot's player in [`crate::player::PlayerList`].
    pub player: usize,
    /// The slot's `PlayerTemplate`.
    pub template: usize,
}

impl NetworkStartSlot {
    /// A slot filled from the values this port stages on the player:
    /// `Player::mp_start_index` and `Player::template`, both set from the
    /// slot (`Player::initFromDict`). The original reads the same values
    /// from its `GameSlot`.
    pub fn from_player(ctx: &NewObjectContext<'_>, slot: usize, player: usize) -> Option<Self> {
        Some(Self {
            slot,
            start_pos: ctx.players.players[player].mp_start_index,
            player,
            template: ctx.players.players[player].template?,
        })
    }
}

/// `findNamedWaypoint`: the first waypoint in the terrain logic's list
/// (newest first) with exactly the name.
fn find_named_waypoint<'w>(waypoints: &'w [Waypoint], name: &[u8]) -> Option<&'w Waypoint> {
    waypoints.iter().find(|waypoint| waypoint.name == name)
}

/// `GameLogic::placeObjectAtPosition`: a new object of the template on the
/// player's default team, facing its template's `PlacementViewAngle` at
/// `pos`, its create modules told it is built, its team activated, its
/// footprint added to the pathfinder, and a unit (one that is not
/// immobile) moved to an adjusted destination when the pathfinder has one.
/// The original takes `Coord3D& pos`, so a successful destination adjustment
/// also moves the caller's position (used for the no-rally search center).
/// A template the thing factory does not know makes nothing: the original
/// asserts and then makes an object from a null template, which throws
/// (`reference/ea-ThingFactory.cpp:307-308`); this port's no-op is a
/// deliberate deviation, not an original early return.
fn place_object_at_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template_name: &[u8],
    pos: &mut [f32; 3],
    player: usize,
) -> io::Result<Option<usize>> {
    let Some(template) = ctx.things.find_index(template_name) else {
        return Ok(None);
    };
    let team = ctx.players.players[player].default_team;
    let made = new_object(list, ctx, template, team, 0)?;
    let placement_angle = ctx.things.templates[list.objects[made].template].placement_view_angle;
    set_orientation(list, ctx, made, placement_angle)?;
    set_position(list, ctx, made, *pos)?;
    // `onCreates` already ran in the constructor; this object counts as
    // built, so every create module's `onBuildComplete` runs.
    on_build_complete(list, made, ctx)?;
    // A team with its first member becomes active. The original tolerates
    // a null default team for an ill-formed map.
    if let Some(team) = team {
        ctx.teams.teams[team].set_active();
    }
    add_object_to_pathfind_map(list, ctx, made);
    if ai_module(list, made).is_some()
        && !is_kind_of(
            &ctx.things.templates[list.objects[made].template],
            "IMMOBILE",
        )
    {
        let mut destination = *pos;
        if adjust_destination(list, ctx, made, &mut destination)? {
            // Units always start on the ground.
            update_goal(list, ctx, made, destination, LAYER_GROUND)?;
            set_position(list, ctx, made, destination)?;
            *pos = destination;
        }
    }
    Ok(Some(made))
}

/// `PartitionManager::tryPosition` for one point of the starting-unit ring,
/// with `placeNetworkBuildingsForPlayer`'s `FindPositionOptions`: any height,
/// no flags, no ignored or relationship object, and no source to path to.
/// Unlike the builder searches' wrapper, an off-map candidate is rejected
/// (`reference/ea-PartitionManager.cpp:3752-3757`); only `findPositionAround`'s
/// search center gets the scripted-setup shortcut
/// (`reference/ea-PartitionManager.cpp:3898-3902`).
fn try_starting_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    center: [f32; 3],
    dist: f32,
    angle: f32,
) -> io::Result<Option<[f32; 3]>> {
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
    if (pos[2] - center[2]).abs() > ANY_Z_DELTA {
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
        geometry_type: GEOMETRY_NAMES
            .iter()
            .position(|name| *name == "SPHERE")
            .expect("a geometry type"),
        is_small: true,
        height: 5.0,
        major_radius: 5.0,
        minor_radius: 5.0,
    };
    if !potential_collisions(list, geometry, pos, angle, true)?.is_empty() {
        return Ok(None);
    }
    Ok(Some(pos))
}

/// `PartitionManager::findPositionAround` for the starting units: the
/// search starts at `min_radius`, which the builder searches never need,
/// and draws its start angle from the logic random stream once. Each
/// candidate is tested by [`try_starting_position`].
fn find_starting_position(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: [f32; 3],
    min_radius: f32,
    max_radius: f32,
) -> io::Result<Option<[f32; 3]>> {
    /// `ringSpacing`.
    const RING_SPACING: f32 = 5.0;
    // Off the map, a scripted setup: use the center.
    let hi = maximum_pathfind_extent(ctx);
    if !(0.0 < center[0] && center[0] < hi[0] && 0.0 < center[1] && center[1] < hi[1]) {
        return Ok(Some(center));
    }
    let start_angle = ctx.random.real_f32(0.0, TAU);
    let mut dist = min_radius;
    while dist <= max_radius {
        let angle_spacing = if dist == min_radius {
            TAU
        } else {
            (RING_SPACING / (dist + 1.0)) * (TAU / 6.0)
        };
        let samples = real_to_int_ceil((TAU / angle_spacing) / 2.0);
        for i in 0..samples {
            for side in [1.0, -1.0] {
                // The first point at the min radius is the same on both
                // sides, so it is tested once.
                if side < 0.0 && i == 0 {
                    continue;
                }
                let angle = start_angle + side * angle_spacing * i as f32;
                if let Some(found) = try_starting_position(list, ctx, center, dist, angle)? {
                    return Ok(Some(found));
                }
            }
        }
        dist += RING_SPACING;
    }
    Ok(None)
}

/// `GameLogic::placeNetworkBuildingsForPlayer`: the player's starting
/// building at `Player_<startPos+1>_Start`, then up to
/// [`MAX_MP_STARTING_UNITS`] starting units around
/// `Player_<startPos+1>_Rally`. A missing start waypoint, an empty starting
/// building name or (as a port deviation from the original's assertion and
/// null-template `newObject`) a starting building whose template is missing
/// makes nothing and returns `None`; a missing rally waypoint leaves the
/// units around the command center.
///
/// Returns the starting building's index in `list.objects`.
pub fn place_network_buildings_for_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    waypoints: &[Waypoint],
    slot: NetworkStartSlot,
) -> io::Result<Option<usize>> {
    let start_name = format!("Player_{}_Start", slot.start_pos + 1);
    let rally_name = format!("Player_{}_Rally", slot.start_pos + 1);
    let Some(waypoint) = find_named_waypoint(waypoints, start_name.as_bytes()) else {
        return Ok(None);
    };
    let rally_waypoint = find_named_waypoint(waypoints, rally_name.as_bytes());

    let mut pos = waypoint.location;
    pos[2] = ground_height(ctx.terrain, pos[0], pos[1]);

    let (starting_building, starting_units) = {
        let template = &ctx.player_templates.templates[slot.template];
        (
            template.starting_building.clone(),
            template.starting_units.clone(),
        )
    };
    if starting_building.is_empty() {
        return Ok(None);
    }

    let Some(con_yard) =
        place_object_at_position(list, ctx, &starting_building, &mut pos, slot.player)?
    else {
        return Ok(None);
    };

    // `Player::onStructureCreated` is empty. Its
    // `onStructureConstructionComplete` makes the footprint anew, counts
    // the building's power and tells the AI after scoring it; the control
    // bar, the EVA speech and the client are not logic.
    remove_object_from_pathfind_map(list, ctx, con_yard)?;
    add_object_to_pathfind_map(list, ctx, con_yard);
    crate::score_keeper::structure_completed(list, ctx, slot.player, con_yard, false);
    // `friend_adjustPowerForPlayer` counts it for its controlling player.
    let owner = controlling_player(list, ctx, con_yard);
    adjust_power_for_player(list, ctx, con_yard, owner, true);
    on_structure_produced(list, ctx, slot.player, con_yard)?;

    let bounding_radius = bounding_sphere_radius(&list.objects[con_yard].geometry);
    pos[1] -= bounding_radius / 2.0;
    pos[2] = ground_height(ctx.terrain, pos[0], pos[1]);

    if let Some(rally) = rally_waypoint {
        pos = rally.location;
        pos[2] = ground_height(ctx.terrain, pos[0], pos[1]);
    }

    // `FindPositionOptions`' default `maxZDelta` is any.
    let (min_radius, max_radius) = (bounding_radius * 0.7, bounding_radius * 1.3);
    for name in starting_units.iter().take(MAX_MP_STARTING_UNITS) {
        if name.is_empty() {
            continue;
        }
        // Objects made since the previous unit (including this player's
        // command center) are in the cells the search tests.
        partition::update(list, ctx)?;
        let Some(unit_pos) = find_starting_position(list, ctx, pos, min_radius, max_radius)? else {
            continue;
        };
        // `Player::onUnitCreated`: the constructor already told the script
        // engine of the new object; the score keeper counts it and the
        // AI's `onUnitProduced` returns at once without a factory (the
        // original's null factory at the start of the game).
        let mut unit_pos = unit_pos;
        if let Some(unit) = place_object_at_position(list, ctx, name, &mut unit_pos, slot.player)? {
            crate::score_keeper::add_object_built(list, ctx, slot.player, unit);
        }
    }

    Ok(Some(con_yard))
}

/// `GameLogic::startNewGame`'s initial network buildings loop: each supplied
/// slot in order, before `PlayerList::newMap`
/// (`reference/ea-GameLogic.cpp:1935-2095`). The caller supplies the occupied
/// slots whose player templates are placeable: the original handles the
/// observer slot itself, leaves it with no starting objects, and skips
/// locked generals and, in internet games, old factions; this loop only
/// places the slots it is given.
pub fn place_network_buildings(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    waypoints: &[Waypoint],
    slots: &[NetworkStartSlot],
) -> io::Result<()> {
    for &slot in slots {
        place_network_buildings_for_player(list, ctx, waypoints, slot)?;
    }
    Ok(())
}

/// `GameLogic::startNewGame`'s initial network buildings loop with its
/// locked-general check: each supplied non-observer slot in order is skipped
/// when its player template names a challenge general whose
/// `StartsEnabled` is false (`reference/ea-GameLogic.cpp:1976-1980`,
/// `reference/ea-ChallengeGenerals.cpp:156-169`), and otherwise placed as by
/// [`place_network_buildings`]. Observer slots remain the caller's
/// responsibility, as in [`place_network_buildings`].
pub fn place_challenge_network_buildings(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    waypoints: &[Waypoint],
    slots: &[NetworkStartSlot],
    challenge_generals: &ChallengeGenerals,
) -> io::Result<()> {
    for &slot in slots {
        if should_skip_locked_general(ctx, challenge_generals, slot.template)? {
            continue;
        }
        place_network_buildings_for_player(list, ctx, waypoints, slot)?;
    }
    Ok(())
}

/// `disallowLockedGenerals`: `getGeneralByTemplateName` finds a persona for
/// the slot's player template and `isStartingEnabled` is false. A template
/// no persona names is placeable. The original indexes the store without a
/// bounds check (`reference/ea-GameLogic.cpp:1969-1978`); an out-of-range
/// slot template is returned as [`io::ErrorKind::InvalidData`] instead of
/// dereferencing a null template.
fn should_skip_locked_general(
    ctx: &NewObjectContext<'_>,
    challenge_generals: &ChallengeGenerals,
    template: usize,
) -> io::Result<bool> {
    let template = ctx
        .player_templates
        .templates
        .get(template)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a network start slot's player template index is out of range",
            )
        })?;
    let Some(name) = ctx.name_keys.key_to_name(template.name_key) else {
        return Ok(false);
    };
    Ok(challenge_generals
        .by_template_name(name)
        .is_some_and(|general| !general.starts_enabled))
}
