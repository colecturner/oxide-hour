// Based on EA's SidesList.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SidesList`: a map's players with their build lists and scripts, and
//! its teams, read from the `SidesList` chunk and then validated.
use crate::script::{parse_scripts_chunk, ScriptList, ScriptUserData, MAX_PLAYER_COUNT};
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::chunk::{ChunkInfo, ChunkInput};
use std::io;

/// `K_SIDES_DATA_VERSION_2`: adds the teams.
pub const K_SIDES_DATA_VERSION_2: u16 = 2;
/// `K_SIDES_DATA_VERSION_3`: adds each build list entry's script, health
/// and flags.
pub const K_SIDES_DATA_VERSION_3: u16 = 3;

/// `BuildListInfo`, as read.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildListInfo {
    pub building_name: Vec<u8>,
    pub template_name: Vec<u8>,
    /// The height is forced to 0.
    pub location: [f32; 3],
    pub angle: f32,
    pub is_initially_built: bool,
    pub num_rebuilds: i32,
    pub script: Vec<u8>,
    pub health: i32,
    pub whiner: bool,
    pub unsellable: bool,
    pub repairable: bool,
    /// `m_automaticallyBuild`: whether the AI may build this entry without a
    /// script enabling it. Runtime AI state, not saved in the map chunk.
    pub automatically_build: bool,
    /// `m_objectID`: the object made for it, in play.
    pub object_id: u32,
    /// `m_objectTimestamp`, in play.
    pub object_timestamp: u32,
    /// `m_isSupplyBuilding`, in play.
    pub is_supply_building: bool,
    /// `m_desiredGatherers`, in play.
    pub desired_gatherers: i32,
    /// `m_currentGatherers`, in play.
    pub current_gatherers: i32,
    /// `m_underConstruction`, in play.
    pub under_construction: bool,
    /// `m_priorityBuild`: whether a script put this entry at the head of the
    /// build list. Runtime AI state, not saved in the map chunk.
    pub priority_build: bool,
}

impl Default for BuildListInfo {
    fn default() -> Self {
        Self {
            building_name: Vec::new(),
            template_name: Vec::new(),
            location: [0.0; 3],
            angle: 0.0,
            is_initially_built: false,
            num_rebuilds: 0,
            script: Vec::new(),
            health: 100,
            whiner: true,
            unsellable: false,
            repairable: true,
            automatically_build: true,
            object_id: 0,
            object_timestamp: 0,
            is_supply_building: false,
            desired_gatherers: 0,
            current_gatherers: 0,
            under_construction: false,
            priority_build: false,
        }
    }
}

impl BuildListInfo {
    /// `markPriorityBuild`: the entry is built before automatic entries and
    /// regardless of its rebuild count.
    pub fn mark_priority_build(&mut self) {
        self.priority_build = true;
    }

    /// `isPriorityBuild`.
    pub fn is_priority_build(&self) -> bool {
        self.priority_build
    }
}

/// `SidesInfo`: one player.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SidesInfo {
    pub dict: Dict,
    pub build_list: Vec<BuildListInfo>,
    pub scripts: Option<ScriptList>,
}

/// `SidesList`: the players and teams (`TeamsInfoRec`), each team a
/// dictionary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SidesList {
    pub sides: Vec<SidesInfo>,
    pub teams: Vec<Dict>,
}

/// What `SidesList::prepareForMP_or_Skirmish` saves before clearing the
/// map's players: `m_skirmishSides`, `m_skirmishTeamrec`, and whether the
/// standard skirmish scripts are needed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SkirmishSides {
    /// Every side as it was, in order, before the non-civilian sides were
    /// removed.
    pub sides: Vec<SidesInfo>,
    /// Every team as it was, in order.
    pub teams: Vec<Dict>,
    /// Whether no saved non-civilian side has a script or a script group.
    pub needs_standard_scripts: bool,
}

fn ascii(dict: &Dict, key: u32) -> Vec<u8> {
    match dict.get(key) {
        Some(DictValue::AsciiString(value)) => value.clone(),
        _ => Vec::new(),
    }
}

