// Based on EA's GameLogic.cpp and GameInfo.cpp (Zero Hour 1.04); see
// reference/ea-GameLogic.cpp and reference/checkouts/ea/GeneralsMD/Code/
// GameEngine/Source/GameNetwork/GameInfo.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameLogic::startNewGame` for a recorder playback: the replay's
//! `GameInfo` slots replace the shell's skirmish selection, the game runs in
//! `GAME_REPLAY`, and the local player becomes `ReplayObserver`.
//!
//! Retail's `RecorderClass::playbackFile` calls `InitRandom(seed)` before it
//! posts `MSG_NEW_GAME` (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/
//! Source/Common/Recorder.cpp:1156`), so every draw `startNewGame` makes --
//! duplicate-color cleanup, random factions/colors and random start positions
//! -- comes out of a freshly seeded game-logic stream. [`start_replay_game`]
//! therefore reseeds `random` first, then runs the three randomization steps
//! in `reference/ea-GameLogic.cpp:1226-1253`, builds the eight-slot player
//! dictionaries of `:1325-1455`, adds the observer (`:1460-1483`), creates
//! the players and scripts, sets `VICTORY_NOBUILDINGS` (`:1629-1630`) and
//! finally switches `ThePlayerList`'s local player to `ReplayObserver`
//! (`:2247-2254`).
use crate::dict::ascii;
use crate::game_logic::{add_replay_observer, prepare_skirmish_game_sides};
use crate::player::{GameMode, NewGameContext, PlayerList, VICTORY_NOBUILDINGS};
use crate::replay_slots::{
    check_for_duplicate_colors, populate_random_side_and_color, populate_random_start_position,
    StartSpotLayout,
};
use crate::script_engine::ScriptEngine;
use crate::team::TeamFactory;
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::game_info::{GameInfo, SlotState, MAX_SLOTS};
use iron_dunes_map::script::ScriptTemplateKeys;
use iron_dunes_map::sides::SidesList;
use iron_dunes_map::terrain_logic::Waypoint;
use std::io;

/// The replay-specific inputs `startNewGame` reads from `TheRecorder`'s
/// `GameInfo` and the loaded map.
pub struct ReplayStartInfo<'a> {
    /// The parsed replay slot list. It is mutated by the randomization
    /// steps, exactly as `GameSlot::setColor`/`setStartPos` mutate
    /// `TheRecorder->getGameInfo()`.
    pub game_info: &'a mut GameInfo,
    /// `MapMetaData::m_numPlayers` and the `Player_<n>_Start` waypoints the
    /// start-position assignment reads.
    pub layout: &'a StartSpotLayout,
    /// The header's ASCII local slot (`Recorder.cpp:874-889`), -1 when the
    /// recording has no local human.
    pub local_slot: i32,
    /// `Data\Scripts\SkirmishScripts.scb`, when the installation has it.
    pub standard_scripts: Option<&'a [u8]>,
    /// `Data\Scripts\MultiplayerScripts.scb`, when the installation has it.
    pub multiplayer_scripts: Option<&'a [u8]>,
    /// `MSG_NEW_GAME`'s difficulty argument (`prepareNewGame` ->
    /// `TheScriptEngine->setGlobalDifficulty`).
    pub difficulty: i32,
    /// The loaded map's script-template keys.
    pub templates: &'a ScriptTemplateKeys,
    /// `TerrainLogic`'s waypoints, for the teams' homes.
    pub waypoints: &'a [Waypoint],
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn text(value: &[u8]) -> DictValue {
    DictValue::AsciiString(value.to_vec())
}

fn set(
    name_keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    dict: &mut Dict,
    name: &[u8],
    value: DictValue,
) {
    dict.set(name_keys.name_to_key(name), value);
}

use crate::player::{DIFFICULTY_EASY, DIFFICULTY_HARD, DIFFICULTY_NORMAL};

/// `GameLogic::startNewGame`'s replay branch. The caller has already loaded
/// the map into `sides`/`waypoints` (retail loads it in the middle of
/// `startNewGame`, but the order relative to the slot dictionaries is all
/// that matters for this port) and passes the parsed replay `GameInfo`.
///
/// Returns the script engine, ready for the caller to install, after the
/// player list's local player has been switched to `ReplayObserver`. The
/// recorded local slot's player index is left in
/// [`PlayerList::local_slot_num`] for the victory conditions, which retail
/// caches before the switch (`reference/ea-GameLogic.cpp:1629`).
pub fn start_replay_game(
    players: &mut PlayerList,
    teams: &mut TeamFactory,
    sides: &mut SidesList,
    data: &mut GameData,
    info: ReplayStartInfo<'_>,
    random: &mut Random,
) -> io::Result<Box<ScriptEngine>> {
    start_game_from_info(players, teams, sides, data, info, random, GameMode::Replay)
}

