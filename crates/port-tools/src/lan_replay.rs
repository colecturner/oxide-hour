// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A LAN game's replay, recorded as retail's `RecorderClass` does
//! (`Recorder.cpp`).
//!
//! - `startRecording` (`Recorder.cpp:533-697`) opens the file and writes the
//!   header: `GENREP`, room for the start time, end time and frame count,
//!   the desync, quit-early and per-slot disconnect flags, the replay name
//!   (`GUI:LastReplay`), the local `SYSTEMTIME`, the version strings and
//!   number, the exe and INI CRCs, the LAN game's `GameInfoToAsciiString`,
//!   the local slot (`"%d"`), then the difficulty (`DIFFICULTY_NORMAL`, as
//!   `LANAPI::OnGameStart`'s `MSG_NEW_GAME` passes no other), the original
//!   game mode (`GAME_LAN`), the rank points and maximum FPS (0).
//!   `logGameStart` then fills in the start time.
//! - `updateRecord` (`:479-526`) writes each network-range message the
//!   logic runs (`MSG_BEGIN_NETWORK_MESSAGES` < type <
//!   `MSG_END_NETWORK_MESSAGES`, the CRC messages included) with the frame
//!   it runs on, as `writeToFile` (`:724-784`) lays it out, and flushes;
//!   `MSG_CLEAR_GAME_DATA` is written too and stops the recording.
//! - `logCRCMismatch` and `logPlayerDisconnect` set their header flags in
//!   place; `logGameEnd` writes the end time and the frame count.
//!
//! The file is written as the game runs, so it survives a crash up to the
//! last frame; [`LanRecorder`] finishes it on every exit path (dropping it
//! finishes it too).
//!
//! ## Deviations from retail
//!
//! - The file is `LastReplay.rep` in the replay directory, not retail's
//!   `00000000.rep` (`lastReplayFileName`, which the replay menu shows as
//!   `GUI:LastReplay`), and on finishing it is also copied to
//!   `LAN_YYYYMMDD_HHMMSS_<map>.rep`, so each game is kept. Retail's
//!   internal builds name a copy after the players, map and seed instead
//!   (`getLastReplayFileName`).
//! - The times are UTC (`SystemTime`), not local: the port has no time-zone
//!   database.
//! - The version strings name this build ([`crate::lan_game::build_identity`])
//!   and the version number is retail 1.04's; the exe and INI CRCs are the
//!   lobby's ([`crate::lan_game::lan_checksums`]).
//! - The replay name is `GUI:LastReplay` from the English string file, or
//!   `"Last Replay"` when that cannot be read.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use oxide_hour_formats::game_info::{GameInfo, MAX_SLOTS};
use oxide_hour_formats::replay::{
    write_replay, ReplayCommand, ReplayFile, ReplayHeader, ReplaySystemTime,
};
use oxide_hour_net::command::GameMessage as NetMessage;
use oxide_hour_net::network::{
    MSG_BEGIN_NETWORK_MESSAGES, MSG_CLEAR_GAME_DATA, MSG_END_NETWORK_MESSAGES,
};

use crate::headless::InstallPaths;

/// The file every LAN game records into (see the module docs).
pub const LAST_REPLAY_FILE: &str = "LastReplay.rep";

/// `getReplayExtention`.
pub const REPLAY_EXTENSION: &str = ".rep";

/// `DIFFICULTY_NORMAL`.
const DIFFICULTY_NORMAL: i32 = 1;
/// `GAME_LAN`.
const GAME_LAN: i32 = 1;
/// Retail 1.04's `Version::getVersionNumber`: major 1, minor 4.
const VERSION_NUMBER: u32 = (1 << 16) | 4;

/// The header offsets `Recorder.cpp:59-65` defines (`time_t` is 32-bit on
/// the retail target).
const START_TIME_OFFSET: u64 = 6;
const END_TIME_OFFSET: u64 = START_TIME_OFFSET + 4;
const FRAMES_OFFSET: u64 = END_TIME_OFFSET + 4;
const DESYNC_OFFSET: u64 = FRAMES_OFFSET + 4;
const DISCON_OFFSET: u64 = DESYNC_OFFSET + 2;

/// The port's user-data directory (retail's `getPath_UserData`): the
/// directory the viewer keeps `Options.ini` in. `OXIDE_HOUR_CONFIG_DIR`,
/// else `$XDG_CONFIG_HOME/iron-dunes`, else `%APPDATA%\iron-dunes` on
/// Windows and `~/.config/iron-dunes` elsewhere.
pub fn user_data_dir() -> Option<PathBuf> {
    if let Some(dir) = oxide_hour_core::env::var_os("OXIDE_HOUR_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join("iron-dunes"));
    }
    #[cfg(windows)]
    {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join("iron-dunes"))
    }
    #[cfg(not(windows))]
    {
        Some(
            PathBuf::from(std::env::var_os("HOME")?)
                .join(".config")
                .join("iron-dunes"),
        )
    }
}

/// `getReplayDir`: `<user data>/Replays`.
pub fn default_replay_dir() -> Option<PathBuf> {
    user_data_dir().map(|dir| dir.join("Replays"))
}

