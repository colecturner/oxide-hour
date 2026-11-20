// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Not in retail: the record that lets a viewer whose process died rejoin
//! its LAN game ([`oxide_hour_tools::lan_game::rejoin_lan_game_with`]).
//!
//! When a LAN game starts, its [`LanGameStart`] (the game, our slot, the
//! seed and the negotiated profile) goes to `LanRejoin.txt` beside
//! `Options.ini` ([`crate::menus::options_path`]), and the game refreshes
//! its `alive` time while it runs. A normal end deletes the file. A file
//! left behind means the process died in a game; the lobby then offers
//! "Rejoin last game" while the record is [`recent`](RejoinRecord::is_recent)
//! (the survivor holds the game only `NetworkPlayerTimeoutTime`, 60 s, after
//! we stop answering).
//!
//! The format is plain `key value` lines, every `GameInfo` field written
//! out (names as UTF-16 hex) so the rejoined game starts from exactly the
//! `GameInfo` the dead process had, not from a reparsed options string.

use oxide_hour_formats::game_info::{GameInfo, GameSlot, SlotState, MAX_SLOTS};
use oxide_hour_net::lan::api::LanGameStart;
use oxide_hour_net::profile::{Capabilities, NetProfile};
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The first line of a record.
// A file-format name, kept from Iron Dunes for 1.0.0 compatibility: the copied user folder holds
// 1.0.0 rejoin files.
const HEADER: &str = "iron-dunes-lan-rejoin 1";
/// How long after its last `alive` a record is offered: the survivor's
/// `NetworkPlayerTimeoutTime` (60 s) and the relaunch's margin.
pub const RECENT: Duration = Duration::from_secs(120);
/// How often a running game refreshes its record's `alive` time.
pub const ALIVE_EVERY: Duration = Duration::from_secs(5);

/// A saved game to rejoin, and when its process was last alive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejoinRecord {
    pub start: LanGameStart,
    /// Seconds since the Unix epoch.
    pub alive: u64,
}

