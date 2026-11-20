// Based on EA's GameLogic.cpp and SidesList.cpp; see reference/logic.json
// and reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The parts of `GameLogic::startNewGame` ported so far.
use crate::dict::{ascii, boolean};
use crate::module::ModuleState;
use crate::object::{
    layer_for_destination, new_object, set_layer, set_off_map, set_orientation, set_position,
    set_trigger_area_flags_for_change_in_position, NewObjectContext, ObjectList,
};
use crate::pathfind;
use crate::player::{GameMode, NewGameContext, PlayerList, VICTORY_NOBUILDINGS};
use crate::properties::update_obj_values_from_map_properties;
use crate::script_engine::ScriptEngine;
use crate::team::{TeamFactory, MAX_GENERIC_SCRIPTS};
use crate::terrain::{ground_height, to_angle, Bridge, BridgeInfo, TerrainBridge};
use crate::upgrade::on_build_complete;
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_core::random::Random;
use oxide_hour_data::multiplayer::MultiplayerSettings;
use oxide_hour_data::player_template::PlayerTemplateStore;
use oxide_hour_data::thing::{ThingTemplate, KIND_OF_NAMES};
use oxide_hour_map::map_object::{
    normalize_angle, MapObject, FLAG_BRIDGE_POINT1, FLAG_BRIDGE_POINT2, FLAG_DRAWS_IN_MIRROR,
    FLAG_ROAD_POINT1, FLAG_ROAD_POINT2,
};
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::skirmish_scripts::{merge_skirmish_scripts, parse_skirmish_scripts};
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

/// `GameLogic::startNewGame`'s campaign setup after the map and its sides
/// are loaded: the observer side and its team
/// (`reference/ea-GameLogic.cpp:1460-1483`), `validateSides` (`:1485`),
/// `TeamFactory::reset` and `PlayerList::newGame` (`:1491-1492`), then
/// `ScriptEngine::newMap` (`:1498`), and finally `VICTORY_NOBUILDINGS`
/// (`:1629-1630`). The returned engine is ready for the caller to install
/// before the first frame.
///
/// This is only the campaign path. The caller keeps the multiplayer or
/// skirmish side preparation before the observer, and the terrain,
/// network starts, `PlayerList::newMap` and challenge relationships after
/// the returned engine. `ctx.waypoints` must already hold the map's team
/// homes. [`crate::script_engine::new_map_for_players`] documents its
/// deliberate name-based side-to-player mapping.
pub fn start_campaign_game(
    players: &mut PlayerList,
    teams: &mut TeamFactory,
    sides: &mut SidesList,
    ctx: &mut NewGameContext<'_>,
    multiplayer: &MultiplayerSettings,
    random: &mut Random,
) -> io::Result<Box<ScriptEngine>> {
    start_single_player_game(players, teams, sides, ctx, multiplayer, random)
}

/// `GameLogic::startNewGame`'s Generals' Challenge branch. A challenge game
/// runs in `GAME_SINGLE_PLAYER` but has a `TheChallengeGameInfo` whose only
/// occupied slot is the local human general. That slot is human, so
/// `isSkirmishOrSkirmishReplay` stays false and
/// `TheSidesList->prepareForMP_or_Skirmish` does **not** run
/// (`reference/ea-GameLogic.cpp:1313-1316`, `:1368-1514`): the map's own
/// sides and unqualified teams stay as loaded, and the opponent general's
/// map objects keep their `originalOwner` teams. Only after that are the
/// challenge slot's `player0` side and default team, the replay observer,
/// `validateSides` and `PlayerList::newGame` run. Callers place map objects
/// and apply [`PlayerList::apply_challenge_relationships`] after this, as
/// `startNewGame` does.
///
/// `slot` is the occupied challenge slot's dictionary as `startNewGame`
/// builds it: `playerName`, `playerIsHuman`, `playerDisplayName`,
/// `playerFaction`, the ally/enemy strings, `playerColor`,
/// `multiplayerStartIndex` and `multiplayerIsLocal`. It is added after the
/// map's sides, before the observer, with its `team<playerName>` singleton.
pub fn start_challenge_game(
    players: &mut PlayerList,
    teams: &mut TeamFactory,
    sides: &mut SidesList,
    ctx: &mut NewGameContext<'_>,
    multiplayer: &MultiplayerSettings,
    random: &mut Random,
    slot: &Dict,
) -> io::Result<Box<ScriptEngine>> {
    add_slot_side(sides, slot, ctx);
    start_single_player_game(players, teams, sides, ctx, multiplayer, random)
}

/// The tail both single-player branches share: replay observer, validation,
/// team factory reset, players and scripts, and `VICTORY_NOBUILDINGS`.
fn start_single_player_game(
    players: &mut PlayerList,
    teams: &mut TeamFactory,
    sides: &mut SidesList,
    ctx: &mut NewGameContext<'_>,
    multiplayer: &MultiplayerSettings,
    random: &mut Random,
) -> io::Result<Box<ScriptEngine>> {
    add_replay_observer(
        sides,
        &mut *ctx.name_keys,
        &mut *ctx.player_templates,
        multiplayer,
    )?;
    sides.validate_sides(ctx.name_keys)?;
    // `TheTeamFactory->reset()` starts the ids over before `newGame`;
    // `PlayerList::newGame`'s `initFromSides` clears again but keeps them.
    teams.reset();
    players.game_mode = GameMode::SinglePlayer;
    players.new_game(teams, sides, ctx)?;
    let scripts =
        crate::script_engine::new_map_for_players(teams, ctx.name_keys, random, sides, players);
    players.set_victory_conditions(VICTORY_NOBUILDINGS);
    Ok(scripts)
}

/// `startNewGame`'s slot loop for one occupied slot: the side dictionary
/// unchanged, then its singleton `team<playerName>`.
fn add_slot_side(sides: &mut SidesList, slot: &Dict, ctx: &mut NewGameContext<'_>) {
    let player_name_key = ctx.name_keys.name_to_key(b"playerName");
    let name = ascii(slot, player_name_key).unwrap_or_default();
    if sides.sides.len() < MAX_SIDES {
        sides.sides.push(SidesInfo {
            dict: slot.clone(),
            ..SidesInfo::default()
        });
    }
    let team_name = [b"team".as_slice(), name.as_slice()].concat();
    let mut team = Dict::default();
    set(
        &mut *ctx.name_keys,
        &mut team,
        b"teamName",
        text(&team_name),
    );
    set(&mut *ctx.name_keys, &mut team, b"teamOwner", text(&name));
    set(
        &mut *ctx.name_keys,
        &mut team,
        b"teamIsSingleton",
        DictValue::Bool(true),
    );
    sides.teams.push(team);
}

/// The team scripts `Player::initFromDict` qualifies with the start index.
const TEAM_SCRIPT_KEYS: [&[u8]; 7] = [
    b"teamOnCreateScript",
    b"teamOnIdleScript",
    b"teamOnUnitDestroyedScript",
    b"teamOnDestroyedScript",
    b"teamEnemySightedScript",
    b"teamAllClearScript",
    b"teamProductionCondition",
];

/// The `side` of the player template a side dictionary names.
fn template_side(ctx: &mut NewGameContext<'_>, dict: &Dict) -> Option<Vec<u8>> {
    let faction = ascii(dict, ctx.name_keys.name_to_key(b"playerFaction"))?;
    let key = ctx.name_keys.name_to_key(&faction);
    let index = ctx.player_templates.find_index(key, ctx.name_keys)?;
    Some(ctx.player_templates.templates[index].side.clone())
}

/// The team script named by `key`, with the qualifier appended when it is
/// not empty.
fn qualify_team_script(dict: &mut Dict, key: NameKey, qualifier: &[u8]) {
    let Some(mut value) = ascii(dict, key).filter(|value| !value.is_empty()) else {
        return;
    };
    value.extend_from_slice(qualifier);
    dict.set(key, DictValue::AsciiString(value));
}