/// Seconds since the epoch as the 32-bit `time_t` the header stores.
fn time_now() -> (i32, u64) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    (secs as i32, secs)
}

/// The UTC calendar date of `secs` since the epoch: (year, month, day,
/// day of week with Sunday 0, hour, minute, second).
fn civil(secs: u64) -> (u32, u32, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Howard Hinnant's days_from_civil, inverted.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as u32;
    // 1970-01-01 was a Thursday.
    let weekday = ((days + 4).rem_euclid(7)) as u32;
    (
        year,
        month,
        day,
        weekday,
        (rem / 3600) as u32,
        (rem / 60 % 60) as u32,
        (rem % 60) as u32,
    )
}

fn system_time(secs: u64) -> ReplaySystemTime {
    let (year, month, day, weekday, hour, minute, second) = civil(secs);
    ReplaySystemTime {
        year: year as u16,
        month: month as u16,
        day_of_week: weekday as u16,
        day: day as u16,
        hour: hour as u16,
        minute: minute as u16,
        second: second as u16,
        milliseconds: 0,
    }
}

/// `LAN_YYYYMMDD_HHMMSS_<map>.rep`, the map's file name without its
/// directory and extension, with anything but letters, digits, `-` and `_`
/// made `_`.
pub fn timestamped_name(secs: u64, map: &[u8]) -> String {
    let (year, month, day, _, hour, minute, second) = civil(secs);
    let map = String::from_utf8_lossy(map);
    let base = map.rsplit(['\\', '/']).next().unwrap_or("");
    let base = base
        .strip_suffix(".map")
        .or_else(|| base.strip_suffix(".MAP"))
        .unwrap_or(base);
    let base: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "LAN_{year:04}{month:02}{day:02}_{hour:02}{minute:02}{second:02}_{base}{REPLAY_EXTENSION}"
    )
}

/// `TheGameText->fetch("GUI:LastReplay")` from the English string file.
pub fn last_replay_name(paths: &InstallPaths) -> Vec<u16> {
    use oxide_hour_data::game_text::{csf_file_name, GameText, STR_FILE};
    let fetched = paths.open_file_system().ok().and_then(|mut fs| {
        // `data\Generals.str` first, as `GameTextManager::init`.
        let mut str_file = Vec::new();
        let text = if matches!(fs.copy(STR_FILE, &mut str_file), Ok(Some(_))) {
            GameText::load_str(&str_file)
        } else {
            let mut csf = Vec::new();
            fs.copy(&csf_file_name("English"), &mut csf).ok()??;
            GameText::load_csf(Some(&csf))
        };
        let (text, found) = text.fetch(b"GUI:LastReplay");
        found.then_some(text)
    });
    fetched.unwrap_or_else(|| "Last Replay".encode_utf16().collect())
}

/// What [`LanRecorder::start`] writes into the header.
#[derive(Debug, Clone)]
pub struct RecordingSetup {
    /// The game as the lobby started it, with the seed
    /// (`GameInfoToAsciiString(TheLAN->GetMyGame())`).
    pub game: GameInfo,
    /// The slot whose IP is ours.
    pub local_slot: i32,
    /// `(m_exeCRC, m_iniCRC)`.
    pub checksums: (u32, u32),
    /// `GUI:LastReplay`.
    pub replay_name: Vec<u16>,
}

/// Retail's recording of one game.
pub struct LanRecorder {
    file: File,
    dir: PathBuf,
    path: PathBuf,
    map: Vec<u8>,
    start_secs: u64,
    /// The frame of the last record, for a finish on drop.
    frame: u32,
    finished: bool,
}