/// `SidesList::ParseSidesDataChunk`: replaces the sides and teams. Sides
/// past [`MAX_PLAYER_COUNT`] end the side loop, leaving their data to be
/// read as what follows. Then the `PlayerScriptsList` chunk is parsed
/// (a failure throws) and its lists go to the sides by index, extra lists
/// being dropped, before [`SidesList::validate_sides`].
pub fn parse_sides_list<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<SidesList> {
    let mut list = SidesList::default();
    let count = file.read_int()?;
    for i in 0..count.max(0) {
        if i as usize >= MAX_PLAYER_COUNT {
            break;
        }
        let dict = file.read_dict(user.script_parts().1)?;
        let mut build_list = Vec::new();
        for _ in 0..file.read_int()?.max(0) {
            let mut entry = BuildListInfo {
                building_name: file.read_ascii_string()?,
                template_name: file.read_ascii_string()?,
                ..BuildListInfo::default()
            };
            for value in &mut entry.location {
                *value = file.read_real()?;
            }
            entry.location[2] = 0.0;
            entry.angle = file.read_real()?;
            entry.is_initially_built = file.read_byte()? != 0;
            entry.num_rebuilds = file.read_int()?;
            if info.version >= K_SIDES_DATA_VERSION_3 {
                entry.script = file.read_ascii_string()?;
                entry.health = file.read_int()?;
                entry.whiner = file.read_byte()? != 0;
                entry.unsellable = file.read_byte()? != 0;
                entry.repairable = file.read_byte()? != 0;
            }
            // `addToBuildList(entry, j)` appends.
            build_list.push(entry);
        }
        list.sides.push(SidesInfo {
            dict,
            build_list,
            scripts: None,
        });
    }
    if info.version >= K_SIDES_DATA_VERSION_2 {
        for _ in 0..file.read_int()?.max(0) {
            list.teams.push(file.read_dict(user.script_parts().1)?);
        }
    }
    file.register_parser(b"PlayerScriptsList", &info.label, parse_scripts_chunk::<U>);
    if !file.parse(user)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "SidesList scripts failed to parse",
        ));
    }
    let lists = std::mem::take(&mut user.script_parts().0.lists);
    for (side, scripts) in list.sides.iter_mut().zip(lists) {
        side.scripts = Some(scripts);
    }
    list.validate_sides(user.script_parts().1)?;
    Ok(list)
}