/// `Player::initFromDict`'s skirmish branch, as a change to a [`SidesList`].
/// The slot's side already in `sides` is changed in place: a human slot
/// keeps its name and takes the Civilian skirmish side's scripts; a
/// computer slot drops the teams it owned and adds the skirmish teams
/// owned by its unqualified name plus a default team. The slot's
/// `playerIsSkirmish` mark is kept so only that occupied side becomes an
/// `AISkirmishPlayer`. A slot marked skirmish with no skirmish side of its
/// faction is forced human. Returns the qualified `m_playerName` a computer
/// skirmish slot takes, or `None` for a human or non-skirmish slot.
///
/// `skirmish_sides` is mutable because the human branch consumes the
/// Civilian list, as the original deletes it after the transfer. The side
/// keeps its unqualified `playerName` as the player lookup key (retail's
/// `m_playerNameKey`); the qualified name returns here for the player's
/// `m_playerName`. The copied teams therefore keep the original's
/// unqualified owner, which finds the staging player.
pub fn add_skirmish_player_side(
    sides: &mut SidesList,
    skirmish_sides: &mut [SidesInfo],
    skirmish_teams: &[Dict],
    slot: &Dict,
    start_index: u32,
    ctx: &mut NewGameContext<'_>,
) -> io::Result<Option<Vec<u8>>> {
    let player_name_key = ctx.name_keys.name_to_key(b"playerName");
    let player_name = ascii(slot, player_name_key).unwrap_or_default();
    let human_key = ctx.name_keys.name_to_key(b"playerIsHuman");
    let skirmish_key = ctx.name_keys.name_to_key(b"playerIsSkirmish");
    let start_index_key = ctx.name_keys.name_to_key(b"multiplayerStartIndex");
    let owner_key = ctx.name_keys.name_to_key(b"teamOwner");
    let team_name_key = ctx.name_keys.name_to_key(b"teamName");
    let slot_side = template_side(ctx, slot).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "a skirmish slot's player template is missing",
        )
    })?;
    let slot_index = sides.sides.iter().position(|side| {
        ascii(&side.dict, player_name_key).as_deref() == Some(player_name.as_slice())
    });

    let mut found = None;
    for (index, side) in skirmish_sides.iter().enumerate() {
        if template_side(ctx, &side.dict).as_deref() == Some(slot_side.as_slice()) {
            found = Some(index);
            break;
        }
    }

    let marked_skirmish = boolean(slot, skirmish_key).unwrap_or(false);
    let skirmish = marked_skirmish && found.is_some();
    let force_human = marked_skirmish && found.is_none();
    let human = boolean(slot, human_key).unwrap_or(false) || force_human;
    if human {
        // `TheSidesList->getSideInfo(getPlayerIndex())` always exists.
        let slot_index = slot_index.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a skirmish slot's side is missing",
            )
        })?;
        sides.sides[slot_index]
            .dict
            .set(human_key, DictValue::Bool(true));
        if !skirmish_sides.is_empty() {
            let civilian = skirmish_sides
                .iter()
                .position(|side| template_side(ctx, &side.dict).as_deref() == Some(b"Civilian"));
            if let Some(index) = civilian {
                let mut template_name =
                    ascii(&skirmish_sides[index].dict, player_name_key).unwrap_or_default();
                let qualifier = start_index.to_string();
                template_name.extend_from_slice(qualifier.as_bytes());
                let scripts = skirmish_sides[index].scripts.as_ref().map(|scripts| {
                    scripts.duplicate_and_qualify(
                        qualifier.as_bytes(),
                        &template_name,
                        &player_name,
                    )
                });
                if let Some(scripts) = scripts {
                    sides.sides[slot_index].scripts = Some(scripts);
                    // The original deletes the Civilian list after the copy,
                    // so a second human cannot take it as well.
                    skirmish_sides[index].scripts = None;
                }
            }
        }
        return Ok(None);
    }
    if !skirmish {
        // A computer slot that is not a skirmish player keeps its side;
        // `PlayerList::new_game` gives it the campaign AI.
        return Ok(None);
    }

    // A computer skirmish player: its side takes the skirmish side's
    // scripts, and the skirmish teams owned by the skirmish side's
    // unqualified name are copied.
    let index = found.expect("a skirmish computer slot has a skirmish side");
    let original_player_name =
        ascii(&skirmish_sides[index].dict, player_name_key).unwrap_or_default();
    let qualifier = start_index.to_string();
    let mut qualified_name = original_player_name.clone();
    qualified_name.extend_from_slice(qualifier.as_bytes());
    let scripts = skirmish_sides[index].scripts.as_ref().map(|scripts| {
        // `newPlayerName` is the slot's `pname`, not the qualified
        // `m_playerName`: `SIDE` parameters name the player's key.
        scripts.duplicate_and_qualify(qualifier.as_bytes(), &qualified_name, &player_name)
    });

    sides
        .teams
        .retain(|team| ascii(team, owner_key).as_deref() != Some(player_name.as_slice()));
    for team in skirmish_teams {
        if ascii(team, owner_key).as_deref() != Some(original_player_name.as_slice()) {
            continue;
        }
        let mut new_name = ascii(team, team_name_key).unwrap_or_default();
        new_name.extend_from_slice(qualifier.as_bytes());
        if sides
            .teams
            .iter()
            .any(|team| ascii(team, team_name_key).as_deref() == Some(new_name.as_slice()))
        {
            continue;
        }
        let mut team = team.clone();
        // `initFromDict` stores the slot's unqualified `pname`.
        team.set(owner_key, DictValue::AsciiString(player_name.clone()));
        team.set(team_name_key, DictValue::AsciiString(new_name));
        for name in TEAM_SCRIPT_KEYS {
            let key = ctx.name_keys.name_to_key(name);
            qualify_team_script(&mut team, key, qualifier.as_bytes());
        }
        for i in 0..MAX_GENERIC_SCRIPTS {
            let name = format!("teamGenericScriptHook{i}");
            let key = ctx.name_keys.name_to_key(name.as_bytes());
            qualify_team_script(&mut team, key, qualifier.as_bytes());
        }
        sides.teams.push(team);
    }

    // Staging only: `GameLogic::startNewGame` adds `team<pname>` before
    // the player exists, and `initFromDict` removes it again. Add the
    // qualified default team `setDefaultTeam` will look for when the
    // skirmish teams do not provide it. Its owner is the slot's
    // unqualified name, as the copied skirmish teams' owners are.
    let default_name = [b"team".as_slice(), qualified_name.as_slice()].concat();
    if !sides
        .teams
        .iter()
        .any(|team| ascii(team, team_name_key).as_deref() == Some(default_name.as_slice()))
    {
        let mut default_team = Dict::default();
        default_team.set(team_name_key, DictValue::AsciiString(default_name));
        default_team.set(owner_key, DictValue::AsciiString(player_name.clone()));
        default_team.set(
            ctx.name_keys.name_to_key(b"teamIsSingleton"),
            DictValue::Bool(true),
        );
        sides.teams.push(default_team);
    }

    // Retail hands `initFromDict` the slot's own dictionary, so its
    // `playerIsSkirmish` mark stays: only an occupied slot has it, and the
    // matching skirmish side was found above. `Player::init_from_dict`
    // reads the mark from there rather than from a process-wide force.
    // The side keeps the slot's unqualified `playerName` as its player
    // lookup key (retail's `m_playerNameKey`).
    if let Some(index) = slot_index {
        let side = &mut sides.sides[index];
        side.dict.set(human_key, DictValue::Bool(false));
        side.dict
            .set(start_index_key, DictValue::Int(start_index as i32));
        side.scripts = scripts;
    } else if sides.sides.len() < MAX_SIDES {
        let mut dict = slot.clone();
        dict.set(human_key, DictValue::Bool(false));
        dict.set(start_index_key, DictValue::Int(start_index as i32));
        sides.sides.push(SidesInfo {
            dict,
            build_list: Vec::new(),
            scripts,
        });
    }
    Ok(Some(qualified_name))
}