impl LanRecorder {
    /// `startRecording` and `logGameStart`: creates `dir`, then
    /// `dir/LastReplay.rep` with the header.
    pub fn start(dir: &Path, setup: &RecordingSetup) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(LAST_REPLAY_FILE);
        let (start_time, start_secs) = time_now();
        let game_options = oxide_hour_net::lan::game_info::game_info_to_ascii_string(&setup.game);
        let header = ReplayHeader {
            start_time,
            end_time: 0,
            frame_duration: 0,
            desync_game: false,
            quit_early: false,
            player_disconnections: [false; MAX_SLOTS],
            replay_name: setup.replay_name.clone(),
            system_time: system_time(start_secs),
            version_string: format!("Iron Dunes {}", env!("CARGO_PKG_VERSION"))
                .encode_utf16()
                .collect(),
            version_time_string: crate::lan_game::build_identity().encode_utf16().collect(),
            version_number: VERSION_NUMBER,
            exe_crc: setup.checksums.0,
            ini_crc: setup.checksums.1,
            game_options,
            game_info: None,
            local_player_index: setup.local_slot,
            difficulty: DIFFICULTY_NORMAL,
            original_game_mode: GAME_LAN,
            rank_points: 0,
            max_fps: 0,
        };
        let mut file = File::create(&path)?;
        file.write_all(&write_replay(&ReplayFile {
            header,
            commands: Vec::new(),
        }))?;
        file.flush()?;
        Ok(Self {
            file,
            dir: dir.to_owned(),
            path,
            map: setup.game.map.clone(),
            start_secs,
            frame: 0,
            finished: false,
        })
    }

    /// The file being recorded.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The timestamped copy's name without its extension
    /// (`LAN_YYYYMMDD_HHMMSS_<map>`), for files that go with it.
    pub fn timestamped_stem(&self) -> String {
        let name = timestamped_name(self.start_secs, &self.map);
        name.strip_suffix(REPLAY_EXTENSION)
            .unwrap_or(&name)
            .to_owned()
    }

    /// `updateRecord` for one message the logic runs on `frame`: written
    /// when it is in the network range (or `MSG_CLEAR_GAME_DATA`).
    pub fn record(&mut self, frame: u32, message: &NetMessage) -> io::Result<()> {
        let kind = message.message_type;
        let network = kind > MSG_BEGIN_NETWORK_MESSAGES && kind < MSG_END_NETWORK_MESSAGES;
        if self.finished || !(network || kind == MSG_CLEAR_GAME_DATA) {
            return Ok(());
        }
        let command =
            ReplayCommand::new(frame, kind, message.player_index, message.arguments.clone());
        self.file.write_all(&command_bytes(&command))?;
        self.frame = frame;
        Ok(())
    }

    /// `fflush`, once per frame that recorded anything.
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }

    fn write_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let end = self.file.seek(SeekFrom::End(0))?;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(bytes)?;
        self.file.seek(SeekFrom::Start(end))?;
        self.file.flush()
    }

    /// `logCRCMismatch`: the header's desync flag.
    pub fn log_crc_mismatch(&mut self) -> io::Result<()> {
        if self.finished {
            return Ok(());
        }
        self.write_at(DESYNC_OFFSET, &[1])
    }

    /// `logPlayerDisconnect`: the header's flag for `slot`.
    pub fn log_player_disconnect(&mut self, slot: usize) -> io::Result<()> {
        if self.finished || slot >= MAX_SLOTS {
            return Ok(());
        }
        self.write_at(DISCON_OFFSET + slot as u64, &[1])
    }

    /// `stopRecording`: `logGameEnd`'s end time and frame count (`frame`,
    /// `TheGameLogic->getFrame()`), then the file is closed and copied to
    /// its timestamped name in the same directory, which is returned.
    pub fn finish(&mut self, frame: u32) -> io::Result<PathBuf> {
        self.finished = true;
        let (end_time, _) = time_now();
        self.write_at(END_TIME_OFFSET, &end_time.to_le_bytes())?;
        self.write_at(FRAMES_OFFSET, &frame.to_le_bytes())?;
        self.file.sync_all()?;
        let copy = self.dir.join(timestamped_name(self.start_secs, &self.map));
        std::fs::copy(&self.path, &copy)?;
        Ok(copy)
    }

    /// [`Self::finish`] at the last recorded frame, unless already done.
    fn finish_on_drop(&mut self) {
        if !self.finished {
            let frame = self.frame;
            if let Err(error) = self.finish(frame) {
                eprintln!(
                    "lan: the replay {} was not finished: {error}",
                    self.path.display()
                );
            }
        }
    }
}

impl Drop for LanRecorder {
    fn drop(&mut self) {
        self.finish_on_drop();
    }
}

/// One command as `writeToFile` lays it out: the bytes [`write_replay`]
/// writes for it after the header.
pub fn command_bytes(command: &ReplayCommand) -> Vec<u8> {
    let header = ReplayHeader {
        start_time: 0,
        end_time: 0,
        frame_duration: 0,
        desync_game: false,
        quit_early: false,
        player_disconnections: [false; MAX_SLOTS],
        replay_name: Vec::new(),
        system_time: ReplaySystemTime::default(),
        version_string: Vec::new(),
        version_time_string: Vec::new(),
        version_number: 0,
        exe_crc: 0,
        ini_crc: 0,
        game_options: Vec::new(),
        game_info: None,
        local_player_index: 0,
        difficulty: 0,
        original_game_mode: 0,
        rank_points: 0,
        max_fps: 0,
    };
    let empty = write_replay(&ReplayFile {
        header: header.clone(),
        commands: Vec::new(),
    })
    .len();
    let mut bytes = write_replay(&ReplayFile {
        header,
        commands: vec![command.clone()],
    });
    bytes.drain(..empty);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates_match_known_days() {
        // 2026-11-14 00:00:00 UTC, a Saturday.
        assert_eq!(civil(1_794_614_400), (2026, 11, 14, 6, 0, 0, 0));
        // 2000-02-29 12:34:56 UTC, a Tuesday.
        assert_eq!(civil(951_827_696), (2000, 2, 29, 2, 12, 34, 56));
        assert_eq!(civil(0), (1970, 1, 1, 4, 0, 0, 0));
    }

    #[test]
    fn timestamped_names_use_the_map_file_name() {
        assert_eq!(
            timestamped_name(951_827_696, b"maps\\alpine assault\\alpine assault.map"),
            "LAN_20000229_123456_alpine_assault.rep"
        );
    }
}
