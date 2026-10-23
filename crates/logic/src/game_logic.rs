// Based on EA's GameLogic.cpp and SidesList.cpp; see reference/logic.json
// and reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The parts of `GameLogic::startNewGame` ported so far.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_data::multiplayer::MultiplayerSettings;
use iron_dunes_data::player_template::PlayerTemplateStore;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io;

/// `MAX_PLAYER_COUNT`: `SidesList::addSide` ignores further sides.
const MAX_SIDES: usize = 16;

/// The observer player `startNewGame` adds to every game, after any
/// multiplayer sides and before `validateSides`: a human side named
/// `ReplayObserver` of the `FactionObserver` template (no faction when
/// there is none), colored as the first multiplayer color, and its
/// singleton team `teamReplayObserver`. The side is dropped when the list
/// is full, but the team is still added. The original crashes without a
/// multiplayer color.
pub fn add_replay_observer(
    sides: &mut SidesList,
    name_keys: &mut NameKeyGenerator,
    player_templates: &mut PlayerTemplateStore,
    multiplayer: &MultiplayerSettings,
) -> io::Result<()> {
    let mut dict = Dict::default();
    set(name_keys, &mut dict, b"playerName", text(b"ReplayObserver"));
    set(
        name_keys,
        &mut dict,
        b"playerIsHuman",
        DictValue::Bool(true),
    );
    let display = "Observer".encode_utf16().collect();
    let display = DictValue::UnicodeString(display);
    set(name_keys, &mut dict, b"playerDisplayName", display);
    let observer = name_keys.name_to_key(b"FactionObserver");
    if let Some(index) = player_templates.find_index(observer, name_keys) {
        let key = player_templates.templates[index].name_key;
        let name = name_keys.key_to_name(key).unwrap_or_default().to_vec();
        set(name_keys, &mut dict, b"playerFaction", text(&name));
    }
    set(name_keys, &mut dict, b"playerAllies", text(b""));
    set(name_keys, &mut dict, b"playerEnemies", text(b""));
    let color = multiplayer
        .colors
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no multiplayer color"))?;
    let day = DictValue::Int(color.color as i32);
    set(name_keys, &mut dict, b"playerColor", day);
    let night = DictValue::Int(color.color_night as i32);
    set(name_keys, &mut dict, b"playerNightColor", night);
    set(
        name_keys,
        &mut dict,
        b"multiplayerStartIndex",
        DictValue::Int(0),
    );
    set(
        name_keys,
        &mut dict,
        b"multiplayerIsLocal",
        DictValue::Bool(false),
    );
    if sides.sides.len() < MAX_SIDES {
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }

    let mut team = Dict::default();
    set(
        name_keys,
        &mut team,
        b"teamName",
        text(b"teamReplayObserver"),
    );
    set(name_keys, &mut team, b"teamOwner", text(b"ReplayObserver"));
    set(
        name_keys,
        &mut team,
        b"teamIsSingleton",
        DictValue::Bool(true),
    );
    sides.teams.push(team);
    Ok(())
}

fn set(name_keys: &mut NameKeyGenerator, dict: &mut Dict, name: &[u8], value: DictValue) {
    dict.set(name_keys.name_to_key(name), value);
}

fn text(value: &[u8]) -> DictValue {
    DictValue::AsciiString(value.to_vec())
}