/// `GameLogic::startNewGame`'s multiplayer or skirmish side preparation:
/// the map's sides and teams are saved and its non-civilian sides removed
/// (`prepareForMP_or_Skirmish`), the standard skirmish scripts replace the
/// saved teams and scripts when no saved non-civilian side has any, and
/// each occupied slot's side and singleton default team are added. The
/// saved sides, teams and slots are kept until
/// [`crate::player::PlayerList::new_game`], so `Player::initFromDict`'s
/// skirmish branch runs after the caller's `SidesList::validate_sides`, as
/// in `startNewGame` (`reference/ea-GameLogic.cpp:1485-1492`).
///
/// `slots` are the dictionaries `startNewGame` builds for occupied slots,
/// in slot order, and `standard_scripts` is the contents of
/// `Data\Scripts\SkirmishScripts.scb` when it could be opened. The
/// original clears the skirmish teams before opening that file, so a
/// missing file leaves none; a malformed one is logged and reading stops,
/// leaving the cleared teams and the sides saved so far.
pub fn prepare_skirmish_game_sides(
    sides: &mut SidesList,
    slots: &[Dict],
    standard_scripts: Option<&[u8]>,
    templates: &ScriptTemplateKeys,
    ctx: &mut NewGameContext<'_>,
) -> io::Result<()> {
    let player_name_key = ctx.name_keys.name_to_key(b"playerName");
    let team_name_key = ctx.name_keys.name_to_key(b"teamName");
    let owner_key = ctx.name_keys.name_to_key(b"teamOwner");
    let singleton_key = ctx.name_keys.name_to_key(b"teamIsSingleton");
    let mut saved = sides.prepare_for_mp_or_skirmish(ctx.name_keys);
    if saved.needs_standard_scripts {
        // `m_skirmishTeamrec.clear()` runs before the file is opened.
        saved.teams.clear();
        if let Some(data) = standard_scripts {
            let known_players: Vec<Vec<u8>> = saved
                .sides
                .iter()
                .map(|side| ascii(&side.dict, player_name_key).unwrap_or_default())
                .collect();
            // The original logs a failed read and continues from
            // `prepareForMP_or_Skirmish` with the teams already cleared.
            if let Ok(parsed) =
                parse_skirmish_scripts(data, &known_players, ctx.name_keys, templates)
            {
                merge_skirmish_scripts(&mut saved.sides, &mut saved.teams, &parsed);
            }
        }
    }

    // `startNewGame`'s slot loop: `addSide`, then `addTeam`.
    for slot in slots {
        let name = ascii(slot, player_name_key).unwrap_or_default();
        if sides.sides.len() < MAX_SIDES {
            sides.sides.push(SidesInfo {
                dict: slot.clone(),
                ..SidesInfo::default()
            });
        }
        let mut team = Dict::default();
        team.set(
            team_name_key,
            DictValue::AsciiString([b"team".as_slice(), name.as_slice()].concat()),
        );
        team.set(owner_key, DictValue::AsciiString(name));
        team.set(singleton_key, DictValue::Bool(true));
        sides.teams.push(team);
    }

    // `PlayerList::new_game` runs `initFromDict` for each side after the
    // caller's `validateSides`; the saved skirmish sides are its input.
    crate::player::stage_skirmish_sides(saved.sides, saved.teams, slots.to_vec());
    Ok(())
}

/// `FLAG_ROAD_FLAGS` and `FLAG_BRIDGE_FLAGS`: road and bridge points,
/// which the terrain places.
const ROAD_OR_BRIDGE: i32 =
    FLAG_ROAD_POINT1 | FLAG_ROAD_POINT2 | FLAG_BRIDGE_POINT1 | FLAG_BRIDGE_POINT2;

/// What `startNewGame` does with a map object, in the order it does it.
/// `object` indexes the map objects, `template` the thing factory, and
/// `created` the object list's objects. Positions are on the ground of
/// the new map.
#[derive(Debug, Clone, PartialEq)]
pub enum Placement {
    /// A bridge or a piece to walk on top of a wall, made first, on the
    /// neutral player's default team.
    Bridge {
        object: usize,
        template: usize,
        created: usize,
        position: [f32; 3],
        angle: f32,
    },
    /// An optimized tree: a drawable made and destroyed, nothing in logic.
    Tree {
        object: usize,
        template: usize,
        position: [f32; 3],
        angle: f32,
    },
    /// A prop, or fluff made a prop: handed to the terrain visual.
    Prop {
        object: usize,
        template: usize,
        position: [f32; 3],
        angle: f32,
    },
    /// A logic object, on the team its original owner names, which is
    /// activated.
    Object {
        object: usize,
        template: usize,
        created: usize,
        draws_in_mirror: bool,
        position: [f32; 3],
        angle: f32,
    },
}

/// The settings `startNewGame` reads for placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementOptions {
    /// `GlobalData::m_useTrees` (always on in multiplayer recordings):
    /// shrubbery is skipped without it.
    pub use_trees: bool,
    /// Whether fluff (cleared by building, not a fence) becomes a prop:
    /// unless the static LOD is high, or custom with volumetric shadows,
    /// and always in multiplayer recordings.
    pub force_fluff_to_prop: bool,
}

pub(crate) fn is_kind_of(template: &ThingTemplate, name: &str) -> bool {
    let bit = kind_of_bits().get(name).copied();
    bit.is_some_and(|bit| template.kind_of & (1 << bit) != 0)
}

/// A `KindOf` name's bit, its first place in [`KIND_OF_NAMES`] as
/// [`kind_of_bits`] keeps it, for `kind_of!` to find at compile time.
pub(crate) const fn kind_of_bit(name: &str) -> Option<u32> {
    match const_position(&KIND_OF_NAMES, name) {
        Some(i) => Some(i as u32),
        None => None,
    }
}