impl SidesList {
    /// `findSideInfo`: the first side with the player name.
    fn find_side(&self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<usize> {
        self.sides
            .iter()
            .position(|side| ascii(&side.dict, name_keys.name_to_key(b"playerName")) == name)
    }

    /// `addSide`: ignored once there are [`MAX_PLAYER_COUNT`] sides.
    fn add_side(&mut self, dict: Dict) {
        if self.sides.len() < MAX_PLAYER_COUNT {
            self.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
    }

    /// `addPlayerByTemplate` for the empty template: the neutral player and
    /// its team.
    fn add_neutral_player(&mut self, name_keys: &mut NameKeyGenerator) {
        let mut dict = Dict::default();
        let mut set =
            |dict: &mut Dict, name: &[u8], value| dict.set(name_keys.name_to_key(name), value);
        set(&mut dict, b"playerName", DictValue::AsciiString(Vec::new()));
        set(&mut dict, b"playerIsHuman", DictValue::Bool(false));
        let display = "Neutral".encode_utf16().collect();
        set(
            &mut dict,
            b"playerDisplayName",
            DictValue::UnicodeString(display),
        );
        set(
            &mut dict,
            b"playerFaction",
            DictValue::AsciiString(Vec::new()),
        );
        set(
            &mut dict,
            b"playerAllies",
            DictValue::AsciiString(Vec::new()),
        );
        set(
            &mut dict,
            b"playerEnemies",
            DictValue::AsciiString(Vec::new()),
        );
        self.add_side(dict);
        self.teams
            .push(default_team(b"team".to_vec(), Vec::new(), name_keys));
    }

    /// `validateAllyEnemyList`: drops the player itself and names that are
    /// not players from a space-separated list.
    fn validate_ally_enemy_list(
        &self,
        name: &[u8],
        allies: &mut Vec<u8>,
        name_keys: &mut NameKeyGenerator,
    ) -> bool {
        let mut modified = false;
        let mut kept: Vec<&[u8]> = Vec::new();
        for token in allies
            .split(|b| b" \n\r\t".contains(b))
            .filter(|t| !t.is_empty())
        {
            if token == name || self.find_side(token, name_keys).is_none() {
                modified = true;
                continue;
            }
            kept.push(token);
        }
        *allies = kept.join(&b' ');
        modified
    }

    /// `validateSides`: adds a neutral player if there is none, gives each
    /// player a singleton default team `team<name>` it owns, cleans the
    /// ally and enemy lists, removes teams named like players and makes
    /// teams with a missing or self owner neutral. Returns whether anything
    /// changed. Name keys are made in the order the original first uses
    /// them.
    pub fn validate_sides(&mut self, name_keys: &mut NameKeyGenerator) -> io::Result<bool> {
        let mut modified = false;
        let has_neutral = (0..self.sides.len())
            .any(|i| ascii(&self.sides[i].dict, name_keys.name_to_key(b"playerName")).is_empty());
        if !has_neutral {
            self.add_neutral_player(name_keys);
            modified = true;
        }
        for i in 0..self.sides.len() {
            let player_name = name_keys.name_to_key(b"playerName");
            let name = ascii(&self.sides[i].dict, player_name);
            let team_name = [&b"team"[..], &name].concat();
            let found = self
                .teams
                .iter()
                .position(|team| ascii(team, name_keys.name_to_key(b"teamName")) == team_name);
            if let Some(t) = found {
                let owner = name_keys.name_to_key(b"teamOwner");
                if ascii(&self.teams[t], owner) != name {
                    self.teams[t].set(owner, DictValue::AsciiString(name.clone()));
                    modified = true;
                }
                let singleton = name_keys.name_to_key(b"teamIsSingleton");
                if self.teams[t].get(singleton) != Some(&DictValue::Bool(true)) {
                    self.teams[t].set(singleton, DictValue::Bool(true));
                    modified = true;
                }
            } else {
                self.teams
                    .push(default_team(team_name, name.clone(), name_keys));
                modified = true;
            }
            for list in [&b"playerAllies"[..], b"playerEnemies"] {
                let key = name_keys.name_to_key(list);
                let mut names = ascii(&self.sides[i].dict, key);
                if self.validate_ally_enemy_list(&name, &mut names, name_keys) {
                    self.sides[i].dict.set(key, DictValue::AsciiString(names));
                    modified = true;
                }
            }
        }
        'validate_team_names: loop {
            for i in 0..self.teams.len() {
                let team_name = ascii(&self.teams[i], name_keys.name_to_key(b"teamName"));
                if self.find_side(&team_name, name_keys).is_some() {
                    // `removeTeam` keeps the last team, and the original
                    // would retry forever. The longest player name's
                    // default team is no player's name, so this cannot
                    // happen.
                    if self.teams.len() <= 1 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "the only team is named like a player",
                        ));
                    }
                    self.teams.remove(i);
                    modified = true;
                    continue 'validate_team_names;
                }
            }
            break;
        }
        for i in 0..self.teams.len() {
            let team_name = ascii(&self.teams[i], name_keys.name_to_key(b"teamName"));
            let owner = name_keys.name_to_key(b"teamOwner");
            let team_owner = ascii(&self.teams[i], owner);
            if self.find_side(&team_owner, name_keys).is_none() || team_owner == team_name {
                self.teams[i].set(owner, DictValue::AsciiString(Vec::new()));
                modified = true;
            }
        }
        Ok(modified)
    }

    /// `prepareForMP_or_Skirmish`: saves the current sides and teams, clears
    /// the teams, then removes each non-civilian side from `self.sides` while
    /// more than one remains. `FactionCivilian` sides are kept. The saved
    /// sides are every side in its original order, including the ones removed
    /// here. The standard skirmish scripts are needed when no saved
    /// non-civilian side has a script or a script group; loading them is left
    /// to the caller.
    ///
    /// The original looks the faction up with `TheKey_playerFaction`; name
    /// keys belong to the map's generator here, so the caller passes the
    /// generator that read the map.
    pub fn prepare_for_mp_or_skirmish(
        &mut self,
        name_keys: &mut NameKeyGenerator,
    ) -> SkirmishSides {
        let faction = name_keys.name_to_key(b"playerFaction");
        let mut saved = SkirmishSides {
            sides: Vec::new(),
            teams: self.teams.clone(),
            needs_standard_scripts: false,
        };
        self.teams.clear();
        let mut i = 0;
        while i < self.sides.len() {
            // `m_skirmishSides[m_numSkirmishSides] = m_sides[i]`.
            saved.sides.push(self.sides[i].clone());
            if ascii(&self.sides[i].dict, faction).as_slice() == &b"FactionCivilian"[..] {
                // Don't remove FactionCivilian.
                i += 1;
                continue;
            }
            if self.sides.len() == 1 {
                // Can't remove the last side.
                break;
            }
            // `removeSide(i); i--;`: the side moved into this index is the
            // next one copied.
            self.sides.remove(i);
        }
        saved.needs_standard_scripts = !saved.sides.iter().any(|side| {
            ascii(&side.dict, faction).as_slice() != &b"FactionCivilian"[..]
                && side
                    .scripts
                    .as_ref()
                    .is_some_and(|list| !list.scripts.is_empty() || !list.groups.is_empty())
        });
        saved
    }
}

/// A player's default team: a singleton it owns.
fn default_team(name: Vec<u8>, owner: Vec<u8>, name_keys: &mut NameKeyGenerator) -> Dict {
    let mut team = Dict::default();
    team.set(
        name_keys.name_to_key(b"teamName"),
        DictValue::AsciiString(name),
    );
    team.set(
        name_keys.name_to_key(b"teamOwner"),
        DictValue::AsciiString(owner),
    );
    team.set(
        name_keys.name_to_key(b"teamIsSingleton"),
        DictValue::Bool(true),
    );
    team
}
