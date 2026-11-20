// Based on EA's GameNetwork/GameInfo.cpp, LANGameInfo.cpp, LANGameInfo.h and
// LANPlayer.h (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN game setup state: `GameInfoToAsciiString`, the `GameInfo`
//! slot/game state machine and the LAN-only additions of `LANGameInfo`,
//! `LANGameSlot` and `LANPlayer`.
//!
//! The replay-relevant `GameInfo`/`GameSlot` members and the string parser
//! live in [`oxide_hour_formats::game_info`]. [`LanGameInfo`] wraps that
//! `GameInfo` and adds the members the formats crate leaves out (`m_inGame`,
//! `m_inProgress`, `m_gameID`, `m_localIP`) and the LAN-only state.
//!
//! Retail reads `TheMapCache`, `TheGlobalData` and `TheGameText` here; this
//! module takes them as an optional [`MapCache`] and a [`GameInfoConfig`].

use oxide_hour_formats::game_info::{
    parse_ascii_string_to_game_info_with_labels, GameInfo, GameInfoLimits, GameInfoPaths, GameSlot,
    SlotLabels, SlotState, MAX_SLOTS, PLAYERTEMPLATE_OBSERVER, PLAYERTEMPLATE_RANDOM,
};

use super::message::LAN_MAX_OPTIONS_LENGTH;
/// Every LAN slot's game port: LAN players have distinct IPs, so they share
/// it (`LANAPI::RequestGameCreate`).
pub use crate::transport::NETWORK_BASE_PORT_NUMBER;

/// The parts of a `MapMetaData` that the LAN code reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapMetaData {
    /// `m_CRC`.
    pub crc: u32,
    /// `m_filesize`.
    pub file_size: u32,
    /// `m_numPlayers`.
    pub num_players: i32,
    /// `m_isOfficial`.
    pub is_official: bool,
    /// The mask `GameInfo::setMap` builds by probing the map's companion
    /// files: 1 map, 2 tga preview, 4 map.ini, 8 str, 16 solo ini, 32 asset
    /// usage, 64 readme.
    pub contents_mask: i32,
}

/// `TheMapCache`. Retail's `MapCache::findMap` lowercases the name before
/// the lookup; implementors must do the same.
pub trait MapCache {
    fn find_map(&self, map: &[u8]) -> Option<MapMetaData>;
}

/// The global stores retail's `GameInfo` code reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfoConfig {
    /// `TheMultiplayerSettings->getNumColors()` and the player template
    /// count.
    pub limits: GameInfoLimits,
    /// The map directories `realMapPathToPortableMapPath` and the parser use.
    pub paths: GameInfoPaths,
    /// `TheGameText` labels `GameSlot::setState` stores as slot names.
    pub labels: SlotLabels,
    /// `TheGlobalData->m_defaultStartingCash`, which `GameInfo::reset`
    /// copies. The stock `GameData.ini` value is 10000.
    pub default_starting_cash: u32,
}

impl Default for GameInfoConfig {
    fn default() -> Self {
        Self {
            limits: GameInfoLimits::default(),
            paths: GameInfoPaths::default(),
            labels: SlotLabels::default(),
            default_starting_cash: 10000,
        }
    }
}

/// `UnicodeString::compareNoCase` (`_wcsicmp` in the C locale, which folds
/// only `A`-`Z`).
pub fn compare_no_case(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    fn fold(unit: u16) -> u16 {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
            unit + 32
        } else {
            unit
        }
    }
    a.iter().map(|u| fold(*u)).cmp(b.iter().map(|u| fold(*u)))
}

fn starts_with_no_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

/// `GameState::getMapLeafName`.
fn map_leaf_name(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&byte| byte == b'\\') {
        Some(last) => &path[last + 1..],
        None => path,
    }
}

/// `getMapLeafAndDirName` (`GameState.cpp:822-850`).
fn map_leaf_and_dir_name(path: &[u8]) -> &[u8] {
    let Some(last) = path.iter().rposition(|&byte| byte == b'\\') else {
        return path;
    };
    match path[..last].iter().rposition(|&byte| byte == b'\\') {
        Some(second_last) => &path[second_last + 1..],
        None => path,
    }
}