/// The first place of `name` in `names`, as `iter().position` finds it, for
/// a compile-time lookup.
pub(crate) const fn const_position(names: &[&str], name: &str) -> Option<usize> {
    let name = name.as_bytes();
    let mut i = 0;
    while i < names.len() {
        let candidate = names[i].as_bytes();
        if candidate.len() == name.len() {
            let mut j = 0;
            while j < name.len() && candidate[j] == name[j] {
                j += 1;
            }
            if j == name.len() {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// [`is_kind_of`] for a bit `kind_of!` found.
#[inline]
pub(crate) fn has_kind_of_bit(template: &ThingTemplate, bit: Option<u32>) -> bool {
    bit.is_some_and(|bit| template.kind_of & (1 << bit) != 0)
}

/// The `KindOf` names by bit, hashed FNV-1a: the names are short and
/// known, so the keyed default hash only costs time.
type KindOfBits =
    std::collections::HashMap<&'static str, usize, std::hash::BuildHasherDefault<Fnv1a>>;

/// FNV-1a, 64 bits.
struct Fnv1a(u64);

impl Default for Fnv1a {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl std::hash::Hasher for Fnv1a {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// Each `KindOf` name's bit: its first place in [`KIND_OF_NAMES`], as a
/// search of the list finds it.
fn kind_of_bits() -> &'static KindOfBits {
    static BITS: std::sync::OnceLock<KindOfBits> = std::sync::OnceLock::new();
    BITS.get_or_init(|| {
        let mut bits = KindOfBits::default();
        for (bit, &name) in KIND_OF_NAMES.iter().enumerate() {
            bits.entry(name).or_insert(bit);
        }
        bits
    })
}

fn is_bridge_like(template: &ThingTemplate) -> bool {
    template.is_bridge || kind_of!(template, "WALK_ON_TOP_OF_WALL")
}

/// `handleNameChange`: two renamed units take their new names (and
/// templates) before the second pass.
fn handle_name_change(object: &mut MapObject) {
    if object.name == b"AmericaTankLeopard" {
        object.name = b"AmericaTankCrusader".to_vec();
    }
    if object.name == b"AmericaVehicleHumVee" {
        object.name = b"AmericaVehicleHumvee".to_vec();
    }
}

/// `TerrainLogic::addBridgeToLogic`: the `Bridge` constructor makes a
/// `GenericBridge` object for the damage system, with no team, at the
/// middle of the bridge's first left and last right corners, takes the
/// map object's properties, and turns it from the from side to the to
/// side (the angle of its left edge). Then the pathfinder gives it the
/// first unused layer above the ground (`addBridge`), the ground once
/// the 14 others are taken. The bridge's towers are not made in the
/// original.
fn add_bridge_to_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bridge: &TerrainBridge,
    object: &MapObject,
) -> io::Result<()> {
    let info = bridge.info;
    let mut logic = Bridge::new(object.name.clone(), info);
    if let Some(template) = ctx.things.find_index(b"GenericBridge") {
        let created = new_object(list, ctx, template, None, 0)?;
        let center = [0, 1, 2].map(|i| (info.from_left[i] + info.to_right[i]) / 2.0);
        set_position(list, ctx, created, center)?;
        logic.object = Some(list.objects[created].id);
        update_obj_values_from_map_properties(list, created, &object.properties, ctx)?;
        let angle = to_angle([
            info.to_left[0] - info.from_left[0],
            info.to_left[1] - info.from_left[1],
        ]);
        set_orientation(list, ctx, created, angle)?;
    }
    logic.layer = list.pathfinder.add_bridge(list.bridges.len());
    list.bridges.push(logic);
    Ok(())
}

/// The `Bridge` constructor's four corners (from left, to left, from
/// right, to right) from the position and the products `halfsizeY*c`,
/// `halfsizeX*s`, `halfsizeX*c` and `halfsizeY*s`, summed as 1.04
/// compiles them (0x4e7cca-0x4e7d91): `toLeft.y` and `toRight.x` add the
/// two products before the position, unlike the source's order.
fn landmark_corners(p: [f32; 3], [hy_c, hx_s, hx_c, hy_s]: [f32; 4]) -> [[f32; 3]; 4] {
    let [x, y, z] = p;
    [
        [x - hx_c - hy_s, hy_c + y - hx_s, z],
        [hx_c + x - hy_s, hx_s + hy_c + y, z],
        [x - hx_c + hy_s, y - hy_c - hx_s, z],
        [hy_s + hx_c + x, y - hy_c + hx_s, z],
    ]
}

/// `TerrainLogic::addLandmarkBridgeToLogic`: the `Bridge` constructor
/// for an object placed on the map: the rectangle of its geometry's radii,
/// turned with it, at its height. If the roads name a bridge for its
/// template, the bridge's four towers ([`create_tower`]) stand off its
/// corners along its width, each by its own major radius (or the last
/// tower's that had a template, from half a cell). Then the pathfinder
/// gives it a layer.
fn add_landmark_bridge_to_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    created: usize,
) -> io::Result<()> {
    let o = &list.objects[created];
    let [x, y, z] = o.position;
    let (half_x, half_y) = (o.geometry.major_radius, o.geometry.minor_radius);
    let (sin, cos) = crate::art::sin_cos_x87(o.orientation);
    let products = [half_y * cos, half_x * sin, half_x * cos, half_y * sin];
    let [from_left, to_left, from_right, to_right] = landmark_corners([x, y, z], products);
    let middle = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
    let info = BridgeInfo {
        from: middle(from_left, from_right),
        to: middle(to_left, to_right),
        bridge_width: 2.0 * half_y,
        from_left,
        from_right,
        to_left,
        to_right,
    };
    let template = o.template;
    let name = ctx.things.templates[template].name.clone();
    let mut logic = Bridge::new(name.clone(), info);
    logic.object = Some(o.id);
    let road = ctx
        .terrain
        .and_then(|t| t.roads)
        .and_then(|r| r.find_bridge(&name));
    if let Some(road) = road {
        // `Coord2D::normalize`.
        let (vx, vy) = (to_left[0] - to_right[0], to_left[1] - to_right[1]);
        let length = (vx * vx + vy * vy).sqrt();
        let v = if length != 0.0 {
            [vx / length, vy / length]
        } else {
            [vx, vy]
        };
        let corners = [from_left, from_right, to_left, to_right];
        let mut offset = crate::pathfind::PATHFIND_CELL_SIZE_F / 2.0;
        for (kind, corner) in corners.into_iter().enumerate() {
            let tower = ctx.things.find_index(&road.tower_object_name[kind]);
            if let Some(tower) = tower {
                offset = ctx.things.templates[tower].geometry.major_radius;
            }
            // From left, from right, to left, to right.
            let side = if kind % 2 == 0 { offset } else { -offset };
            let pos = [corner[0] + v[0] * side, corner[1] + v[1] * side, corner[2]];
            if let Some(tower) = tower {
                create_tower(list, ctx, created, tower, kind, pos)?;
            }
        }
    }
    logic.layer = list.pathfinder.add_bridge(list.bridges.len());
    list.bridges.push(logic);
    Ok(())
}

/// `Bridge::createTower`: on the bridge's team, at the point, facing
/// away from the bridge's middle at the from end, tied to the bridge and
/// it to the tower. An indestructible bridge's tower is too.
fn create_tower(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bridge: usize,
    template: usize,
    kind: usize,
    pos: [f32; 3],
) -> io::Result<()> {
    let team = Some(list.objects[bridge].team);
    let created = new_object(list, ctx, template, team, 0)?;
    set_position(list, ctx, created, pos)?;
    let orientation = list.objects[bridge].orientation;
    let angle = if kind < 2 {
        orientation + std::f32::consts::PI
    } else {
        orientation
    };
    set_orientation(list, ctx, created, angle)?;
    let (tower_id, bridge_id) = (list.objects[created].id, list.objects[bridge].id);
    for module in &mut list.objects[bridge].modules {
        if let ModuleState::Bridge { towers, .. } = &mut module.state {
            towers[kind] = tower_id;
            break;
        }
    }
    for module in &mut list.objects[created].modules {
        if let ModuleState::BridgeTower { bridge, tower_type } = &mut module.state {
            *bridge = bridge_id;
            *tower_type = kind as u8;
            break;
        }
    }
    if crate::body::is_indestructible(&list.objects[bridge]) {
        crate::body::set_indestructible(list, ctx, created, true);
    }
    Ok(())
}

/// `Thing::setOrientation`'s rotation for a map object, whose cross
/// products the MSVC x87 build folds with `z = (0, 0, 1)` and `u.z = 0`.
/// `y.x` is `+0 - Sin(angle)` and `x.y` is `+0 - y.x`: the first keeps
/// the unary negated sine's signed zero, while the second produces a
/// positive zero for either sign of a zero sine (the trace's two
/// `Amb_WinterNatureWindCold` objects have the map angle `-0.0` and
/// retail's rotation is `[1, +0; +0, 1]`). This is
/// [`crate::art::orientation_rotation`].
pub fn map_object_rotation(angle: f32) -> [[f32; 3]; 3] {
    crate::art::orientation_rotation(angle)
}

/// `startNewGame`'s two passes over the map objects for a new game (not
/// a saved one), after the terrain logic's `newMap`, which adds the
/// terrain's bridges ([`add_bridge_to_logic`]): bridge-like objects
/// first, then the rest, made with [`new_object`] as each is reached.
/// Objects with road or bridge point flags, or without a template, are
/// skipped. A map object's template is the one its name finds
/// (case-sensitive); the original looks it up as the map loads, against
/// the same templates. Not ported yet: the map properties the objects
/// read. Between the passes the pathfinder's
/// cells are classified ([`pathfind::new_map`]); objects of the second
/// pass then run `onBuildComplete`, as if built, and mark their
/// footprints on the cells.
pub fn place_map_objects(
    objects: &mut [MapObject],
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    options: PlacementOptions,
) -> io::Result<Vec<Placement>> {
    let things = ctx.things;
    let mut placements = Vec::new();
    let terrain = ctx.terrain;
    let at = |object: &MapObject| -> io::Result<([f32; 3], f32)> {
        let [x, y, z] = object.location;
        let position = [x, y, z + ground_height(terrain, x, y)];
        Ok((position, normalize_angle(object.angle)?))
    };
    // The client's road buffer reads the road points as the map loads.
    if let Some(art) = ctx.art {
        let mut art = art.borrow_mut();
        art.road_points = crate::art::road_point_pairs(objects);
        // And the terrain visual's load, its scorch objects.
        art.map_scorches = crate::art::map_scorches(objects, ctx.name_keys);
    }
    // The terrain logic's newMap, through the client's bridge buffer,
    // adds the bridges the terrain loaded.
    if let Some(terrain) = terrain {
        for bridge in &terrain.bridges {
            add_bridge_to_logic(list, ctx, bridge, &objects[bridge.map_object])?;
        }
        crate::bridge::update_bridge_damage_states(list, ctx)?;
    }

    let mut templates: Vec<_> = objects.iter().map(|o| things.find_index(&o.name)).collect();
    for (index, object) in objects.iter().enumerate() {
        let Some(template) = templates[index] else {
            continue;
        };
        if object.flags & ROAD_OR_BRIDGE != 0 || !is_bridge_like(&things.templates[template]) {
            continue;
        }
        let team = ctx.players.players[0].default_team;
        let created = new_object(list, ctx, template, team, 0)?;
        let (position, angle) = at(object)?;
        let made = &mut list.objects[created];
        made.orientation = angle;
        made.rotation = Some(map_object_rotation(angle));
        made.position = position;
        made.altitude_cache.set(None);
        if position.iter().any(|p| p.abs() > 0.01) {
            set_trigger_area_flags_for_change_in_position(list, ctx, created)?;
            set_off_map(list, ctx, created);
        }
        if things.templates[template].is_bridge {
            add_landmark_bridge_to_logic(list, ctx, created)?;
        }
        if kind_of!(&things.templates[template], "WALK_ON_TOP_OF_WALL") {
            let id = list.objects[created].id;
            list.pathfinder.add_wall_piece(id);
        }
        update_obj_values_from_map_properties(list, created, &object.properties, ctx)?;
        placements.push(Placement::Bridge {
            object: index,
            template,
            created,
            position,
            angle,
        });
    }

    // The pathfinder's cells are classified before the other objects.
    pathfind::new_map(list, ctx);

    for (index, object) in objects.iter_mut().enumerate() {
        if object.flags & ROAD_OR_BRIDGE != 0 {
            continue;
        }
        let name = object.name.clone();
        handle_name_change(object);
        if object.name != name {
            templates[index] = things.find_index(&object.name);
        }
        let Some(template) = templates[index] else {
            continue;
        };
        let thing = &things.templates[template];
        if is_bridge_like(thing) || (kind_of!(thing, "SHRUBBERY") && !options.use_trees) {
            continue;
        }
        let (position, angle) = at(object)?;
        if kind_of!(thing, "OPTIMIZED_TREE") {
            placements.push(Placement::Tree {
                object: index,
                template,
                position,
                angle,
            });
            continue;
        }
        let fluff = kind_of!(thing, "CLEARED_BY_BUILD") && thing.fence_width == 0.0;
        if kind_of!(thing, "PROP") || (fluff && options.force_fluff_to_prop) {
            placements.push(Placement::Prop {
                object: index,
                template,
                position,
                angle,
            });
            continue;
        }
        let key = ctx.name_keys.name_to_key(b"originalOwner");
        let owner = ascii(&object.properties, key).unwrap_or_default();
        let team = ctx.players.validate_team(&owner, ctx.teams, ctx.name_keys);
        let created = new_object(list, ctx, template, team, 0)?;
        // The drawable is mirrored by the map flag or the made object's
        // kind, which a build variation can change.
        let made_thing = &things.templates[list.objects[created].template];
        let draws_in_mirror = object.flags & FLAG_DRAWS_IN_MIRROR != 0
            || kind_of!(made_thing, "CAN_CAST_REFLECTIONS");
        if kind_of!(made_thing, "STICK_TO_TERRAIN_SLOPE") {
            // `startNewGame` turns the object and then moves it; both steps
            // align a slope sticker on the terrain at its orientation.
            set_orientation(list, ctx, created, angle)?;
            set_position(list, ctx, created, position)?;
        } else {
            let made = &mut list.objects[created];
            made.orientation = angle;
            made.rotation = Some(map_object_rotation(angle));
            made.position = position;
            made.altitude_cache.set(None);
        }
        // setOrientation and setPosition move a payload's riders with it,
        // and the position puts a unit on the pathfinder's cells.
        let moved = position.iter().any(|p| p.abs() > 0.01);
        if moved || angle.abs() > 0.01 {
            crate::contain::redeploy_occupants(list, ctx, created)?;
        }
        if moved {
            set_trigger_area_flags_for_change_in_position(list, ctx, created)?;
            set_off_map(list, ctx, created);
        }
        update_obj_values_from_map_properties(list, created, &object.properties, ctx)?;
        // The layer nearest its height.
        let layer = layer_for_destination(list, ctx, position)?;
        set_layer(list, ctx, created, layer)?;
        // Made as if built.
        on_build_complete(list, created, ctx)?;
        // The original activates the team it asked for, which is null
        // (and crashes) where validateTeam finds none.
        if let Some(team) = team {
            ctx.teams.teams[team].set_active();
        }
        pathfind::add_object_to_pathfind_map(list, ctx, created);
        placements.push(Placement::Object {
            object: index,
            template,
            created,
            draws_in_mirror,
            position,
            angle,
        });
    }
    Ok(placements)
}

#[cfg(test)]
mod tests {
    #[test]
    fn landmark_corners_add_the_products_first_where_retail_does() {
        // At 2^24 a lone 1.0 rounds away; two added together first do not.
        let big = 16_777_216.0f32;
        let [from_left, to_left, from_right, to_right] =
            landmark_corners([big, big, 0.0], [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(to_left[1], big + 2.0);
        assert_eq!(to_right[0], big + 2.0);
        // The source's order, which the other sums keep.
        assert_eq!(from_left[1], big + 1.0 - 1.0);
        assert_eq!(from_right[0], big - 1.0 + 1.0);
        assert_eq!(to_left[0], 1.0 + big - 1.0);
    }

    use super::*;
    use crate::player::{AiKind, PlayerList, PlayerType};
    use crate::team::TeamFactory;
    use oxide_hour_data::GameData;
    use oxide_hour_formats::ini::LoadType;
    use oxide_hour_map::script::{Parameter, Script, ScriptAction, ScriptList};
    use oxide_hour_map::script_templates::parameter;
    use oxide_hour_map::terrain_logic::Waypoint;

    const TEMPLATES: &str = "\
Science SCIENCE_America
End
Rank 1
  SkillPointsNeeded = 0
  SciencesGranted = SCIENCE_America
  SciencePurchasePointsGranted = 1
End
PlayerTemplate FactionAmerica
  Side = America
  PreferredColor = R:0 G:0 B:255
  IntrinsicSciences = SCIENCE_America
End
PlayerTemplate FactionCivilian
  Side = Civilian
  PreferredColor = R:255 G:255 B:255
End
";

    fn dict(name_keys: &mut NameKeyGenerator, pairs: &[(&str, DictValue)]) -> Dict {
        let mut dict = Dict::default();
        for (name, value) in pairs {
            dict.set(name_keys.name_to_key(name.as_bytes()), value.clone());
        }
        dict
    }

    fn text(value: &str) -> DictValue {
        DictValue::AsciiString(value.into())
    }

    fn side(dict: Dict) -> SidesInfo {
        SidesInfo {
            dict,
            ..SidesInfo::default()
        }
    }

    fn read(name_keys: &mut NameKeyGenerator, dict: &Dict, name: &str) -> Option<Vec<u8>> {
        ascii(dict, name_keys.name_to_key(name.as_bytes()))
    }

    fn script(name: &str) -> Script {
        Script {
            name: name.into(),
            comment: Vec::new(),
            condition_comment: Vec::new(),
            action_comment: Vec::new(),
            is_active: true,
            is_one_shot: false,
            easy: true,
            normal: true,
            hard: true,
            is_subroutine: false,
            delay_evaluation_seconds: 0,
            or_conditions: Vec::new(),
            actions: Vec::new(),
            false_actions: Vec::new(),
        }
    }

    fn script_list(name: &str) -> ScriptList {
        ScriptList {
            scripts: vec![script(name)],
            ..ScriptList::default()
        }
    }

    fn side_script_list(name: &str) -> ScriptList {
        let mut list = script_list(name);
        let mut side = Parameter::new(parameter::SIDE, 0);
        side.string = b"player0".to_vec();
        list.scripts[0].actions.push(ScriptAction {
            action_type: 0,
            parameters: vec![side],
        });
        list
    }

    fn skirmish_side(name_keys: &mut NameKeyGenerator, name: &str, faction: &str) -> SidesInfo {
        SidesInfo {
            dict: dict(
                name_keys,
                &[("playerName", text(name)), ("playerFaction", text(faction))],
            ),
            ..SidesInfo::default()
        }
    }

    fn new_context<'a>(
        data: &'a mut GameData,
        keys: &'a mut NameKeyGenerator,
        waypoints: &'a [Waypoint],
        force_skirmish_ai: bool,
    ) -> NewGameContext<'a> {
        NewGameContext {
            name_keys: keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints,
        }
    }

    /// The chunks a `SkirmishScripts.scb` stand-in needs.
    const SCRIPT_LABELS: &[&str] = &[
        "PlayerScriptsList",
        "ScriptList",
        "Script",
        "ScriptsPlayers",
        "ScriptTeams",
        "playerName",
        "teamName",
        "teamOwner",
    ];

    fn script_id(label: &str) -> i32 {
        SCRIPT_LABELS.iter().position(|l| *l == label).unwrap() as i32 + 1
    }

    #[derive(Default, Clone)]
    struct ChunkBody(Vec<u8>);

    impl ChunkBody {
        fn int(mut self, value: i32) -> Self {
            self.0.extend(value.to_le_bytes());
            self
        }
        fn string(mut self, value: &str) -> Self {
            self.0.extend((value.len() as u16).to_le_bytes());
            self.0.extend(value.as_bytes());
            self
        }
        fn bytes(mut self, data: &[u8]) -> Self {
            self.0.extend(data);
            self
        }
        fn dict(mut self, pairs: &[(&str, &str)]) -> Self {
            self.0.extend((pairs.len() as u16).to_le_bytes());
            for (key, value) in pairs {
                self = self.int((script_id(key) << 8) | 3).string(value);
            }
            self
        }
        fn chunk(self, label: &str, version: u16) -> Vec<u8> {
            let mut out = (script_id(label) as u32).to_le_bytes().to_vec();
            out.extend(version.to_le_bytes());
            out.extend((self.0.len() as i32).to_le_bytes());
            out.extend(self.0);
            out
        }
    }

    fn script_file(chunks: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"CkMp".to_vec();
        out.extend((SCRIPT_LABELS.len() as i32).to_le_bytes());
        for (i, label) in SCRIPT_LABELS.iter().enumerate() {
            out.push(label.len() as u8);
            out.extend(label.as_bytes());
            out.extend((i as u32 + 1).to_le_bytes());
        }
        out.extend(chunks.concat());
        out.extend(ChunkBody::default().int(0).chunk("Script", 1));
        out
    }

    /// A version 1 script, then the player names and teams of
    /// `Data\Scripts\SkirmishScripts.scb`.
    fn standard_scripts(lists: &[&str], names: &[&str], teams: &[(&str, &str)]) -> Vec<u8> {
        let mut scripts = ChunkBody::default();
        for name in lists {
            let script = ChunkBody::default()
                .string(name)
                .string("")
                .string("")
                .string("")
                .bytes(&[1, 0, 0, 0, 0, 0])
                .chunk("Script", 1);
            scripts = scripts.bytes(&ChunkBody::default().bytes(&script).chunk("ScriptList", 1));
        }
        let mut players = ChunkBody::default().int(0).int(names.len() as i32);
        for name in names {
            players = players.string(name);
        }
        let mut team_body = ChunkBody::default();
        for (name, owner) in teams {
            team_body = team_body.bytes(
                &ChunkBody::default()
                    .dict(&[("teamName", name), ("teamOwner", owner)])
                    .0,
            );
        }
        script_file(&[
            scripts.chunk("PlayerScriptsList", 1),
            players.chunk("ScriptsPlayers", 2),
            team_body.chunk("ScriptTeams", 1),
        ])
    }

    #[test]
    fn a_computer_slot_gets_the_qualified_player_side_scripts_and_teams() {
        let mut data = GameData::default();
        data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let slot = dict(
            &mut keys,
            &[
                ("playerName", text("player0")),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(false)),
                ("playerIsSkirmish", DictValue::Bool(true)),
                ("playerColor", DictValue::Int(0x12_3456)),
                ("multiplayerStartIndex", DictValue::Int(2)),
            ],
        );
        let mut skirmish = skirmish_side(&mut keys, "player0", "FactionAmerica");
        skirmish.scripts = Some(side_script_list("Build"));
        let mut skirmish_sides = [skirmish];
        let skirmish_teams = [dict(
            &mut keys,
            &[
                ("teamName", text("Attackers")),
                ("teamOwner", text("player0")),
                ("teamOnCreateScript", text("OnCreate")),
                ("teamProductionCondition", text("")),
                ("teamGenericScriptHook0", text("Hook")),
            ],
        )];
        // The side and team `GameLogic::startNewGame` adds for the slot.
        let mut sides = SidesList {
            sides: vec![
                side(dict(&mut keys, &[("playerName", text(""))])),
                side(slot.clone()),
                side(dict(
                    &mut keys,
                    &[
                        ("playerName", text("Observer")),
                        ("playerIsHuman", DictValue::Bool(true)),
                    ],
                )),
            ],
            teams: vec![dict(
                &mut keys,
                &[
                    ("teamName", text("teamplayer0")),
                    ("teamOwner", text("player0")),
                    ("teamIsSingleton", DictValue::Bool(true)),
                ],
            )],
        };
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let qualified = {
            let mut ctx = new_context(&mut data, &mut keys, &[], false);
            let qualified = add_skirmish_player_side(
                &mut sides,
                &mut skirmish_sides,
                &skirmish_teams,
                &slot,
                2,
                &mut ctx,
            )
            .unwrap();
            assert!(!ctx.force_skirmish_ai);
            qualified
        };
        assert_eq!(qualified.as_deref(), Some(&b"player02"[..]));

        // The slot's side is changed in place, not duplicated.
        assert_eq!(sides.sides.len(), 3);
        let made = &sides.sides[1];
        assert_eq!(
            read(&mut keys, &made.dict, "playerName").unwrap(),
            b"player0"
        );
        assert_eq!(
            read(&mut keys, &made.dict, "playerFaction").unwrap(),
            b"FactionAmerica"
        );
        assert_eq!(
            made.dict.get(keys.name_to_key(b"playerIsSkirmish")),
            Some(&DictValue::Bool(true))
        );
        assert_eq!(
            made.dict.get(keys.name_to_key(b"playerIsHuman")),
            Some(&DictValue::Bool(false))
        );
        assert_eq!(
            made.dict.get(keys.name_to_key(b"multiplayerStartIndex")),
            Some(&DictValue::Int(2))
        );
        assert_eq!(
            made.dict.get(keys.name_to_key(b"playerColor")),
            Some(&DictValue::Int(0x12_3456))
        );
        let made_scripts = made.scripts.as_ref().unwrap();
        assert_eq!(made_scripts.scripts[0].name, b"Build2");
        // `newPlayerName` is the slot's unqualified `pname`; the original
        // only makes this player's displayed name `player02`.
        assert_eq!(
            made_scripts.scripts[0].actions[0].parameters[0].string,
            b"player0"
        );

        let team_names: Vec<_> = sides
            .teams
            .iter()
            .map(|team| read(&mut keys, team, "teamName").unwrap())
            .collect();
        // `teamplayer0` belonged to the slot and is removed; the copied
        // skirmish team keeps the original's unqualified owner.
        assert_eq!(
            team_names,
            [b"Attackers2".to_vec(), b"teamplayer02".to_vec()]
        );
        let attackers = &sides.teams[0];
        // Retail's `initFromDict` owner, the slot's unqualified `pname`;
        // the player keeps that as its lookup key.
        assert_eq!(read(&mut keys, attackers, "teamOwner").unwrap(), b"player0");
        assert_eq!(
            read(&mut keys, attackers, "teamOnCreateScript").unwrap(),
            b"OnCreate2"
        );
        assert_eq!(
            read(&mut keys, attackers, "teamGenericScriptHook0").unwrap(),
            b"Hook2"
        );
        // Empty scripts stay empty.
        assert_eq!(
            read(&mut keys, attackers, "teamProductionCondition").unwrap(),
            b""
        );
        // Staging-only default team for the qualified player name.
        let default = &sides.teams[1];
        assert_eq!(
            read(&mut keys, default, "teamName").unwrap(),
            b"teamplayer02"
        );
        assert_eq!(read(&mut keys, default, "teamOwner").unwrap(), b"player0");
        assert_eq!(
            default.get(keys.name_to_key(b"teamIsSingleton")),
            Some(&DictValue::Bool(true))
        );

        // Stage the saved skirmish sides so `new_game` runs the branch at
        // its retail point even though this test applied it directly.
        crate::player::stage_skirmish_sides(
            skirmish_sides.to_vec(),
            skirmish_teams.to_vec(),
            vec![slot.clone()],
        );
        let mut ctx = new_context(&mut data, &mut keys, &[], false);
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
        assert_eq!(players.player_count, 3);
        let player = &players.players[1];
        assert_eq!(player.name, b"player02");
        assert_eq!(player.name_key, keys.name_to_key(b"player0"));
        assert_eq!(player.player_type, PlayerType::Computer);
        assert_eq!(player.ai.as_ref().map(|ai| ai.kind), Some(AiKind::Skirmish));
        assert_eq!(player.mp_start_index, 2);
        let team = player.default_team.unwrap();
        let prototype = &teams.prototypes[teams.teams[team].prototype];
        assert_eq!(prototype.name, b"teamplayer02");
        assert_eq!(prototype.owner, 1);
        assert!(prototype.is_singleton);
        assert!(teams.teams[team].active);
        // The copied team's unqualified owner finds this player, not the
        // neutral player.
        let attackers = teams
            .prototypes
            .iter()
            .position(|prototype| prototype.name == b"Attackers2")
            .unwrap();
        assert_eq!(teams.prototypes[attackers].owner, 1);
        assert!(!players.players[0].team_prototypes.contains(&attackers));
        assert!(players.players[1].team_prototypes.contains(&attackers));
    }

    #[test]
    fn the_first_human_slot_consumes_the_civilian_skirmish_scripts() {
        let mut data = GameData::default();
        data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let slot = |keys: &mut NameKeyGenerator, name: &str| {
            dict(
                keys,
                &[
                    ("playerName", text(name)),
                    ("playerFaction", text("FactionAmerica")),
                    ("playerIsHuman", DictValue::Bool(true)),
                    ("playerIsSkirmish", DictValue::Bool(true)),
                ],
            )
        };
        let first = slot(&mut keys, "player0");
        let second = slot(&mut keys, "player1");
        let mut civilian = skirmish_side(&mut keys, "civilian0", "FactionCivilian");
        civilian.scripts = Some(script_list("CivilianBuild"));
        let mut skirmish_sides = [civilian];
        let mut sides = SidesList {
            sides: vec![side(first.clone()), side(second.clone())],
            ..SidesList::default()
        };
        let force_skirmish_ai;
        {
            let mut ctx = new_context(&mut data, &mut keys, &[], false);
            add_skirmish_player_side(&mut sides, &mut skirmish_sides, &[], &first, 3, &mut ctx)
                .unwrap();
            add_skirmish_player_side(&mut sides, &mut skirmish_sides, &[], &second, 4, &mut ctx)
                .unwrap();
            force_skirmish_ai = ctx.force_skirmish_ai;
        }

        assert_eq!(sides.sides.len(), 2);
        let made = &sides.sides[0];
        assert_eq!(
            read(&mut keys, &made.dict, "playerName").unwrap(),
            b"player0"
        );
        assert_eq!(
            made.dict.get(keys.name_to_key(b"playerIsHuman")),
            Some(&DictValue::Bool(true))
        );
        assert_eq!(
            made.scripts.as_ref().unwrap().scripts[0].name,
            b"CivilianBuild3"
        );
        // The original deletes the Civilian list after the first transfer,
        // so the second human gets none.
        assert_eq!(skirmish_sides[0].scripts, None);
        assert_eq!(sides.sides[1].scripts, None);
        assert_eq!(
            read(&mut keys, &sides.sides[1].dict, "playerName").unwrap(),
            b"player1"
        );
        assert!(!force_skirmish_ai);
    }

    #[test]
    fn a_slot_without_a_skirmish_side_is_forced_human() {
        let mut data = GameData::default();
        data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let slot = dict(
            &mut keys,
            &[
                ("playerName", text("player0")),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(false)),
                ("playerIsSkirmish", DictValue::Bool(true)),
            ],
        );
        let mut sides = SidesList {
            sides: vec![side(slot.clone())],
            ..SidesList::default()
        };
        let force_skirmish_ai;
        {
            let mut ctx = new_context(&mut data, &mut keys, &[], false);
            add_skirmish_player_side(&mut sides, &mut [], &[], &slot, 0, &mut ctx).unwrap();
            force_skirmish_ai = ctx.force_skirmish_ai;
        }

        assert_eq!(sides.sides.len(), 1);
        assert_eq!(
            sides.sides[0].dict.get(keys.name_to_key(b"playerIsHuman")),
            Some(&DictValue::Bool(true))
        );
        assert_eq!(sides.sides[0].scripts, None);
        assert!(!force_skirmish_ai);
    }

    #[test]
    fn prepare_skirmish_game_sides_saves_the_map_before_adding_the_slots() {
        let mut data = GameData::default();
        data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let templates = ScriptTemplateKeys::new(&mut keys);
        let mut map_player = side(dict(
            &mut keys,
            &[
                ("playerName", text("Player_1")),
                ("playerFaction", text("FactionAmerica")),
            ],
        ));
        map_player.scripts = Some(script_list("MapBuild"));
        let mut civilian = skirmish_side(&mut keys, "Civilian", "FactionCivilian");
        civilian.scripts = Some(script_list("CivilianBuild"));
        let mut sides = SidesList {
            sides: vec![
                side(dict(&mut keys, &[("playerName", text(""))])),
                map_player,
                civilian,
            ],
            teams: vec![dict(
                &mut keys,
                &[
                    ("teamName", text("MapTeam")),
                    ("teamOwner", text("Player_1")),
                ],
            )],
        };
        let computer = dict(
            &mut keys,
            &[
                ("playerName", text("player0")),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(false)),
                ("playerIsSkirmish", DictValue::Bool(true)),
                ("multiplayerStartIndex", DictValue::Int(0)),
            ],
        );
        let human = dict(
            &mut keys,
            &[
                ("playerName", text("player1")),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(true)),
                ("playerIsSkirmish", DictValue::Bool(true)),
                ("multiplayerStartIndex", DictValue::Int(1)),
            ],
        );
        let slots = [computer, human];
        let force_skirmish_ai;
        {
            let mut ctx = new_context(&mut data, &mut keys, &[], false);
            prepare_skirmish_game_sides(&mut sides, &slots, None, &templates, &mut ctx).unwrap();
            force_skirmish_ai = ctx.force_skirmish_ai;
        }
        assert!(!force_skirmish_ai);

        let names: Vec<_> = sides
            .sides
            .iter()
            .map(|side| read(&mut keys, &side.dict, "playerName").unwrap())
            .collect();
        assert_eq!(
            names,
            [
                b"Civilian".to_vec(),
                b"player0".to_vec(),
                b"player1".to_vec()
            ]
        );

        // Retail validates after the slot loop and before `newGame`.
        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut ctx = new_context(&mut data, &mut keys, &[], force_skirmish_ai);
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
        let computer = &sides.sides[1];
        assert_eq!(
            computer.scripts.as_ref().unwrap().scripts[0].name,
            b"MapBuild0"
        );
        let human = &sides.sides[2];
        assert_eq!(
            human.scripts.as_ref().unwrap().scripts[0].name,
            b"CivilianBuild1"
        );
        let team_names: Vec<_> = sides
            .teams
            .iter()
            .map(|team| read(&mut keys, team, "teamName").unwrap())
            .collect();
        assert_eq!(
            team_names,
            [
                b"teamplayer1".to_vec(),
                b"team".to_vec(),
                b"teamCivilian".to_vec(),
                b"MapTeam0".to_vec(),
                b"teamPlayer_10".to_vec()
            ]
        );
        assert_eq!(
            read(&mut keys, &sides.teams[3], "teamOwner").unwrap(),
            b"player0"
        );
        // The map's civilian side has no skirmish mark, so it stays a
        // campaign computer even though the occupied slot is skirmish.
        assert_eq!(players.players[1].name, b"Civilian");
        assert_eq!(
            players.players[1].ai.as_ref().map(|ai| ai.kind),
            Some(AiKind::Campaign)
        );
        assert_eq!(players.players[2].name, b"Player_10");
        assert_eq!(
            players.players[2].ai.as_ref().map(|ai| ai.kind),
            Some(AiKind::Skirmish)
        );
        assert_eq!(players.players[3].player_type, PlayerType::Human);
    }

    #[test]
    fn prepare_skirmish_game_sides_merges_the_standard_scripts() {
        let mut data = GameData::default();
        data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let templates = ScriptTemplateKeys::new(&mut keys);
        let mut sides = SidesList {
            sides: vec![
                side(dict(&mut keys, &[("playerName", text(""))])),
                side(dict(
                    &mut keys,
                    &[
                        ("playerName", text("player0")),
                        ("playerFaction", text("FactionAmerica")),
                    ],
                )),
                side(dict(
                    &mut keys,
                    &[
                        ("playerName", text("player1")),
                        ("playerFaction", text("FactionAmerica")),
                    ],
                )),
                skirmish_side(&mut keys, "Civilian", "FactionCivilian"),
            ],
            teams: vec![dict(
                &mut keys,
                &[
                    ("teamName", text("MapTeam")),
                    ("teamOwner", text("player0")),
                ],
            )],
        };
        let standard = standard_scripts(
            &["Build0", "Build1"],
            &["player0", "player1"],
            &[("StdTeam", "player0")],
        );
        let computer = dict(
            &mut keys,
            &[
                ("playerName", text("player0")),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(false)),
                ("playerIsSkirmish", DictValue::Bool(true)),
                ("multiplayerStartIndex", DictValue::Int(0)),
            ],
        );
        let human = dict(
            &mut keys,
            &[
                ("playerName", text("player1")),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(true)),
                ("playerIsSkirmish", DictValue::Bool(true)),
                ("multiplayerStartIndex", DictValue::Int(1)),
            ],
        );
        let slots = [computer, human];
        {
            let mut ctx = new_context(&mut data, &mut keys, &[], false);
            prepare_skirmish_game_sides(&mut sides, &slots, Some(&standard), &templates, &mut ctx)
                .unwrap();
        }

        let names: Vec<_> = sides
            .sides
            .iter()
            .map(|side| read(&mut keys, &side.dict, "playerName").unwrap())
            .collect();
        assert_eq!(
            names,
            [
                b"Civilian".to_vec(),
                b"player0".to_vec(),
                b"player1".to_vec()
            ]
        );
        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut ctx = new_context(&mut data, &mut keys, &[], false);
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
        assert_eq!(
            sides.sides[1].scripts.as_ref().unwrap().scripts[0].name,
            b"Build00"
        );
        assert_eq!(sides.sides[2].scripts, None);
        let team_names: Vec<_> = sides
            .teams
            .iter()
            .map(|team| read(&mut keys, team, "teamName").unwrap())
            .collect();
        assert_eq!(
            team_names,
            [
                b"teamplayer1".to_vec(),
                b"team".to_vec(),
                b"teamCivilian".to_vec(),
                b"StdTeam0".to_vec(),
                b"teamplayer00".to_vec()
            ]
        );
    }

    #[test]
    fn a_malformed_standard_script_leaves_the_skirmish_teams_cleared() {
        let mut data = GameData::default();
        data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let templates = ScriptTemplateKeys::new(&mut keys);
        let mut sides = SidesList {
            sides: vec![
                side(dict(&mut keys, &[("playerName", text(""))])),
                side(dict(
                    &mut keys,
                    &[
                        ("playerName", text("player0")),
                        ("playerFaction", text("FactionAmerica")),
                    ],
                )),
                skirmish_side(&mut keys, "Civilian", "FactionCivilian"),
            ],
            teams: vec![dict(
                &mut keys,
                &[
                    ("teamName", text("MapTeam")),
                    ("teamOwner", text("player0")),
                ],
            )],
        };
        let slot = dict(
            &mut keys,
            &[
                ("playerName", text("player0")),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(false)),
                ("playerIsSkirmish", DictValue::Bool(true)),
                ("multiplayerStartIndex", DictValue::Int(0)),
            ],
        );
        let mut ctx = new_context(&mut data, &mut keys, &[], false);
        prepare_skirmish_game_sides(
            &mut sides,
            &[slot],
            Some(b"not a chunk file"),
            &templates,
            &mut ctx,
        )
        .unwrap();
        let names: Vec<_> = sides
            .teams
            .iter()
            .map(|team| read(&mut keys, team, "teamName").unwrap())
            .collect();
        // The map's team was cleared before the read, leaving the slot's
        // default team until `newGame` runs `initFromDict`.
        assert_eq!(names, [b"teamplayer0".to_vec()]);

        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut ctx = new_context(&mut data, &mut keys, &[], false);
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
        let names: Vec<_> = sides
            .teams
            .iter()
            .map(|team| read(&mut keys, team, "teamName").unwrap())
            .collect();
        assert_eq!(
            names,
            [
                b"team".to_vec(),
                b"teamCivilian".to_vec(),
                b"teamplayer00".to_vec()
            ]
        );
    }
}
