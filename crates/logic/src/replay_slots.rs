// Based on EA's GameLogic.cpp (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The RNG-critical part of `GameLogic::startNewGame`: duplicate-color
//! cleanup, random side/color assignment and random start positions.
//!
//! `reference/ea-GameLogic.cpp:682-806` and `:809-1082` are ported here. They
//! run before frame zero while the game-logic random stream is at its initial
//! state, so every draw changes the replay's first `MSG_LOGIC_CRC`. The
//! functions take the parsed [`GameInfo`] and the game-data stores the
//! original reads from global state; callers must invoke them in retail's
//! order: [`check_for_duplicate_colors`],
//! [`populate_random_side_and_color`], [`populate_random_start_position`].
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::game_info::{
    GameInfo, MAX_SLOTS, PLAYERTEMPLATE_OBSERVER, PLAYERTEMPLATE_RANDOM,
};

/// The map data `populateRandomStartPosition` reads: `MapMetaData::m_numPlayers`
/// and the `Player_<n>_Start` waypoint positions.
#[derive(Debug, Clone, PartialEq)]
pub struct StartSpotLayout {
    pub num_players: i32,
    /// Waypoint positions by start index. `None` is the original's
    /// "waypoint not found" case, which counts as one million units away.
    pub spots: Vec<Option<[f32; 2]>>,
}

impl StartSpotLayout {
    pub fn new(num_players: i32, spots: Vec<Option<[f32; 2]>>) -> Self {
        Self { num_players, spots }
    }
}

/// `checkForDuplicateColors` (`ea-GameLogic.cpp:682-727`). Slots are visited
/// from the last to the first; a color is kept only when no other slot uses
/// it after this slot has been reset to `-1`.
pub fn check_for_duplicate_colors(game: &mut GameInfo, data: &GameData) {
    let num_colors = data.multiplayer.colors.len() as i32;
    for index in (0..MAX_SLOTS).rev() {
        let slot = &game.slots[index];
        if !slot.is_occupied() {
            continue;
        }
        let color = slot.color;
        if color < 0 || color >= num_colors {
            continue;
        }
        game.slots[index].color = -1;
        if !game.is_color_taken(color, -1) {
            game.slots[index].color = color;
        }
    }
}

/// `populateRandomSideAndColor` (`ea-GameLogic.cpp:752-806`), including the
/// `GetGameLogicRandomSeed() % 7` wasted draws per random faction and
/// `GameLogicRandomValue(0, 1000) % startSlots.size()`.
///
/// The locked-general filter reads `data.challenge_generals`, which the
/// caller must have loaded from `Data\INI\ChallengeMode.ini` the way
/// `ChallengeGenerals::init` does at client startup
/// (`reference/ea-ChallengeGenerals.cpp:60-65`). An empty store treats
/// every general as unlocked, which changes the eligible-list length and
/// therefore every later RNG draw.
///
/// `base_seed` is `GetGameLogicRandomSeed()`, the seed passed to
/// `InitRandom`, not a value derived from the stream's current state.
pub fn populate_random_side_and_color(
    game: &mut GameInfo,
    data: &GameData,
    base_seed: u32,
    rng: &mut Random,
) {
    let mut start_slots: Vec<i32> = Vec::new();
    for (index, template) in data.player_templates.templates.iter().enumerate() {
        if template.starting_building.is_empty() {
            continue;
        }
        if game.old_factions_only && !template.old_faction {
            continue;
        }
        // Prevent disabled generals from being chosen. The original looks
        // the template up by its stored name; the name key resolves back to
        // that name here.
        let starts_locked = data
            .name_keys
            .key_to_name(template.name_key)
            .and_then(|name| data.challenge_generals.by_template_name(name))
            .is_some_and(|general| !general.starts_enabled);
        if starts_locked {
            continue;
        }
        start_slots.push(index as i32);
    }
    assert!(
        !start_slots.is_empty(),
        "no playable player templates for random faction selection"
    );

    let template_count = data.player_templates.templates.len() as i32;
    let num_colors = data.multiplayer.colors.len() as i32;
    let silly = base_seed % 7;

    for index in 0..MAX_SLOTS {
        if !game.slots[index].is_occupied() {
            continue;
        }

        let mut player_template = game.slots[index].player_template;
        while player_template != PLAYERTEMPLATE_OBSERVER
            && (player_template < 0 || player_template >= template_count)
        {
            debug_assert!(
                player_template == PLAYERTEMPLATE_RANDOM,
                "non-random bad player template {player_template} in slot {index}"
            );
            // The original's generator is weak at the start of its sequence;
            // these draws are thrown away by design.
            for _ in 0..silly {
                rng.inclusive_i32(0, 1);
            }
            let choice = rng.inclusive_i32(0, 1000) % start_slots.len() as i32;
            player_template = start_slots[choice as usize];
            let playable = data
                .player_templates
                .templates
                .get(player_template as usize)
                .is_some_and(|template| !template.starting_building.is_empty());
            if !playable {
                player_template = PLAYERTEMPLATE_RANDOM;
            } else {
                game.slots[index].set_player_template(player_template);
            }
        }

        let mut color = game.slots[index].color;
        if color < 0 || color >= num_colors {
            debug_assert!(color == -1, "non-random bad color {color} in slot {index}");
            while color == -1 {
                color = rng.inclusive_i32(0, num_colors - 1);
                if game.is_color_taken(color, -1) {
                    color = -1;
                }
            }
            game.slots[index].color = color;
        }
    }
}