/// `LanRejoin.txt` in the directory of `Options.ini`.
pub fn record_path() -> Option<PathBuf> {
    crate::menus::options_path().map(|p| p.with_file_name("LanRejoin.txt"))
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl RejoinRecord {
    /// A record last alive `now`.
    pub fn new(start: &LanGameStart, now: u64) -> Self {
        Self {
            start: start.clone(),
            alive: now,
        }
    }

    /// Last alive within [`RECENT`] of `now`.
    pub fn is_recent(&self, now: u64) -> bool {
        now.saturating_sub(self.alive) <= RECENT.as_secs()
    }

    /// Writes the record (its directory made if missing), through a
    /// temporary file so a kill mid-write leaves the old one whole.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, self.encode())?;
        std::fs::rename(&temp, path)
    }

    /// Reads a record; `None` when there is none or it does not parse.
    pub fn load(path: &Path) -> Option<Self> {
        Self::decode(&std::fs::read_to_string(path).ok()?)
    }

    pub fn encode(&self) -> String {
        let s = &self.start;
        let g = &s.game;
        let mut out = String::new();
        let _ = writeln!(out, "{HEADER}");
        let _ = writeln!(out, "alive {}", self.alive);
        let _ = writeln!(out, "local_slot {}", s.local_slot);
        let _ = writeln!(out, "local_ip {}", s.local_ip);
        let _ = writeln!(out, "local_port {}", s.local_port);
        let _ = writeln!(out, "seed {}", s.seed);
        let _ = writeln!(out, "capabilities {}", s.capabilities.0);
        let _ = writeln!(out, "net_profile {}", profile_name(s.net_profile));
        let _ = writeln!(out, "options {}", hex(&s.options));
        let _ = writeln!(out, "map {}", hex(&g.map));
        let _ = writeln!(out, "map_crc {}", g.map_crc);
        let _ = writeln!(out, "map_size {}", g.map_size);
        let _ = writeln!(out, "map_contents_mask {}", g.map_contents_mask);
        let _ = writeln!(out, "game_seed {}", g.seed);
        let _ = writeln!(out, "crc_interval {}", g.crc_interval);
        let _ = writeln!(out, "use_stats {}", g.use_stats);
        let _ = writeln!(out, "superweapon_restriction {}", g.superweapon_restriction);
        let _ = writeln!(out, "starting_cash {}", g.starting_cash);
        let _ = writeln!(out, "old_factions_only {}", u8::from(g.old_factions_only));
        for (i, slot) in g.slots.iter().enumerate() {
            let name: Vec<u8> = slot.name.iter().flat_map(|u| u.to_le_bytes()).collect();
            let _ = writeln!(
                out,
                "slot {i} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                slot.state as u8,
                u8::from(slot.is_accepted),
                u8::from(slot.has_map),
                u8::from(slot.is_muted),
                slot.color,
                slot.start_pos,
                slot.player_template,
                slot.team_number,
                slot.orig_color,
                slot.orig_start_pos,
                slot.orig_player_template,
                slot.ip,
                slot.port,
                slot.nat_behavior,
                slot.last_frame_in_game,
                u8::from(slot.disconnected),
                hex(&name),
            );
        }
        out
    }

    pub fn decode(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        if lines.next()? != HEADER {
            return None;
        }
        let mut start = LanGameStart {
            game: GameInfo::default(),
            options: Vec::new(),
            local_slot: -1,
            local_ip: 0,
            local_port: 0,
            seed: 0,
            capabilities: Capabilities::default(),
            net_profile: NetProfile::Retail,
        };
        let mut alive = None;
        let mut slots_seen = 0;
        for line in lines {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            let g = &mut start.game;
            match key {
                "alive" => alive = Some(value.parse().ok()?),
                "local_slot" => start.local_slot = value.parse().ok()?,
                "local_ip" => start.local_ip = value.parse().ok()?,
                "local_port" => start.local_port = value.parse().ok()?,
                "seed" => start.seed = value.parse().ok()?,
                "capabilities" => start.capabilities = Capabilities(value.parse().ok()?),
                "net_profile" => start.net_profile = parse_profile(value)?,
                "options" => start.options = unhex(value)?,
                "map" => g.map = unhex(value)?,
                "map_crc" => g.map_crc = value.parse().ok()?,
                "map_size" => g.map_size = value.parse().ok()?,
                "map_contents_mask" => g.map_contents_mask = value.parse().ok()?,
                "game_seed" => g.seed = value.parse().ok()?,
                "crc_interval" => g.crc_interval = value.parse().ok()?,
                "use_stats" => g.use_stats = value.parse().ok()?,
                "superweapon_restriction" => g.superweapon_restriction = value.parse().ok()?,
                "starting_cash" => g.starting_cash = value.parse().ok()?,
                "old_factions_only" => g.old_factions_only = value == "1",
                "slot" => {
                    let fields: Vec<&str> = value.split(' ').collect();
                    let (index, slot) = parse_slot(&fields)?;
                    g.slots[index] = slot;
                    slots_seen += 1;
                }
                _ => {}
            }
        }
        let local_ok = usize::try_from(start.local_slot).is_ok_and(|s| s < MAX_SLOTS);
        (local_ok && slots_seen == MAX_SLOTS).then_some(())?;
        Some(Self {
            start,
            alive: alive?,
        })
    }

    /// The other human players' names, for the lobby's offer.
    pub fn opponents(&self) -> String {
        let names: Vec<String> = self
            .start
            .game
            .slots
            .iter()
            .enumerate()
            .filter(|&(i, s)| s.is_human() && i as i32 != self.start.local_slot)
            .map(|(_, s)| s.name_text())
            .collect();
        names.join(", ")
    }
}