/// `GameLogic::startNewGame`'s `GAME_SKIRMISH` start from
/// `TheSkirmishGameInfo` (`reference/ea-GameLogic.cpp:1200-1203`): the same
/// slot randomization, dictionaries, observer and multiplayer scripts as a
/// playback, from a stream `reallyDoStart` seeded with the game's seed
/// (`InitGameLogicRandom(TheSkirmishGameInfo->getSeed())`,
/// `SkirmishGameOptionsMenu.cpp:434`). The game stays `GAME_SKIRMISH` and the
/// local player stays the local slot's human. `info.local_slot` is
/// `getLocalSlotNum` (0 for the shell's skirmish) and `info.difficulty` is
/// `MSG_NEW_GAME`'s `DIFFICULTY_NORMAL`.
pub fn start_skirmish_game(
    players: &mut PlayerList,
    teams: &mut TeamFactory,
    sides: &mut SidesList,
    data: &mut GameData,
    info: ReplayStartInfo<'_>,
    random: &mut Random,
) -> io::Result<Box<ScriptEngine>> {
    start_game_from_info(
        players,
        teams,
        sides,
        data,
        info,
        random,
        GameMode::Skirmish,
    )
}

/// The shared `GameLogic::startNewGame` start from a `GameInfo` in `mode`:
/// [`start_replay_game`] and [`start_skirmish_game`] are its replay and
/// skirmish uses; a LAN game passes `GameMode::Lan`, which keeps the
/// local slot's human as the local player.
pub fn start_game_from_info(
    players: &mut PlayerList,
    teams: &mut TeamFactory,
    sides: &mut SidesList,
    data: &mut GameData,
    info: ReplayStartInfo<'_>,
    random: &mut Random,
    mode: GameMode,
) -> io::Result<Box<ScriptEngine>> {
    // `RecorderClass::playbackFile`'s `InitRandom(m_gameInfo.getSeed())`
    // (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/
    // Recorder.cpp:1156`), or the skirmish's `InitGameLogicRandom`. Nothing
    // may draw from the stream before this.
    *random = Random::new(info.game_info.seed as u32);

    // `checkForDuplicateColors` runs before the slot loop
    // (`reference/ea-GameLogic.cpp:1226`); the loop itself only saves the
    // original slot info and detects AI slots (`:1228-1242`).
    check_for_duplicate_colors(info.game_info, data);
    let mut is_skirmish_or_skirmish_replay = false;
    for slot in &mut info.game_info.slots {
        if !slot.is_occupied() {
            continue;
        }
        slot.save_off_original_info();
        if slot.is_ai() {
            is_skirmish_or_skirmish_replay = true;
        }
    }

    populate_random_side_and_color(info.game_info, data, info.game_info.seed as u32, random);
    populate_random_start_position(info.game_info, info.layout, random);

    // `startNewGame`'s slot loop (`reference/ea-GameLogic.cpp:1325-1455`):
    // one side per occupied slot, in slot order, then its singleton team.
    let local_slot = info.local_slot;
    let mut slot_dicts = Vec::new();
    for index in 0..MAX_SLOTS {
        let slot = &info.game_info.slots[index];
        if !slot.is_occupied() {
            continue;
        }
        let mut dict = Dict::default();
        let player_name = format!("player{index}");
        set(
            &mut data.name_keys,
            &mut dict,
            b"playerName",
            text(player_name.as_bytes()),
        );
        set(
            &mut data.name_keys,
            &mut dict,
            b"playerIsHuman",
            DictValue::Bool(slot.is_human()),
        );
        set(
            &mut data.name_keys,
            &mut dict,
            b"playerDisplayName",
            DictValue::UnicodeString(slot.name.clone()),
        );
        // A random template has already been replaced; a negative one is the
        // observer's `FactionObserver` (`GameInfo.cpp:1355-1364`).
        let template_name = if slot.player_template >= 0 {
            data.player_templates
                .templates
                .get(slot.player_template as usize)
                .map(|template| template.name_key)
        } else {
            let key = data.name_keys.name_to_key(b"FactionObserver");
            data.player_templates
                .find_index(key, &mut data.name_keys)
                .map(|index| data.player_templates.templates[index].name_key)
        };
        if let Some(key) = template_name {
            let name = data.name_keys.key_to_name(key).unwrap_or_default().to_vec();
            set(
                &mut data.name_keys,
                &mut dict,
                b"playerFaction",
                text(&name),
            );
        }

        // Allies and enemies: every other occupied slot, by team number. A
        // slot with no team (-1) is an enemy of everyone
        // (`reference/ea-GameLogic.cpp:1377-1410`).
        let mut enemies = Vec::new();
        let mut allies = Vec::new();
        for (other_index, other) in info.game_info.slots.iter().enumerate() {
            if other_index == index || !other.is_occupied() {
                continue;
            }
            let is_enemy = slot.team_number == -1 || other.team_number != slot.team_number;
            let list = if is_enemy { &mut enemies } else { &mut allies };
            if !list.is_empty() {
                list.push(b' ');
            }
            list.extend_from_slice(format!("player{other_index}").as_bytes());
        }
        set(
            &mut data.name_keys,
            &mut dict,
            b"playerAllies",
            text(&allies),
        );
        set(
            &mut data.name_keys,
            &mut dict,
            b"playerEnemies",
            text(&enemies),
        );

        let color = data
            .multiplayer
            .colors
            .get(slot.color as usize)
            .ok_or_else(|| {
                invalid(format!(
                    "replay slot {index} has color {} outside the multiplayer color list",
                    slot.color
                ))
            })?;
        set(
            &mut data.name_keys,
            &mut dict,
            b"playerColor",
            DictValue::Int(color.color as i32),
        );
        set(
            &mut data.name_keys,
            &mut dict,
            b"playerNightColor",
            DictValue::Int(color.color_night as i32),
        );
        // `multiplayerStartIndex` is the slot's start position, not its slot
        // index (`reference/ea-GameLogic.cpp:1412`).
        set(
            &mut data.name_keys,
            &mut dict,
            b"multiplayerStartIndex",
            DictValue::Int(slot.start_pos),
        );
        let is_local = slot.is_human()
            && local_slot >= 0
            && local_slot < MAX_SLOTS as i32
            && slot.name == info.game_info.slots[local_slot as usize].name;
        set(
            &mut data.name_keys,
            &mut dict,
            b"multiplayerIsLocal",
            DictValue::Bool(is_local),
        );

        if is_skirmish_or_skirmish_replay {
            set(
                &mut data.name_keys,
                &mut dict,
                b"playerIsSkirmish",
                DictValue::Bool(true),
            );
            let difficulty = match slot.state {
                SlotState::EasyAi => Some(DIFFICULTY_EASY),
                SlotState::MedAi => Some(DIFFICULTY_NORMAL),
                SlotState::BrutalAi => Some(DIFFICULTY_HARD),
                _ => None,
            };
            if let Some(difficulty) = difficulty {
                set(
                    &mut data.name_keys,
                    &mut dict,
                    b"skirmishDifficulty",
                    DictValue::Int(difficulty),
                );
            }
        }
        slot_dicts.push(dict);
    }

    // Playback is always a multiplayer session, so the skirmish side
    // preparation always runs (`reference/ea-GameLogic.cpp:1313-1316`).
    {
        let force_skirmish_ai = data.active_ai_data().force_skirmish_ai;
        let mut ctx = NewGameContext {
            name_keys: &mut data.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: Some(info.game_info.starting_cash),
            force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: info.waypoints,
        };
        prepare_skirmish_game_sides(
            sides,
            &slot_dicts,
            info.standard_scripts,
            info.templates,
            &mut ctx,
        )?;
    }

    // Always add the observer, then validate the sides
    // (`reference/ea-GameLogic.cpp:1460-1485`).
    add_replay_observer(
        sides,
        &mut data.name_keys,
        &mut data.player_templates,
        &data.multiplayer,
    )?;
    sides.validate_sides(&mut data.name_keys)?;

    teams.reset();
    // `prepareNewGame`'s `setGlobalDifficulty(diff)` comes before
    // `startNewGame` makes the players, whose AIs start at it.
    players.global_difficulty = info.difficulty;
    {
        let force_skirmish_ai = data.active_ai_data().force_skirmish_ai;
        let mut ctx = NewGameContext {
            name_keys: &mut data.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: Some(info.game_info.starting_cash),
            force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: info.waypoints,
        };
        players.new_game(teams, sides, &mut ctx)?;
    }
    // `new_game` keeps the skirmish mode for a staged skirmish start; the
    // recorder's mode is `GAME_REPLAY` (`reference/ea-GameLogic.cpp:1200-1206`).
    players.game_mode = mode;

    let mut scripts = crate::script_engine::new_map_for_players(
        teams,
        &mut data.name_keys,
        random,
        sides,
        players,
    );
    scripts.global_difficulty = info.difficulty;

    // `ThePlayer`'s skirmish difficulty: retail's `Player::initFromDict`
    // stores `skirmishDifficulty` on the player's AI
    // (`reference/ea-Player.cpp:908-917`). `init_from_dict` in this port does
    // not read the key yet, so the replay start applies the slot states to
    // the AI players it just created.
    for index in 0..MAX_SLOTS {
        let slot = &info.game_info.slots[index];
        if !slot.is_ai() {
            continue;
        }
        let name = format!("player{index}");
        let key = data.name_keys.name_to_key(name.as_bytes());
        let Some(player) = players.find_player_with_name_key(key) else {
            continue;
        };
        let difficulty = match slot.state {
            SlotState::EasyAi => DIFFICULTY_EASY,
            SlotState::MedAi => DIFFICULTY_NORMAL,
            SlotState::BrutalAi => DIFFICULTY_HARD,
            _ => continue,
        };
        if let Some(ai) = players.players[player].ai.as_mut() {
            ai.difficulty = difficulty;
        }
    }

    // `TheSidesList->getSideInfo(0)`'s multiplayer victory/defeat scripts
    // (`reference/ea-GameLogic.cpp:1503-1560`): only when more than one team
    // is present. The original copies each `scripts[0]` script to the head
    // of side 0's list after `ScriptEngine::newMap`, so their delays are not
    // re-rolled; the engine's side list gets them at its head here.
    let num_teams = {
        let mut count = 0;
        let mut last_team = i32::MIN;
        for slot in &info.game_info.slots {
            if slot.is_occupied()
                && slot.player_template != iron_dunes_formats::game_info::PLAYERTEMPLATE_OBSERVER
                && (slot.team_number == -1 || slot.team_number != last_team)
            {
                count += 1;
                last_team = slot.team_number;
            }
        }
        count
    };
    let multiplayer_scripts = info.multiplayer_scripts.filter(|_| num_teams > 1);
    if let Some(bytes) = multiplayer_scripts {
        let names: Vec<Vec<u8>> = slot_dicts
            .iter()
            .map(|dict| ascii(dict, data.name_keys.name_to_key(b"playerName")).unwrap_or_default())
            .collect();
        let parsed = iron_dunes_map::skirmish_scripts::parse_skirmish_scripts(
            bytes,
            &names,
            &mut data.name_keys,
            info.templates,
        )?;
        if let Some(list) = parsed.script_lists.first() {
            crate::script_engine::add_scripts_at_side_head(&mut scripts, 0, &list.scripts);
        }
    }

    // `TheVictoryConditions->cachePlayerPtrs()` runs while the recorded
    // local player is still local (`reference/ea-GameLogic.cpp:1629`), then
    // `setVictoryConditions(VICTORY_NOBUILDINGS)` (`:1630`).
    players.set_victory_conditions(VICTORY_NOBUILDINGS);
    if mode != GameMode::Replay {
        return Ok(scripts);
    }

    // `if (m_gameMode == GAME_REPLAY) ThePlayerList->setLocalPlayer(
    // findPlayerWithNameKey("ReplayObserver"))` (`:2247-2254`).
    let observer_key = data.name_keys.name_to_key(b"ReplayObserver");
    let observer = players
        .find_player_with_name_key(observer_key)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "the replay observer player was not created",
            )
        })?;
    players.local = observer;
    Ok(scripts)
}