/// `GameState::realMapPathToPortableMapPath` (`GameState.cpp:871-899`).
pub fn real_map_path_to_portable_map_path(path: &[u8], paths: &GameInfoPaths) -> Vec<u8> {
    let mut prefix = Vec::new();
    if starts_with_no_case(path, &paths.save_dir) {
        prefix.extend_from_slice(b"Save\\");
        prefix.extend_from_slice(map_leaf_name(path));
    } else if starts_with_no_case(path, &paths.map_dir) {
        prefix.extend_from_slice(b"Maps\\");
        prefix.extend_from_slice(map_leaf_and_dir_name(path));
    } else if starts_with_no_case(path, &paths.user_map_dir) {
        prefix.extend_from_slice(b"UserData\\Maps\\");
        prefix.extend_from_slice(map_leaf_and_dir_name(path));
    } else {
        // Retail DEBUG_CRASHes and keeps the path.
        prefix.extend_from_slice(path);
    }
    prefix.make_ascii_lowercase();
    prefix
}

/// `AsciiString::nextToken`: skip separators, take the token, leave the
/// remainder starting at the separator that ended it. An exhausted string
/// is cleared.
fn next_token<'a>(rest: &mut &'a [u8], separators: &[u8]) -> Option<&'a [u8]> {
    let start = rest
        .iter()
        .position(|byte| !separators.contains(byte))
        .unwrap_or(rest.len());
    let end = rest[start..]
        .iter()
        .position(|byte| separators.contains(byte))
        .map_or(rest.len(), |offset| start + offset);
    if end > start {
        let token = &rest[start..end];
        *rest = &rest[end..];
        Some(token)
    } else {
        *rest = &[];
        None
    }
}

/// The directory part `GameInfoToAsciiString` and `GameInfo::setMap` build:
/// every `\`/`/` token except the last, joined with `/`.
fn map_directory_tokens(map: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if map.is_empty() {
        return out;
    }
    let mut rest = map;
    let mut token = next_token(&mut rest, b"\\/").unwrap_or(b"");
    // `while (mapName.find('\\') != NULL)`: only a backslash keeps it going.
    while rest.contains(&b'\\') {
        if !out.is_empty() {
            out.push(b'/');
        }
        out.extend_from_slice(token);
        token = next_token(&mut rest, b"\\/").unwrap_or(b"");
    }
    out
}

/// `GameInfoToAsciiString` (`GameInfo.cpp:899-996`) with the stock map
/// directories.
pub fn game_info_to_ascii_string(game: &GameInfo) -> Vec<u8> {
    game_info_to_ascii_string_with(game, &GameInfoPaths::default())
}

/// `GameInfoToAsciiString` with caller-supplied map directories.
pub fn game_info_to_ascii_string_with(game: &GameInfo, paths: &GameInfoPaths) -> Vec<u8> {
    let portable = real_map_path_to_portable_map_path(&game.map, paths);
    let map_dir = map_directory_tokens(&portable);

    let mut options = format!(
        "US={};M={:02x}",
        game.use_stats, game.map_contents_mask as u32
    )
    .into_bytes();
    options.extend_from_slice(&map_dir);
    options.extend_from_slice(
        format!(
            ";MC={:X};MS={};SD={};C={};SR={};SC={};O={};",
            game.map_crc,
            game.map_size as i32,
            game.seed,
            game.crc_interval,
            game.superweapon_restriction,
            game.starting_cash,
            if game.old_factions_only { 'Y' } else { 'N' }
        )
        .as_bytes(),
    );

    options.extend_from_slice(b"S=");
    for (index, slot) in game.slots.iter().enumerate() {
        match slot.state {
            SlotState::Player => {
                let tail = format!(
                    ",{:X},{},{}{},{},{},{},{},{}:",
                    slot.ip,
                    slot.port,
                    if slot.is_accepted { 'T' } else { 'F' },
                    if slot.has_map { 'T' } else { 'F' },
                    slot.color,
                    slot.player_template,
                    slot.start_pos,
                    slot.team_number,
                    slot.nat_behavior
                );
                // "make sure name doesn't cause overflow of m_lanMaxOptionsLength":
                // +2 for the H and the trailing ';', and the remainder is
                // shared with every slot still to come.
                let len_cur = (tail.len() + options.len() + 2) as i32;
                let len_rem = LAN_MAX_OPTIONS_LENGTH as i32 - len_cur;
                let len_max = len_rem / (MAX_SLOTS - index) as i32;
                // `WideCharStringToMultiByte` stops at the first NUL and
                // converts with CP_UTF8.
                let wide = super::message::c_str(&slot.name);
                let mut name = String::from_utf16_lossy(wide).into_bytes();
                // Retail's `while (len > lenMax) removeLastChar()` never ends
                // for a negative limit; this stops at empty instead.
                name.truncate(len_max.max(0) as usize);
                options.push(b'H');
                options.extend_from_slice(&name);
                options.extend_from_slice(tail.as_bytes());
            }
            SlotState::EasyAi | SlotState::MedAi | SlotState::BrutalAi => {
                let difficulty = match slot.state {
                    SlotState::EasyAi => 'E',
                    SlotState::MedAi => 'M',
                    _ => 'H',
                };
                options.extend_from_slice(
                    format!(
                        "C{},{},{},{},{}:",
                        difficulty,
                        slot.color,
                        slot.player_template,
                        slot.start_pos,
                        slot.team_number
                    )
                    .as_bytes(),
                );
            }
            SlotState::Open => options.extend_from_slice(b"O:"),
            SlotState::Closed => options.extend_from_slice(b"X:"),
        }
    }
    options.push(b';');
    options
}