/// `populateRandomStartPosition` (`ea-GameLogic.cpp:809-1082`), including the
/// inverted free-spot test in the observer block. Distances use the retail
/// `sqrt(sqr(dx) + sqr(dy))` in single precision; a missing waypoint is one
/// million units away.
pub fn populate_random_start_position(
    game: &mut GameInfo,
    layout: &StartSpotLayout,
    rng: &mut Random,
) {
    const MISSING_WAYPOINT_DISTANCE: f32 = 1_000_000.0;

    let num_players = layout.num_players;
    assert!(
        num_players > 0,
        "populateRandomStartPosition needs at least one map start position"
    );

    // `Real startSpotDistance[MAX_SLOTS][MAX_SLOTS]`.
    let mut start_spot_distance = [[0.0f32; MAX_SLOTS]; MAX_SLOTS];
    for (i, row) in start_spot_distance.iter_mut().enumerate() {
        for (j, distance) in row.iter_mut().enumerate() {
            if i == j || i as i32 >= num_players || j as i32 >= num_players {
                continue;
            }
            *distance = match (
                layout.spots.get(i).copied().flatten(),
                layout.spots.get(j).copied().flatten(),
            ) {
                (Some(first), Some(second)) => {
                    let dx = first[0] - second[0];
                    let dy = first[1] - second[1];
                    (dx * dx + dy * dy).sqrt()
                }
                _ => MISSING_WAYPOINT_DISTANCE,
            };
        }
    }

    // "see if a start spot has been chosen at all yet"
    let mut has_start_spot_been_picked = false;
    let mut taken = [false; MAX_SLOTS];
    for (index, taken) in taken.iter_mut().enumerate() {
        *taken = index as i32 >= num_players;
    }
    for index in 0..MAX_SLOTS {
        let slot = &game.slots[index];
        if !slot.is_occupied() || slot.player_template == PLAYERTEMPLATE_OBSERVER {
            continue;
        }
        let position = slot.start_pos;
        // The original test is `posIdx >= 0 || posIdx >= numPlayers`; with
        // the parser's `-1..MAX_SLOTS` range that is `posIdx >= 0`.
        if position >= 0 || position >= num_players {
            has_start_spot_been_picked = true;
            taken[position as usize] = true;
        }
    }

    // The new way: teammates next to each other, teams far apart.
    let mut team_position = [PLAYERTEMPLATE_RANDOM; MAX_SLOTS];
    for index in 0..MAX_SLOTS {
        let slot = &game.slots[index];
        if !slot.is_occupied() || slot.player_template == PLAYERTEMPLATE_OBSERVER {
            continue;
        }
        let mut position = slot.start_pos;
        if position >= 0 && position < num_players {
            continue;
        }
        debug_assert!(
            position == -1,
            "non-random bad start position {position} in slot {index}"
        );

        let team = slot.team_number;
        if !has_start_spot_been_picked {
            // The first real spot is a random choice.
            while position == -1 {
                position = rng.inclusive_i32(0, num_players - 1);
                if game.is_start_position_taken(position, -1) {
                    position = -1;
                }
            }
            has_start_spot_been_picked = true;
            game.slots[index].start_pos = position;
            taken[position as usize] = true;
            if team > -1 {
                team_position[team as usize] = position;
            }
        } else if team < 0 || team_position[team as usize] == PLAYERTEMPLATE_RANDOM {
            // Team none, or this team has no position yet: pick the free
            // position farthest from every taken one.
            let mut farthest_distance = 0.0f32;
            let mut farthest_index = -1;
            for position in 0..num_players {
                if taken[position as usize] {
                    continue;
                }
                let mut distance = 0.0f32;
                for (other, taken) in taken.iter().enumerate().take(num_players as usize) {
                    if *taken && other as i32 != position {
                        distance += start_spot_distance[position as usize][other];
                    }
                }
                if farthest_index < 0 {
                    farthest_index = position;
                    farthest_distance = distance;
                } else if distance > farthest_distance {
                    farthest_distance = distance;
                    farthest_index = position;
                }
            }
            debug_assert!(
                farthest_index >= 0,
                "could not find a farthest start position"
            );
            game.slots[index].start_pos = farthest_index;
            taken[farthest_index as usize] = true;
            if team > -1 {
                team_position[team as usize] = farthest_index;
            }
        } else {
            // This team already has a position: pick the closest free one.
            let mut closest_distance = f32::MAX;
            let mut closest_index = 0;
            for n in 0..num_players {
                let distance =
                    start_spot_distance[team_position[team as usize] as usize][n as usize];
                if !taken[n as usize] && distance < closest_distance {
                    closest_distance = distance;
                    closest_index = n;
                }
            }
            debug_assert!(
                closest_distance < f32::MAX,
                "could not find a closest start position"
            );
            game.slots[index].start_pos = closest_index;
            taken[closest_index as usize] = true;
        }
    }

    // "now go back & assign observer spots"
    let mut num_players_in_game = 0;
    for slot in &game.slots {
        if slot.is_occupied() && slot.player_template != PLAYERTEMPLATE_OBSERVER {
            num_players_in_game += 1;
        }
    }
    for index in 0..MAX_SLOTS {
        let slot = &game.slots[index];
        if !slot.is_occupied() {
            continue;
        }
        if slot.player_template != PLAYERTEMPLATE_OBSERVER {
            continue;
        }
        let mut position = -1;
        if num_players_in_game == 0 {
            position = 0;
        }
        while position == -1 {
            position = rng.inclusive_i32(0, num_players - 1);
            // Inverted on purpose: the original repeats while the drawn spot
            // is *free*.
            if !game.is_start_position_taken(position, -1) {
                position = -1;
            }
        }
        game.slots[index].start_pos = position;
    }
}