/// The start-spot layout `populateRandomStartPosition` reads, from a map's
/// `MapMetaData`: `Player_<n>_Start` is one-based in the cache and zero-based
/// in [`StartSpotLayout`]. `waypoints` maps the waypoint names to their x/y
/// positions.
pub fn start_spot_layout(
    num_players: i32,
    waypoints: &std::collections::BTreeMap<Vec<u8>, [f32; 2]>,
) -> StartSpotLayout {
    let mut spots = Vec::new();
    for index in 0..num_players.max(0) {
        let name = format!("Player_{}_Start", index + 1);
        spots.push(waypoints.get(name.as_bytes()).copied());
    }
    StartSpotLayout::new(num_players, spots)
}

/// The `Player_<n>_Start` waypoints of a `MapMetaData`.
pub fn map_cache_start_spots(
    waypoints: &std::collections::BTreeMap<Vec<u8>, iron_dunes_data::fields::Coord3D>,
) -> std::collections::BTreeMap<Vec<u8>, [f32; 2]> {
    waypoints
        .iter()
        .map(|(name, position)| (name.clone(), [position.x, position.y]))
        .collect()
}

/// The `Player_<n>_Start` waypoints of a loaded `TerrainLogic`.
pub fn terrain_start_spots(
    waypoints: &[Waypoint],
) -> std::collections::BTreeMap<Vec<u8>, [f32; 2]> {
    waypoints
        .iter()
        .map(|waypoint| {
            (
                waypoint.name.clone(),
                [waypoint.location[0], waypoint.location[1]],
            )
        })
        .collect()
}