/// `GameSlot::reset` (`GameInfo.cpp:64-81`). Unlike
/// `oxide_hour_formats::game_info::GameSlot::reset`, retail's reset leaves
/// `m_name` and `m_IP` alone; `enterGame`/`leaveGame` therefore keep stale
/// names and addresses in closed slots.
pub fn slot_reset(slot: &mut GameSlot) {
    let name = std::mem::take(&mut slot.name);
    let ip = slot.ip;
    *slot = GameSlot::default();
    slot.name = name;
    slot.ip = ip;
}

/// `GameSlot::setState` (`GameInfo.cpp:200-247`).
pub fn slot_set_state(
    slot: &mut GameSlot,
    state: SlotState,
    name: &[u16],
    ip: u32,
    labels: &SlotLabels,
) {
    let new_is_ai = matches!(
        state,
        SlotState::EasyAi | SlotState::MedAi | SlotState::BrutalAi
    );
    if !(slot.is_ai() && new_is_ai) {
        slot.color = -1;
        slot.start_pos = -1;
        slot.player_template = PLAYERTEMPLATE_RANDOM;
        slot.team_number = -1;
    }
    if state == SlotState::Player {
        slot_reset(slot);
        slot.state = state;
        slot.name = name.to_vec();
    } else {
        slot.state = state;
        slot.is_accepted = true;
        slot.has_map = true;
        slot.name = match state {
            SlotState::Open => labels.open.clone(),
            SlotState::EasyAi => labels.easy_ai.clone(),
            SlotState::MedAi => labels.medium_ai.clone(),
            SlotState::BrutalAi => labels.brutal_ai.clone(),
            SlotState::Closed | SlotState::Player => labels.closed.clone(),
        };
    }
    slot.ip = ip;
}

/// `GameSlot::unAccept`: only a human can withdraw acceptance.
pub fn slot_un_accept(slot: &mut GameSlot) {
    if slot.is_human() {
        slot.is_accepted = false;
    }
}

/// `GameSlot::setMapAvailability`: only a human can lack the map.
pub fn slot_set_map_availability(slot: &mut GameSlot, has_map: bool) {
    if slot.is_human() {
        slot.has_map = has_map;
    }
}

/// `GameSlot::isPlayer(UnicodeString)`.
pub fn slot_is_player_named(slot: &GameSlot, name: &[u16]) -> bool {
    slot.is_human() && compare_no_case(&slot.name, name).is_eq()
}

/// `LANPlayer` (`LANPlayer.h`): someone in the lobby, identified by IP.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanPlayer {
    pub name: Vec<u16>,
    pub login: Vec<u16>,
    pub host: Vec<u16>,
    pub last_heard: u32,
    pub ip: u32,
}

/// The members `LANGameSlot` adds to `GameSlot` (`LANGameInfo.h:43-72`).
/// `GameInfo::setSlot` copies only the `GameSlot` part, so these survive a
/// game-options parse; `LANGameInfo::setSlot` replaces them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanSlotExtra {
    /// `m_user.m_login`.
    pub login: Vec<u16>,
    /// `m_user.m_host`.
    pub host: Vec<u16>,
    /// `m_serial`.
    pub serial: Vec<u8>,
    /// `m_lastHeard`.
    pub last_heard: u32,
    /// Not in retail: true when this slot's player joined with the host's
    /// exe and ini CRCs (always true for the host's own slot and for a
    /// retail joiner, which advertises no capabilities). The host's
    /// start check refuses a game with any human slot where this is false.
    pub crcs_match: bool,
    /// Not in retail: the capability flags (`crate::profile`) this slot's
    /// player advertised in its join request; 0 for a retail peer.
    pub capabilities: u32,
}

