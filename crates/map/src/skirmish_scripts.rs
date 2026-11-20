// Based on EA's SidesList.cpp and Scripts.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The standard skirmish scripts, `Data\Scripts\SkirmishScripts.scb`:
//! player names, teams and one script list per player.
use crate::script::{
    parse_scripts_chunk, ScriptList, ScriptReadInfo, ScriptTemplateKeys, ScriptUserData,
    MAX_PLAYER_COUNT,
};
use crate::sides::SidesInfo;
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::chunk::{ChunkInfo, ChunkInput};
use oxide_hour_formats::compression::read_chunk_file;
use std::io;

/// `K_PLAYERS_NAMES_FOR_SCRIPTS_VERSION_2`: from version 2, each player name
/// is followed by a side dictionary.
const K_PLAYERS_NAMES_FOR_SCRIPTS_VERSION_2: u16 = 2;

/// What `SidesList::prepareForMP_or_Skirmish` reads from the standard
/// skirmish scripts: the player names, the teams owned by those players,
/// and the script lists in chunk order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkirmishScripts {
    /// `static_readPlayerNames`, in file order, up to
    /// [`MAX_PLAYER_COUNT`].
    pub player_names: Vec<Vec<u8>>,
    /// `m_skirmishTeamrec`: only teams whose owner is a known player.
    pub teams: Vec<Dict>,
    /// `ScriptList::getReadScripts`, in file order.
    pub script_lists: Vec<ScriptList>,
    /// `TheKey_playerName`, keyed while parsing. Its name key belongs to
    /// the caller's generator, which [`merge_skirmish_scripts`] does not
    /// receive.
    player_name_key: NameKey,
}

/// The parser's user data: the reader state of the shared script parser,
/// the names and teams read so far and the sides the teams must belong to.
struct SkirmishReader<'a> {
    known_players: &'a [Vec<u8>],
    name_keys: &'a mut NameKeyGenerator,
    templates: &'a ScriptTemplateKeys,
    read: ScriptReadInfo,
    player_names: Vec<Vec<u8>>,
    teams: Vec<Dict>,
}

impl ScriptUserData for SkirmishReader<'_> {
    fn script_parts(
        &mut self,
    ) -> (
        &mut ScriptReadInfo,
        &mut NameKeyGenerator,
        &ScriptTemplateKeys,
    ) {
        (&mut self.read, self.name_keys, self.templates)
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn ascii(dict: &Dict, key: NameKey) -> Vec<u8> {
    match dict.get(key) {
        Some(DictValue::AsciiString(value)) => value.clone(),
        _ => Vec::new(),
    }
}

/// `ParsePlayersDataChunk`: a version 2 or later chunk starts with
/// `readDicts`, then the names, each followed by one discarded dictionary
/// when `readDicts` is nonzero. Names past [`MAX_PLAYER_COUNT`] are left in
/// the chunk, which the parser then skips. A later chunk overwrites the
/// names from index zero, as the original's static array does.
fn parse_players_chunk<'a>(
    file: &mut ChunkInput<'_, SkirmishReader<'a>>,
    info: &ChunkInfo,
    reader: &mut SkirmishReader<'a>,
) -> io::Result<bool> {
    let read_dicts = if info.version >= K_PLAYERS_NAMES_FOR_SCRIPTS_VERSION_2 {
        file.read_int()?
    } else {
        0
    };
    let num_names = file.read_int()?;
    for i in 0..num_names {
        if i as usize >= MAX_PLAYER_COUNT {
            break;
        }
        let name = file.read_ascii_string()?;
        if read_dicts != 0 {
            file.read_dict(reader.name_keys)?;
        }
        let i = i as usize;
        if i > reader.player_names.len() {
            reader.player_names.resize(i, Vec::new());
        }
        if i == reader.player_names.len() {
            reader.player_names.push(name);
        } else {
            reader.player_names[i] = name;
        }
    }
    Ok(true)
}

/// `ParseTeamsDataChunk`: teams until the chunk ends, keeping only those
/// whose `teamOwner` is one of the saved skirmish sides.
fn parse_teams_chunk<'a>(
    file: &mut ChunkInput<'_, SkirmishReader<'a>>,
    _: &ChunkInfo,
    reader: &mut SkirmishReader<'a>,
) -> io::Result<bool> {
    while !file.at_end_of_chunk() {
        let team = file.read_dict(reader.name_keys)?;
        // The original reads `teamName` first, then `teamOwner`; the name
        // is not otherwise used.
        let _team_name = ascii(&team, reader.name_keys.name_to_key(b"teamName"));
        let owner = ascii(&team, reader.name_keys.name_to_key(b"teamOwner"));
        if reader.known_players.contains(&owner) {
            reader.teams.push(team);
        }
    }
    Ok(true)
}

fn parse_script_lists_chunk<'a>(
    file: &mut ChunkInput<'_, SkirmishReader<'a>>,
    info: &ChunkInfo,
    reader: &mut SkirmishReader<'a>,
) -> io::Result<bool> {
    parse_scripts_chunk(file, info, reader)
}

/// `SidesList::prepareForMP_or_Skirmish`'s `CachedFileInputStream` path:
/// decompress the file if needed, then read `PlayerScriptsList`,
/// `ScriptsPlayers` and `ScriptTeams`. The maps' sides are not touched.
pub fn parse_skirmish_scripts(
    data: &[u8],
    known_players: &[Vec<u8>],
    name_keys: &mut NameKeyGenerator,
    templates: &ScriptTemplateKeys,
) -> io::Result<SkirmishScripts> {
    // `CachedFileInputStream::open` decompresses before the chunk reader.
    let data = read_chunk_file(data.to_vec())?;
    let mut file = ChunkInput::new(&data)?;
    file.register_parser(b"PlayerScriptsList", b"", parse_script_lists_chunk);
    file.register_parser(b"ScriptsPlayers", b"", parse_players_chunk);
    file.register_parser(b"ScriptTeams", b"", parse_teams_chunk);
    let mut reader = SkirmishReader {
        known_players,
        name_keys,
        templates,
        read: ScriptReadInfo::default(),
        player_names: Vec::new(),
        teams: Vec::new(),
    };
    if !file.parse(&mut reader)? {
        return Err(invalid("the skirmish scripts failed to parse"));
    }
    let SkirmishReader {
        read,
        player_names,
        teams,
        ..
    } = reader;
    let script_lists = read.lists;
    // `TheKey_playerName` is looked up after the file is read, as the
    // original does when matching the lists to the saved sides.
    let player_name_key = name_keys.name_to_key(b"playerName");
    Ok(SkirmishScripts {
        player_names,
        teams,
        script_lists,
        player_name_key,
    })
}

/// The assignment half of `SidesList::prepareForMP_or_Skirmish`: replace
/// the saved skirmish teams with the parsed ones, then give each side the
/// parsed script list whose player name matches. Lists with no matching
/// side are dropped.
pub fn merge_skirmish_scripts(
    sides: &mut [SidesInfo],
    teams: &mut Vec<Dict>,
    parsed: &SkirmishScripts,
) {
    *teams = parsed.teams.clone();
    for (i, script_list) in parsed.script_lists.iter().enumerate() {
        // `static_readPlayerNames` has `MAX_PLAYER_COUNT` entries, cleared
        // by the previous load, so a list past the names read matches the
        // empty name.
        let name = parsed.player_names.get(i).cloned().unwrap_or_default();
        let side = sides
            .iter_mut()
            .find(|side| ascii(&side.dict, parsed.player_name_key) == name);
        if let Some(side) = side {
            side.scripts = Some(script_list.clone());
        }
    }
}