fn parse_slot(f: &[&str]) -> Option<(usize, GameSlot)> {
    if f.len() != 18 {
        return None;
    }
    let index: usize = f[0].parse().ok().filter(|&i| i < MAX_SLOTS)?;
    let flag = |s: &str| s == "1";
    let int = |s: &str| s.parse::<i32>().ok();
    let state = match f[1].parse::<u8>().ok()? {
        0 => SlotState::Open,
        1 => SlotState::Closed,
        2 => SlotState::EasyAi,
        3 => SlotState::MedAi,
        4 => SlotState::BrutalAi,
        5 => SlotState::Player,
        _ => return None,
    };
    let name = unhex(f[17])?;
    if name.len() % 2 != 0 {
        return None;
    }
    let slot = GameSlot {
        state,
        is_accepted: flag(f[2]),
        has_map: flag(f[3]),
        is_muted: flag(f[4]),
        color: int(f[5])?,
        start_pos: int(f[6])?,
        player_template: int(f[7])?,
        team_number: int(f[8])?,
        orig_color: int(f[9])?,
        orig_start_pos: int(f[10])?,
        orig_player_template: int(f[11])?,
        ip: f[12].parse().ok()?,
        port: f[13].parse().ok()?,
        nat_behavior: int(f[14])?,
        last_frame_in_game: f[15].parse().ok()?,
        disconnected: flag(f[16]),
        name: name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect(),
    };
    Some((index, slot))
}

fn profile_name(profile: NetProfile) -> &'static str {
    match profile {
        NetProfile::Retail => "retail",
        NetProfile::Enhanced => "enhanced",
    }
}

fn parse_profile(text: &str) -> Option<NetProfile> {
    match text {
        "retail" => Some(NetProfile::Retail),
        "enhanced" => Some(NetProfile::Enhanced),
        _ => None,
    }
}

/// Bytes as lowercase hex; `-` for none, so the field is never empty.
fn hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "-".to_owned();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text == "-" {
        return Some(Vec::new());
    }
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_net::profile::Capabilities;
    use oxide_hour_tools::lan_game::two_player_lan_game;

    fn start() -> LanGameStart {
        let mut game = two_player_lan_game(
            b"maps\\tournament desert\\tournament desert.map",
            -12345,
            [0x7F00_0001, 0x7F00_0002],
            8088,
        );
        game.slots[1].name = "J\u{f6}iner \u{1F600}".encode_utf16().collect();
        game.slots[1].color = 3;
        game.slots[0].start_pos = 1;
        game.slots[2].state = SlotState::BrutalAi;
        game.slots[2].team_number = 0;
        game.map_crc = 0xDEAD_BEEF;
        game.old_factions_only = true;
        LanGameStart {
            game,
            options: b"US=1;M=07maps/x;".to_vec(),
            local_slot: 1,
            local_ip: 0x7F00_0002,
            local_port: 8088,
            seed: -12345,
            capabilities: Capabilities::LOCAL,
            net_profile: NetProfile::Enhanced,
        }
    }

    #[test]
    fn a_record_round_trips_every_field() {
        let record = RejoinRecord::new(&start(), 1_700_000_000);
        let back = RejoinRecord::decode(&record.encode()).expect("parses");
        assert_eq!(back, record);
        assert_eq!(back.opponents(), "Peer1");
    }

    #[test]
    fn a_damaged_record_is_refused() {
        let text = RejoinRecord::new(&start(), 5).encode();
        assert!(RejoinRecord::decode(&text.replace(HEADER, "other 1")).is_none());
        let short: String = text.lines().take(10).map(|l| format!("{l}\n")).collect();
        assert!(RejoinRecord::decode(&short).is_none(), "missing slots");
        assert!(RejoinRecord::decode(&text.replace("alive 5", "alive x")).is_none());
    }

    #[test]
    fn only_a_recent_record_is_offered() {
        let record = RejoinRecord::new(&start(), 1000);
        assert!(record.is_recent(1000 + RECENT.as_secs()));
        assert!(!record.is_recent(1001 + RECENT.as_secs()));
        assert!(record.is_recent(10), "a clock that went back");
    }

    #[test]
    fn a_record_saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("oxide-hour-rejoin-{}", std::process::id()));
        let path = dir.join("sub").join("LanRejoin.txt");
        let record = RejoinRecord::new(&start(), 42);
        record.save(&path).expect("saved");
        assert_eq!(RejoinRecord::load(&path), Some(record));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