impl LanSlotExtra {
    /// `LANPlayer::setLogin(AsciiString)`: a byte-to-unit widening.
    pub fn set_login_ascii(&mut self, login: &[u8]) {
        self.login = login.iter().map(|byte| u16::from(*byte)).collect();
    }

    /// `LANPlayer::setHost(AsciiString)`.
    pub fn set_host_ascii(&mut self, host: &[u8]) {
        self.host = host.iter().map(|byte| u16::from(*byte)).collect();
    }
}

/// `LANGameInfo`: a `GameInfo` plus the LAN lobby's per-game state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanGameInfo {
    /// The replay-relevant options and slots.
    pub info: GameInfo,
    /// `m_LANSlot[i]`'s LAN-only members.
    pub lan_slots: [LanSlotExtra; MAX_SLOTS],
    /// `m_inGame`.
    pub in_game: bool,
    /// `m_inProgress`.
    pub in_progress: bool,
    /// `m_gameID`.
    pub game_id: i32,
    /// `m_localIP`, `TheLAN->GetLocalIP()` when the game was constructed.
    pub local_ip: u32,
    /// `m_gameName`.
    pub name: Vec<u16>,
    /// `m_lastHeard`.
    pub last_heard: u32,
    /// `m_isDirectConnect`. Retail never initialises it in the constructor;
    /// it is false here.
    pub is_direct_connect: bool,
    /// `m_preorderMask`.
    pub preorder_mask: i32,
    /// The global stores this game reads.
    pub config: GameInfoConfig,
}

impl LanGameInfo {
    /// `LANGameInfo::LANGameInfo`: `GameInfo::reset` seeds the game with
    /// `GetTickCount()`, passed here as `tick_count`.
    pub fn new(local_ip: u32, tick_count: u32, config: GameInfoConfig) -> Self {
        let mut game = Self {
            info: GameInfo::default(),
            lan_slots: std::array::from_fn(|_| LanSlotExtra::default()),
            in_game: false,
            in_progress: false,
            game_id: 0,
            local_ip,
            name: Vec::new(),
            last_heard: 0,
            is_direct_connect: false,
            preorder_mask: 0,
            config,
        };
        game.reset(tick_count);
        game
    }

    /// `GameInfo::reset` (`GameInfo.cpp:303-333`). `m_localIP`, the name,
    /// the LAN slot members and the direct-connect flag survive.
    pub fn reset(&mut self, tick_count: u32) {
        self.info.crc_interval = oxide_hour_formats::game_info::NET_CRC_INTERVAL;
        self.in_game = false;
        self.in_progress = false;
        self.game_id = 0;
        self.info.map = b"NOMAP".to_vec();
        self.info.map_contents_mask = 0;
        self.info.seed = tick_count as i32;
        self.info.use_stats = 1;
        self.info.old_factions_only = false;
        self.info.map_crc = 0;
        self.info.map_size = 0;
        self.info.superweapon_restriction = 0;
        self.info.starting_cash = self.config.default_starting_cash;
        for slot in &mut self.info.slots {
            slot_reset(slot);
        }
        self.preorder_mask = 0;
    }

    /// `GameInfo::enterGame`.
    pub fn enter_game(&mut self, tick_count: u32) {
        self.reset(tick_count);
        self.in_game = true;
        self.in_progress = false;
    }

    /// `GameInfo::leaveGame`.
    pub fn leave_game(&mut self, tick_count: u32) {
        self.reset(tick_count);
    }

    /// `GameInfo::startGame`.
    pub fn start_game(&mut self, game_id: i32) {
        self.game_id = game_id;
        self.close_open_slots();
        self.in_progress = true;
    }

    /// `GameInfo::endGame`.
    pub fn end_game(&mut self) {
        self.in_game = false;
        self.in_progress = false;
    }

    pub fn is_in_game(&self) -> bool {
        self.in_game
    }

    pub fn is_game_in_progress(&self) -> bool {
        self.in_progress
    }

    pub fn set_game_in_progress(&mut self, in_progress: bool) {
        self.in_progress = in_progress;
    }

    pub fn slot(&self, index: usize) -> &GameSlot {
        &self.info.slots[index]
    }

    pub fn slot_mut(&mut self, index: usize) -> &mut GameSlot {
        &mut self.info.slots[index]
    }

    /// `LANGameInfo::setSlot`: replaces the whole `LANGameSlot`. Slot 0 is
    /// always accepted and has the map.
    pub fn set_slot(&mut self, index: usize, slot: GameSlot, extra: LanSlotExtra) {
        if index >= MAX_SLOTS {
            return;
        }
        self.info.slots[index] = slot;
        self.lan_slots[index] = extra;
        if index == 0 {
            self.info.slots[0].is_accepted = true;
            slot_set_map_availability(&mut self.info.slots[0], true);
        }
    }

    /// `GameInfo::setSlot`, reached through a `GameInfo *`: only the
    /// `GameSlot` part of the `LANGameSlot` is assigned.
    pub fn set_game_slot(&mut self, index: usize, mut slot: GameSlot) {
        if index >= MAX_SLOTS {
            return;
        }
        if index == 0 {
            slot.is_accepted = true;
            slot_set_map_availability(&mut slot, true);
        }
        self.info.slots[index] = slot;
    }

    /// `LANGameSlot::isLocalPlayer`.
    pub fn is_local_player(&self, index: usize) -> bool {
        let slot = &self.info.slots[index];
        slot.is_human() && slot.ip == self.local_ip
    }

    /// `LANGameInfo::getLocalSlotNum`.
    pub fn local_slot_num(&self) -> i32 {
        if !self.in_game {
            return -1;
        }
        (0..MAX_SLOTS)
            .find(|index| self.is_local_player(*index))
            .map_or(-1, |index| index as i32)
    }

    /// `LANGameInfo::getSlotNum(UnicodeString)`.
    pub fn slot_num(&self, name: &[u16]) -> i32 {
        if !self.in_game {
            return -1;
        }
        self.info
            .slots
            .iter()
            .position(|slot| slot_is_player_named(slot, name))
            .map_or(-1, |index| index as i32)
    }

    /// `LANGameInfo::amIHost`.
    pub fn am_i_host(&self) -> bool {
        self.in_game && self.is_local_player(0)
    }

    /// `LANGameInfo::getIP`.
    pub fn ip(&self, index: usize) -> u32 {
        self.info.slots[index].ip
    }

    /// `LANGameInfo::getPlayerName`.
    pub fn player_name(&self, index: usize) -> &[u16] {
        &self.info.slots[index].name
    }

    /// `LANGameInfo::getPlayerLastHeard`: zero for a non-human slot.
    pub fn player_last_heard(&self, index: usize) -> u32 {
        if self.info.slots[index].is_human() {
            self.lan_slots[index].last_heard
        } else {
            0
        }
    }

    /// `LANGameInfo::setPlayerLastHeard`: ignored for a non-human slot.
    pub fn set_player_last_heard(&mut self, index: usize, last_heard: u32) {
        if self.info.slots[index].is_human() {
            self.lan_slots[index].last_heard = last_heard;
        }
    }

    /// `LANGameInfo::getHostIP`.
    pub fn host_ip(&self) -> u32 {
        if self.info.slots[0].is_human() {
            self.info.slots[0].ip
        } else {
            0
        }
    }

    /// `LANGameInfo::resetAccepted`: unlike `GameInfo::resetAccepted` it
    /// withdraws slot 0's acceptance too. Retail also calls
    /// `TheLAN->ResetGameStartTimer()` and re-enables the start button;
    /// `LanApi` does the first itself.
    pub fn reset_accepted(&mut self) {
        for slot in &mut self.info.slots {
            slot_un_accept(slot);
        }
    }

    /// `GameInfo::getNumPlayers`.
    pub fn num_players(&self) -> i32 {
        self.info.slots.iter().filter(|s| s.is_occupied()).count() as i32
    }

    /// `GameInfo::getNumNonObserverPlayers`.
    pub fn num_non_observer_players(&self) -> i32 {
        self.info
            .slots
            .iter()
            .filter(|s| s.is_occupied() && s.player_template != PLAYERTEMPLATE_OBSERVER)
            .count() as i32
    }

    /// `GameInfo::getMaxPlayers`: -1 without a map cache or a known map.
    pub fn max_players(&self, cache: Option<&dyn MapCache>) -> i32 {
        cache
            .and_then(|cache| cache.find_map(&self.info.map))
            .map_or(-1, |md| md.num_players)
    }

    /// `GameInfo::setMap`. The host probes the map's companion files for the
    /// contents mask; [`MapMetaData::contents_mask`] stands in for the probe.
    pub fn set_map(&mut self, map: &[u8], cache: Option<&dyn MapCache>) {
        self.info.map = map.to_vec();
        if self.in_game && self.am_i_host() {
            self.info.map_contents_mask = cache
                .and_then(|cache| cache.find_map(map))
                .map_or(0, |md| md.contents_mask);
        }
    }

    /// The local slot's map check `setMapCRC` and `setMapSize` share.
    fn recheck_local_map(&mut self, cache: &dyn MapCache) {
        let local = self.local_slot_num();
        if !self.in_game || local < 0 {
            return;
        }
        let has_map = match cache.find_map(&self.info.map) {
            None => false,
            Some(md) => self.info.map_crc == md.crc,
        };
        slot_set_map_availability(&mut self.info.slots[local as usize], has_map);
    }

    /// `GameInfo::setMapCRC`: also decides whether the local player has the
    /// map. Without a map cache (`TheMapCache == NULL`) only the value is
    /// stored.
    pub fn set_map_crc(&mut self, map_crc: u32, cache: Option<&dyn MapCache>) {
        self.info.map_crc = map_crc;
        if let Some(cache) = cache {
            self.recheck_local_map(cache);
        }
    }

    /// `GameInfo::setMapSize`: the same check as `setMapCRC`.
    pub fn set_map_size(&mut self, map_size: u32, cache: Option<&dyn MapCache>) {
        self.info.map_size = map_size;
        if let Some(cache) = cache {
            self.recheck_local_map(cache);
        }
    }

    /// `GameInfo::resetStartSpots`.
    pub fn reset_start_spots(&mut self) {
        for slot in &mut self.info.slots {
            slot.start_pos = -1;
        }
    }

    /// `GameInfo::adjustSlotsForMap`: opens free slots up to the map's
    /// player count and closes the rest, never kicking anyone.
    pub fn adjust_slots_for_map(&mut self, cache: Option<&dyn MapCache>) {
        let Some(md) = cache.and_then(|cache| cache.find_map(&self.info.map)) else {
            return;
        };
        let num_players = md.num_players;
        let mut num_player_slots = self.num_players();
        for index in 0..MAX_SLOTS {
            if self.info.slots[index].is_occupied() {
                continue;
            }
            let mut slot = GameSlot::default();
            if num_players > num_player_slots {
                slot_set_state(&mut slot, SlotState::Open, &[], 0, &self.config.labels);
                num_player_slots += 1;
            } else {
                slot_set_state(&mut slot, SlotState::Closed, &[], 0, &self.config.labels);
            }
            self.set_game_slot(index, slot);
        }
    }

    /// `GameInfo::closeOpenSlots`: every unoccupied slot becomes a fresh
    /// closed slot.
    pub fn close_open_slots(&mut self) {
        for index in 0..MAX_SLOTS {
            if !self.info.slots[index].is_occupied() {
                let mut slot = GameSlot::default();
                slot_set_state(&mut slot, SlotState::Closed, &[], 0, &self.config.labels);
                self.set_game_slot(index, slot);
            }
        }
    }

    /// `GameInfoToAsciiString(this)`.
    pub fn to_ascii_string(&self) -> Vec<u8> {
        game_info_to_ascii_string_with(&self.info, &self.config.paths)
    }

    /// `ParseAsciiStringToGameInfo(this, options)` (`GameInfo.cpp:1460-1484`):
    /// on success every slot goes through `GameInfo::setSlot`, then the map,
    /// CRC (which rechecks the local map), size and the remaining options are
    /// set in retail's order. On failure nothing changes.
    pub fn parse_ascii_string(&mut self, options: &[u8], cache: Option<&dyn MapCache>) -> bool {
        let Some(parsed) = parse_ascii_string_to_game_info_with_labels(
            options,
            self.config.limits,
            &self.config.paths,
            &self.config.labels,
        ) else {
            return false;
        };
        for (index, slot) in parsed.slots.iter().enumerate() {
            self.set_game_slot(index, slot.clone());
        }
        self.set_map(&parsed.map, cache);
        self.set_map_crc(parsed.map_crc, cache);
        self.set_map_size(parsed.map_size, cache);
        self.info.map_contents_mask = parsed.map_contents_mask;
        self.info.seed = parsed.seed;
        self.info.set_crc_interval(parsed.crc_interval);
        self.info.use_stats = parsed.use_stats;
        self.info.superweapon_restriction = parsed.superweapon_restriction;
        self.info.starting_cash = parsed.starting_cash;
        self.info.old_factions_only = parsed.old_factions_only;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_formats::game_info::parse_ascii_string_to_game_info;

    #[test]
    fn map_directory_drops_the_file_name() {
        assert_eq!(
            map_directory_tokens(b"maps\\alpine assault\\alpine assault.map"),
            b"maps/alpine assault"
        );
        assert_eq!(map_directory_tokens(b"nomap"), b"");
        assert_eq!(map_directory_tokens(b""), b"");
    }

    #[test]
    fn serializes_a_hand_built_game() {
        // Expected text derived by hand from the format strings at
        // GameInfo.cpp:929-972.
        let config = GameInfoConfig::default();
        let mut game = LanGameInfo::new(0xC0A8_0001, 1234, config.clone());
        game.enter_game(1234);
        let mut host = GameSlot::default();
        slot_set_state(
            &mut host,
            SlotState::Player,
            &"Ann".encode_utf16().collect::<Vec<_>>(),
            0xC0A8_0001,
            &config.labels,
        );
        host.port = NETWORK_BASE_PORT_NUMBER;
        game.set_slot(0, host, LanSlotExtra::default());
        let mut ai = GameSlot::default();
        slot_set_state(&mut ai, SlotState::MedAi, &[], 0, &config.labels);
        game.set_slot(1, ai, LanSlotExtra::default());
        let mut open = GameSlot::default();
        slot_set_state(&mut open, SlotState::Open, &[], 0, &config.labels);
        game.set_slot(2, open, LanSlotExtra::default());
        game.info.map = b"maps\\tournament desert\\tournament desert.map".to_vec();
        game.info.map_contents_mask = 7;
        game.info.map_crc = 0xAB;
        game.info.map_size = 5;
        assert_eq!(
            String::from_utf8(game.to_ascii_string()).unwrap(),
            "US=1;M=07maps/tournament desert;MC=AB;MS=5;SD=1234;C=100;SR=0;SC=10000;O=N;\
             S=HAnn,C0A80001,8088,TT,-1,-1,-1,-1,1:CM,-1,-1,-1,-1:O:X:X:X:X:X:;"
        );
        let parsed = parse_ascii_string_to_game_info(&game.to_ascii_string()).unwrap();
        assert_eq!(game_info_to_ascii_string(&parsed), game.to_ascii_string());
    }

    #[test]
    fn long_names_are_truncated_to_their_share() {
        let mut game = GameInfo::default();
        for (index, slot) in game.slots.iter_mut().enumerate() {
            slot_set_state(
                slot,
                SlotState::Player,
                &"N".repeat(60).encode_utf16().collect::<Vec<_>>(),
                index as u32 + 1,
                &SlotLabels::default(),
            );
        }
        let text = game_info_to_ascii_string(&game);
        // Each name gets (400 - used - its own tail - 2) / slots left, which
        // does not reserve room for later slots' tails: retail overshoots
        // m_lanMaxOptionsLength here (its DEBUG_ASSERTCRASH), and so do we.
        let names: Vec<usize> = text
            .split(|byte| *byte == b':' || *byte == b'=')
            .filter(|field| field.first() == Some(&b'H'))
            .map(|field| {
                field
                    .iter()
                    .take_while(|byte| **byte == b'N' || **byte == b'H')
                    .count()
                    - 1
            })
            .collect();
        assert_eq!(names, [41, 37, 34, 29, 24, 16, 5, 0]);
        assert_eq!(text.len(), 418);
    }

    #[test]
    fn reset_keeps_names_and_addresses() {
        let mut slot = GameSlot::default();
        slot_set_state(
            &mut slot,
            SlotState::Player,
            &[65],
            9,
            &SlotLabels::default(),
        );
        slot.color = 3;
        slot_reset(&mut slot);
        assert_eq!(
            (slot.state, slot.color, slot.name.as_slice(), slot.ip),
            (SlotState::Closed, -1, &[65u16][..], 9)
        );
    }
}
