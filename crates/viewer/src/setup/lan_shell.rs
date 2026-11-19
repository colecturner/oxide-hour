// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! LAN multiplayer in the shell: the main menu's multiplayer drop-down
//! (`MapBorder1`), the LAN lobby and the LAN game options screen, driven by
//! [`LanApi`], whose events stand in for retail's `On*` callbacks.
//!
//! The lobby's [`LanApi::update`] runs each shell tick ([`Setup::lan_tick`])
//! on a monotonic millisecond clock. Its `GameStart` event becomes the
//! shell's start [`Choice`], with the [`LanGameStart`] attached for the
//! logic thread's game network.
//!
//! The host picks the map (`LanMapSelectMenu.wnd`, the skirmish map list
//! and preview over the game options) and each other slot's state (open,
//! closed or a computer, whose faction, colour, team and start spot the
//! host then sets). Chat goes through `TextEntryChat`, which takes every
//! typed key while a lobby screen is up (retail gives it the focus at
//! init); Enter sends, `ButtonEmote` sends an emote. In a game, Enter opens
//! the chat line to everyone and Backspace to allies ([`game_chat_key`]),
//! and the lines received show over the game ([`draw_overlay`]).
//!
//! The host also sets the starting cash (`ComboBoxStartingCash`, the
//! skirmish screen's `MultiplayerSettings` amounts) and the superweapon
//! limit (`CheckboxLimitSuperweapons`), which every other player sees
//! greyed (`LanGameOptionsMenuInit`). Any human slot's faction combo box
//! ends with "Observer" (`PopulatePlayerTemplateComboBox` with
//! `allowObservers`); a computer's does not.
//!
//! The lobby's `TextEntryPlayerName` takes the keys once clicked (a click
//! on `TextEntryChat`, or Enter, gives them back to the chat). Each edit
//! cleans the name as `GEM_UPDATE_TEXT` does ([`sanitize_lobby_name`]) and
//! announces it (`RequestSetName`); `ButtonClear` empties it. The name
//! starts as `--lan-name`, else `Network.ini`'s `UserName` (retail's
//! `LANPreferences`, beside `Options.ini`), else the machine name, and an
//! edited name is written back there when the lobby closes.
//!
//! `ButtonDirectConnect` opens direct connect ([`lan_direct`]), or reads
//! "Rejoin last game" while a game this viewer died in is still on record.
//!
//! Not in retail: typing `/doctor` in the lobby's chat runs the LAN doctor
//! ([`iron_dunes_tools::lan_doctor`]) into the chat, and a lobby that has
//! heard no game and no player for [`NO_HOST_HINT_AFTER`] names the
//! firewall ports to open (once per lobby), Wi-Fi isolation, direct
//! connect and the doctor. `/profile retail` or `/profile enhanced` picks
//! the network profile, kept in `Network.ini` with the host's last game
//! settings ([`lan_prefs`]). In a game, F11 shows the network panel
//! ([`lan_overlay`]: players, pings, run-ahead, stalls).
//!
//! Not ported: GameSpy (`ButtonOnline`) and the user-map radio button.

#[path = "lan_auto.rs"]
pub(crate) mod lan_auto;
#[path = "lan_direct.rs"]
pub(crate) mod lan_direct;
#[path = "lan_overlay.rs"]
pub mod lan_overlay;
#[path = "lan_prefs.rs"]
pub(crate) mod lan_prefs;
#[path = "lan_rejoin.rs"]
pub(crate) mod lan_rejoin;

use super::{Action, Choice, MapEntry, Screen, Setup, PREVIEW_TEXTURE};
use crate::hud::ImageRef;
use crate::wnd::Layout;
use iron_dunes_data::GameData;
use iron_dunes_formats::game_info::{
    SlotLabels, SlotState, MAX_SLOTS, PLAYERTEMPLATE_MIN, PLAYERTEMPLATE_OBSERVER,
};
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_net::lan::api::{
    LanApi, LanConfig, LanEvent, LanGameStart, LanMenu, LanPreferences, SystemMessage,
};
use iron_dunes_net::lan::game_info::{
    GameInfoConfig, LanGameInfo, LanPlayer, MapCache, MapMetaData,
};
use iron_dunes_net::lan::message::{
    ChatType, ReturnType, LAN_MAX_CHAT_LENGTH, LAN_PLAYER_NAME_LENGTH,
};
use iron_dunes_net::profile::{Capabilities, CAP_ENHANCED_NET, CAP_REJOIN};
use iron_dunes_tools::headless::{InstallPaths, LiveFrame, ScenarioSummary, SkirmishGame};
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use winit::keyboard::{Key, NamedKey};

/// Which LAN screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanScreen {
    /// The main menu's multiplayer drop-down (`MapBorder1`).
    Multi,
    /// `LanLobbyMenu.wnd`.
    Lobby,
    /// `LanGameOptionsMenu.wnd`.
    GameOptions,
    /// `LanMapSelectMenu.wnd` over the game options: the skirmish map
    /// select's layout and list (the two `.wnd`s have the same gadgets).
    MapSelect,
    /// `NetworkDirectConnect.wnd` ([`lan_direct`]).
    DirectConnect,
}

/// The command line's LAN settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanArgs {
    /// `--lan-name`: the lobby name, else the login name.
    pub name: Option<String>,
    /// `--lan-ip`: the local address (host order); 0 leaves it unset.
    pub ip: u32,
    /// `--lan-loopback`: bind `--lan-ip` and broadcast to 127.0.0.1..=8,
    /// for several lobbies on one machine.
    pub loopback: bool,
    /// `--lan-retail`: advertise no capabilities, so every game plays
    /// retail's exact network profile without rejoin.
    pub retail: bool,
    /// `--lan-no-broadcast` (a test knob): the lobby sends no broadcasts,
    /// as on a network that drops them; only direct connect then works.
    pub no_broadcast: bool,
}

const NO_LAN_ARGS: LanArgs = LanArgs {
    name: None,
    ip: 0,
    loopback: false,
    retail: false,
    no_broadcast: false,
};

static LAN_ARGS: Mutex<LanArgs> = Mutex::new(NO_LAN_ARGS);

fn lan_args() -> LanArgs {
    LAN_ARGS.lock().map(|a| a.clone()).unwrap_or(NO_LAN_ARGS)
}

/// A `--lan-*` flag at `args[i]`: how many arguments it took, or `None`
/// when `args[i]` is not one.
pub fn parse_arg(args: &[String], i: usize) -> Result<Option<usize>, String> {
    let mut lan = LAN_ARGS.lock().map_err(|_| "LAN arguments poisoned")?;
    match args[i].as_str() {
        "--lan-loopback" => {
            lan.loopback = true;
            Ok(Some(1))
        }
        "--lan-retail" => {
            lan.retail = true;
            Ok(Some(1))
        }
        "--lan-no-broadcast" => {
            lan.no_broadcast = true;
            Ok(Some(1))
        }
        "--lan-name" => {
            let name = args.get(i + 1).ok_or("--lan-name takes a name")?;
            lan.name = Some(name.clone());
            Ok(Some(2))
        }
        "--lan-ip" => {
            let ip: std::net::Ipv4Addr = args
                .get(i + 1)
                .and_then(|v| v.parse().ok())
                .ok_or("--lan-ip takes an address A.B.C.D")?;
            lan.ip = u32::from(ip);
            Ok(Some(2))
        }
        _ => {
            drop(lan);
            lan_auto::parse_arg(args, i)
        }
    }
}

/// `timeGetTime`'s stand-in: milliseconds since the process's first call,
/// monotonic.
fn now_ms() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    (START.get_or_init(Instant::now).elapsed().as_millis() as u32).wrapping_add(1)
}

/// The addresses a probe socket `connect`s to, in turn, to learn which
/// local address routes out (`connect` on UDP sends nothing).
const PROBE_TARGETS: [&str; 3] = ["10.255.255.255:9", "8.8.8.8:80", "255.255.255.255:9"];

/// The local address a UDP socket bound to `0.0.0.0:0` takes when
/// connected to `target`.
fn probe_local_ip(target: &str) -> Option<std::net::Ipv4Addr> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    if target.starts_with("255.") {
        socket.set_broadcast(true).ok()?;
    }
    socket.connect(target).ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip),
        std::net::IpAddr::V6(_) => None,
    }
}

/// `IPEnumeration`'s pick when `--lan-ip` is not given: the first probe
/// whose address is neither loopback nor unspecified, else 127.0.0.1
/// (the `bool` says the fallback was taken).
fn choose_local_ip(
    mut probe: impl FnMut(&str) -> Option<std::net::Ipv4Addr>,
) -> (std::net::Ipv4Addr, bool) {
    PROBE_TARGETS
        .iter()
        .filter_map(|target| probe(target))
        .find(|ip| !ip.is_loopback() && !ip.is_unspecified())
        .map_or((std::net::Ipv4Addr::LOCALHOST, true), |ip| (ip, false))
}

/// The local address `IPEnumeration` would pick first.
pub fn local_ip() -> std::net::Ipv4Addr {
    choose_local_ip(probe_local_ip).0
}

/// The login name: `$USER`, else `%USERNAME%`.
fn login_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "Player".to_owned())
}

/// `TheMapCache` for the lobby: `Maps\MapCache.ini`'s multiplayer maps, by
/// lowercased path, with the contents mask `GameInfo::setMap` probes.
#[derive(Debug, Clone, Default)]
pub struct LanMapCache {
    maps: HashMap<Vec<u8>, MapMetaData>,
}

impl MapCache for LanMapCache {
    fn find_map(&self, map: &[u8]) -> Option<MapMetaData> {
        self.maps.get(&map.to_ascii_lowercase()).cloned()
    }
}

impl LanMapCache {
    fn load(fs: &mut FileSystem) -> Self {
        let mut data = GameData::default();
        let mut bytes = Vec::new();
        if matches!(fs.copy(b"Maps\\MapCache.ini", &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
        let maps = data
            .map_cache
            .iter()
            .filter(|(_, meta)| meta.is_multiplayer)
            .map(|(key, meta)| {
                (
                    key.to_ascii_lowercase(),
                    MapMetaData {
                        crc: meta.crc,
                        file_size: meta.file_size,
                        num_players: meta.num_players,
                        is_official: meta.is_official,
                        contents_mask: contents_mask(fs, key),
                    },
                )
            })
            .collect();
        Self { maps }
    }
}

/// `GameInfo::setMap`'s probe of a known map's companion files: 1 the map,
/// 2 its `.tga`, then `map.ini`, `map.str`, `solo.ini`, `assetusage.txt`
/// and `readme.txt` beside it.
fn contents_mask(fs: &FileSystem, map: &[u8]) -> i32 {
    let exists = |path: &[u8]| matches!(fs.resolve(path), Ok(Some(_)));
    let mut mask = 1;
    let mut tga = map[..map.len().saturating_sub(3)].to_vec();
    tga.extend_from_slice(b"tga");
    if exists(&tga) {
        mask |= 2;
    }
    let base = map
        .iter()
        .rposition(|&b| b == b'\\' || b == b'/')
        .map_or(&[][..], |end| &map[..end]);
    for (name, bit) in [
        (&b"map.ini"[..], 4),
        (b"map.str", 8),
        (b"solo.ini", 16),
        (b"assetusage.txt", 32),
        (b"readme.txt", 64),
    ] {
        let mut path = base.to_vec();
        path.push(b'\\');
        path.extend_from_slice(name);
        if exists(&path) {
            mask |= bit;
        }
    }
    mask
}

/// The shell's LAN state: the lobby, its two layouts and its chat box.
#[derive(Default)]
pub struct LanShell {
    api: Option<LanApi>,
    lobby: Option<Layout>,
    options: Option<Layout>,
    cache: Option<LanMapCache>,
    /// `lan_checksums` of the install: the build and content CRCs.
    crcs: Option<(u32, u32)>,
    loaded: bool,
    /// The chat window's lines (system messages and others' chat).
    chat: Vec<(String, [u8; 4])>,
    /// The game list's selected row.
    selected_game: Option<usize>,
    /// `TextEntryChat`'s line, on whichever lobby screen is up.
    entry: ChatEntry,
    /// The lobby's `TextEntryPlayerName`.
    name_entry: ChatEntry,
    /// `TextEntryPlayerName` has the focus (a click on it); otherwise
    /// `TextEntryChat` has it, as `LanLobbyMenuInit` leaves it.
    name_focus: bool,
    /// The name box was edited since the lobby opened, so its shutdown
    /// writes it to `Network.ini`.
    name_edited: bool,
    /// `LanLobbyMenu.cpp`'s `defaultName`: the name the lobby opened
    /// with, which an emptied box falls back on.
    default_name: Vec<u16>,
    /// `NetworkDirectConnect.wnd`.
    direct: Option<Layout>,
    /// `ComboboxRemoteIP`'s typed address.
    ip_entry: ChatEntry,
    /// `Network.ini`'s remembered direct connect addresses.
    remote_ips: Vec<String>,
    /// When the lobby opened, for the no-host hint ([`NO_HOST_HINT_AFTER`]).
    lobby_since: Option<Instant>,
    /// The no-host hint has been given in this lobby.
    no_host_told: bool,
    /// `--lan-auto`'s progress through the screens.
    auto: lan_auto::AutoState,
    /// A recent record of a game this viewer died in, which the lobby
    /// offers to rejoin (`ButtonDirectConnect` becomes "Rejoin last game").
    rejoin: Option<lan_rejoin::RejoinRecord>,
    /// The network profile line last put in the game options' chat.
    profile_line: Option<String>,
}

/// The lobby's `ButtonDirectConnect`: direct connect ([`lan_direct`]),
/// except while a recent record of a game this viewer died in is offered
/// (at most [`lan_rejoin::RECENT`] after it), when it reads "Rejoin last
/// game" and rejoins that game.
const REJOIN_BUTTON: &str = "ButtonDirectConnect";

/// Not in retail: how long the lobby may list no game, with no other
/// player heard either, before it suggests the doctor and direct connect.
pub const NO_HOST_HINT_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// The no-host message: the firewall's ports and this OS's way to open
/// them ([`iron_dunes_tools::lan_doctor::firewall_hint`], which the doctor
/// prints too), Wi-Fi isolation and direct connect, and the doctor.
fn no_host_lines() -> Vec<String> {
    let ports = iron_dunes_tools::lan_doctor::DoctorOptions::default();
    let mut lines = vec![format!(
        "No game or player seen for {} s. If a friend is hosting, something between you \
         blocks the lobby:",
        NO_HOST_HINT_AFTER.as_secs()
    )];
    lines.extend(
        iron_dunes_tools::lan_doctor::firewall_hint(ports.lobby_port, ports.game_port)
            .into_iter()
            .map(|line| format!("- {line}")),
    );
    lines.push("- Type /doctor here for a network check.".to_owned());
    lines
}

/// `lan_checksums` as the lobby computed them, for the game's rejoin
/// service (`LanGameOptions::build_checksums`).
static BUILD_CRCS: Mutex<Option<(u32, u32)>> = Mutex::new(None);

/// The next LAN start is a rejoin of the recorded game, not a new game.
static REJOIN_PENDING: AtomicBool = AtomicBool::new(false);

/// Why the last rejoin failed before its game began; the shell shows it
/// and comes back to the lobby.
static REJOIN_FAILED: Mutex<Option<String>> = Mutex::new(None);

/// Not in retail: where the last LAN game's replay and desync report went
/// (with the line's colour), shown in the lobby's chat when it next opens.
static LAST_GAME_FILES: Mutex<Vec<(String, [u8; 4])>> = Mutex::new(Vec::new());

/// The lobby lines that name the replay, desync report or recording error
/// a finished LAN game left behind.
fn last_game_lines(
    replay: Option<&std::path::Path>,
    record_error: Option<&str>,
    desync_report: Option<&std::path::Path>,
) -> Vec<(String, [u8; 4])> {
    let mut lines = Vec::new();
    if let Some(path) = replay {
        lines.push((format!("Replay saved: {}", path.display()), SYSTEM_COLOUR));
    }
    if let Some(error) = record_error {
        lines.push((format!("Replay not saved: {error}"), ERROR_COLOUR));
    }
    if let Some(path) = desync_report {
        lines.push((format!("Desync report: {}", path.display()), ERROR_COLOUR));
    }
    lines
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const SYSTEM_COLOUR: [u8; 4] = [255, 255, 100, 255];
const ERROR_COLOUR: [u8; 4] = [255, 120, 120, 255];
const IN_PROGRESS_COLOUR: [u8; 4] = [128, 128, 128, 255];
const CHAT_LINES: usize = 100;

/// `ComboBoxPlayer{i}`'s entries for another slot, in retail's order
/// (`LanGameOptionsMenuInit`); an entry's position is its `SlotState`.
const SLOT_CHOICES: [SlotState; 5] = [
    SlotState::Open,
    SlotState::Closed,
    SlotState::EasyAi,
    SlotState::MedAi,
    SlotState::BrutalAi,
];

/// A one-line `GadgetTextEntry`: what the keys type, up to its `MAXLEN`
/// UTF-16 units (by default the chat message's `LAN_MAX_CHAT_LENGTH`, the
/// `TextEntryChat` gadgets' `MAXLEN`), with `GEM_EDIT_DONE`'s trimmed line
/// on Enter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatEntry {
    text: String,
    /// `MAXLEN`; 0 is `LAN_MAX_CHAT_LENGTH`.
    max_len: usize,
}

impl ChatEntry {
    /// An entry whose `TEXTENTRYDATA` has `MAXLEN: max_len`.
    pub fn with_max_len(max_len: usize) -> Self {
        Self {
            text: String::new(),
            max_len,
        }
    }

    fn max_len(&self) -> usize {
        if self.max_len == 0 {
            LAN_MAX_CHAT_LENGTH
        } else {
            self.max_len
        }
    }

    /// The line typed so far.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// `GadgetTextEntrySetText`, cut to `MAXLEN`.
    pub fn set_text(&mut self, text: &str) {
        self.text.clear();
        self.type_text(text);
    }

    /// Typed text; control characters (Enter, Tab, Backspace's own
    /// character) are not text.
    pub fn type_text(&mut self, typed: &str) {
        let max_len = self.max_len();
        for c in typed.chars().filter(|c| !c.is_control()) {
            if self.text.encode_utf16().count() + c.len_utf16() > max_len {
                break;
            }
            self.text.push(c);
        }
    }

    pub fn backspace(&mut self) {
        self.text.pop();
    }

    pub fn clear(&mut self) {
        self.text.clear();
    }

    /// `GEM_EDIT_DONE`: the line, emptied, and trimmed (`txtInput.trim()`);
    /// `None` when nothing is left to send.
    pub fn take_line(&mut self) -> Option<Vec<u16>> {
        let line = std::mem::take(&mut self.text);
        let line = line.trim();
        (!line.is_empty()).then(|| line.encode_utf16().collect())
    }

    /// The line as the gadget draws it, with the caret.
    fn shown(&self) -> String {
        format!("{}_", self.text)
    }
}

/// What a key does to a [`ChatEntry`] with the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKey {
    /// The key typed or erased.
    Edited,
    /// Enter.
    Done,
    /// Escape.
    Cancel,
    /// Not the entry's key.
    Ignored,
}

/// A winit key (with the text it types) on a focused entry.
pub fn entry_key(entry: &mut ChatEntry, key: &Key, text: Option<&str>) -> EntryKey {
    match key {
        Key::Named(NamedKey::Enter) => EntryKey::Done,
        Key::Named(NamedKey::Escape) => EntryKey::Cancel,
        Key::Named(NamedKey::Backspace) => {
            entry.backspace();
            EntryKey::Edited
        }
        Key::Named(NamedKey::Space) => {
            entry.type_text(" ");
            EntryKey::Edited
        }
        Key::Character(c) => {
            entry.type_text(text.unwrap_or(c.as_str()));
            EntryKey::Edited
        }
        _ => EntryKey::Ignored,
    }
}

/// `OnChat`'s line in the chat window, by chat type.
pub fn chat_line(name: &str, message: &str, chat_type: ChatType) -> String {
    match chat_type {
        ChatType::Normal => format!("[{name}] {message}"),
        ChatType::Emote => format!("{name} {message}"),
        ChatType::System => message.to_owned(),
    }
}

/// `LANDisplayGameList`'s row of a game: its host's name, in brackets while
/// the game is in progress.
pub fn game_row(game: &LanGameInfo) -> (String, [u8; 4]) {
    let name = String::from_utf16_lossy(game.player_name(0));
    if game.is_game_in_progress() {
        (format!("[{name}]"), IN_PROGRESS_COLOUR)
    } else {
        (name, WHITE)
    }
}

/// `OnPlayerList`'s rows: each lobby player's name, in the lobby's order.
pub fn player_rows(players: &[LanPlayer]) -> Vec<(String, [u8; 4])> {
    players
        .iter()
        .map(|p| (String::from_utf16_lossy(&p.name), WHITE))
        .collect()
}

/// `GEM_UPDATE_TEXT` on `TextEntryPlayerName` (`LanLobbyMenuSystem`): the
/// typed name without its leading blanks (`iswspace`), cut to
/// `g_lanPlayerNameLength` (12, also the gadget's `MAXLEN`), then one
/// trailing `,`, `:` and `;` removed in that order, since the game options
/// string splits on them. Characters are otherwise free, as the gadget's
/// `TEXTENTRYDATA` (no `ALPHANUMERICALONLY` or `ASCIIONLY`) allows.
pub fn sanitize_lobby_name(text: &str) -> String {
    let is_space = |u: &u16| char::from_u32(u32::from(*u)).is_some_and(char::is_whitespace);
    let mut units: Vec<u16> = text.encode_utf16().skip_while(is_space).collect();
    units.truncate(LAN_PLAYER_NAME_LENGTH);
    for separator in *b",:;" {
        if units.last() == Some(&u16::from(separator)) {
            units.pop();
        }
    }
    String::from_utf16_lossy(&units)
}

/// `LANPreferences`' file, `Network.ini`, beside `Options.ini` as retail
/// keeps both in the user data directory.
fn network_prefs_path() -> Option<std::path::PathBuf> {
    Some(crate::menus::options_path()?.with_file_name("Network.ini"))
}

/// `UnicodeStringToQuotedPrintable`: each UTF-16 unit's two bytes, low
/// first, an alphanumeric byte as itself and any other as `_` and two
/// upper-case hex digits. Deviation: retail's signed `char` turns a byte
/// of 0x80 or more into a string end; this writes it as `_XY` too, which
/// [`quoted_printable_to_unicode`] (like retail's decoder) reads back.
pub fn unicode_to_quoted_printable(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::new();
    for unit in text.encode_utf16() {
        for byte in unit.to_le_bytes() {
            if byte.is_ascii_alphanumeric() {
                out.push(byte as char);
            } else {
                out.push('_');
                out.push(HEX[usize::from(byte >> 4)] as char);
                out.push(HEX[usize::from(byte & 15)] as char);
            }
        }
    }
    out
}

/// `QuotedPrintableToUnicodeString`: the bytes paired into UTF-16 units,
/// low byte first; an odd last byte is a unit of its own, and the text
/// ends at a zero unit.
pub fn quoted_printable_to_unicode(text: &str) -> String {
    // `_` and up to two hex digits (any other character counting as 0)
    // give one byte; a lone `_` at the end ends the text. Unlike
    // `QuotedPrintableToAsciiString`, a zero byte does not end it: it is
    // the high half of most units.
    let digit = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    };
    let src = text.as_bytes();
    let mut bytes = Vec::new();
    let mut i = 0;
    while i < src.len() {
        if src[i] == b'_' {
            let Some(&high) = src.get(i + 1) else {
                break;
            };
            let mut c = digit(high);
            i += 1;
            if let Some(&low) = src.get(i + 1) {
                c = (c << 4) | digit(low);
                i += 1;
            }
            bytes.push(c);
        } else {
            bytes.push(src[i]);
        }
        i += 1;
    }
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| u16::from(pair[0]) | pair.get(1).map_or(0, |&hi| u16::from(hi) << 8))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// `LANPreferences::getUserName`: `UserName` in `Network.ini`, trimmed;
/// `None` when it is missing or blank (retail then takes the machine name).
fn preferred_lan_name() -> Option<String> {
    let text = std::fs::read_to_string(network_prefs_path()?).ok()?;
    let prefs = crate::menus::Prefs::parse(&text);
    let name = quoted_printable_to_unicode(prefs.entries.get("UserName")?);
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// `LanLobbyMenuShutdown`: `prefs["UserName"]` is the name box, written
/// back with the file's other entries.
fn save_lan_name(name: &str) -> io::Result<()> {
    let path = network_prefs_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no configuration directory"))?;
    let mut prefs = std::fs::read_to_string(&path)
        .map(|text| crate::menus::Prefs::parse(&text))
        .unwrap_or_default();
    prefs
        .entries
        .insert("UserName".to_owned(), unicode_to_quoted_printable(name));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, prefs.to_text())
}

/// The refused joiner's line: which of the host's checksums differ from
/// ours (`exe_crc` the build, `ini_crc` the game data).
pub fn join_checksum_text(build: bool, content: bool) -> String {
    match (build, content) {
        (true, false) => "Build mismatch: the host runs a different Iron Dunes build \
                          (its simulation source differs). Play with the same build."
            .to_owned(),
        (false, true) => "Content mismatch: the host's game data differs from yours \
                          (INI files, multiplayer scripts or mod archives). Use the same \
                          install and mod."
            .to_owned(),
        (true, true) => "Build and content mismatch: the host runs a different Iron Dunes \
                         build and different game data."
            .to_owned(),
        (false, false) => "The host refused your build or game data checksum.".to_owned(),
    }
}

/// A text's first `%ls`/`%s` replaced by `name` and first `%d` by `number`.
fn format_text(text: &str, name: Option<&str>, number: Option<i32>) -> String {
    let mut out = text.to_owned();
    if let Some(name) = name {
        out = if out.contains("%ls") {
            out.replacen("%ls", name, 1)
        } else {
            out.replacen("%s", name, 1)
        };
    }
    if let Some(n) = number {
        out = out.replacen("%d", &n.to_string(), 1);
    }
    out
}

impl Setup {
    /// The layout of a LAN screen.
    pub(super) fn lan_layout(&self, screen: LanScreen) -> Option<&Layout> {
        match screen {
            LanScreen::Multi => self.main.as_ref(),
            LanScreen::Lobby => self.lan.lobby.as_ref(),
            LanScreen::GameOptions => self.lan.options.as_ref(),
            LanScreen::MapSelect => self.map_select.as_ref(),
            LanScreen::DirectConnect => self.lan.direct.as_ref(),
        }
    }

    pub(super) fn lan_layout_mut(&mut self, screen: LanScreen) -> Option<&mut Layout> {
        match screen {
            LanScreen::Multi => self.main.as_mut(),
            LanScreen::Lobby => self.lan.lobby.as_mut(),
            LanScreen::GameOptions => self.lan.options.as_mut(),
            LanScreen::MapSelect => self.map_select.as_mut(),
            LanScreen::DirectConnect => self.lan.direct.as_mut(),
        }
    }

    /// A LAN screen is up (or `--lan-auto` is on its way to one): the
    /// window keeps drawing so the lobby polls.
    pub fn in_lan(&self) -> bool {
        matches!(self.screen, Screen::Lan(_)) || (lan_auto::active() && !self.starting)
    }

    /// The layouts, the map cache and the checksums, the first time the
    /// lobby opens. The game options' fixed combo box entries are the
    /// skirmish screen's (`InitSkirmishGameGadgets` filled them).
    fn lan_load(&mut self) {
        if self.lan.loaded {
            return;
        }
        self.lan.loaded = true;
        self.lan.crcs = InstallPaths::from_env()
            .and_then(|paths| iron_dunes_tools::lan_game::lan_checksums(&paths))
            .map_err(|e| eprintln!("lan: no checksums: {e}"))
            .ok();
        if let Ok(mut crcs) = BUILD_CRCS.lock() {
            *crcs = self.lan.crcs;
        }
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        self.lan.lobby = Layout::load(fs, images, text, b"Window\\Menus\\LanLobbyMenu.wnd");
        self.lan.options = Layout::load(fs, images, text, b"Window\\Menus\\LanGameOptionsMenu.wnd");
        self.lan.direct =
            Layout::load(fs, images, text, b"Window\\Menus\\NetworkDirectConnect.wnd");
        self.lan.cache = Some(LanMapCache::load(fs));
        if let (Some(src), Some(dst)) = (&self.options, &mut self.lan.options) {
            let mut names = vec!["ComboBoxStartingCash".to_owned()];
            for slot in 0..MAX_SLOTS {
                names.push(format!("ComboBoxPlayerTemplate{slot}"));
                names.push(format!("ComboBoxTeam{slot}"));
            }
            for name in names {
                let Some(i) = src.find(&name) else { continue };
                let (items, data) = (src.state[i].items.clone(), src.state[i].item_data.clone());
                if let Some(s) = dst.state_of(&name) {
                    s.items = items;
                    s.item_data = data;
                }
            }
        }
    }

    /// The lobby's configuration: the command line's address, the skirmish
    /// screen's choices as the preferences, and the name: `--lan-name`,
    /// else `LANPreferences::getUserName` (`Network.ini`'s `UserName`, else
    /// the machine name), else the login name.
    fn lan_config(&self) -> LanConfig {
        let args = lan_args();
        let login = login_name();
        let name = args
            .name
            .clone()
            .or_else(preferred_lan_name)
            .or_else(crate::play::machine_name)
            .unwrap_or_else(|| login.clone());
        let wide =
            |label: &str, fallback: &str| self.fetch_or(label, fallback).encode_utf16().collect();
        let defaults = LanConfig::default();
        let (exe_crc, ini_crc) = self.lan.crcs.unwrap_or((0, 0));
        let mut game = GameInfoConfig {
            labels: SlotLabels {
                open: wide("GUI:Open", "Open"),
                easy_ai: wide("GUI:EasyAI", "Easy Army"),
                medium_ai: wide("GUI:MediumAI", "Medium Army"),
                brutal_ai: wide("GUI:HardAI", "Hard Army"),
                closed: wide("GUI:Closed", "Closed"),
            },
            ..GameInfoConfig::default()
        };
        if !self.colour_names.is_empty() {
            game.limits.num_colors = self.colour_names.len() as i32;
        }
        LanConfig {
            local_ip: args.ip,
            bind_ip: if args.loopback {
                None
            } else {
                defaults.bind_ip
            },
            broadcast_addrs: if args.no_broadcast {
                Vec::new()
            } else if args.loopback {
                (1..=8).map(|n| 0x7F00_0000 | n).collect()
            } else {
                defaults.broadcast_addrs.clone()
            },
            user_name: login.into_bytes(),
            host_name: crate::play::machine_name()
                .unwrap_or_else(|| "unknown".to_owned())
                .into_bytes(),
            exe_crc,
            ini_crc,
            prefs: self.lan_preferences(name, &defaults.prefs),
            game,
            ..defaults
        }
    }

    /// `LANPreferences`' faction, colour, map, cash and superweapon limit
    /// (`getPreferredFaction` and the rest, each checked as retail checks
    /// it), else the skirmish screen's choices.
    fn lan_preferences(&self, name: String, defaults: &LanPreferences) -> LanPreferences {
        let saved = lan_prefs::LanSettings::read(&lan_direct::read_prefs());
        let template = saved
            .player_template
            .filter(|&t| t == -1 || self.sides.iter().any(|(i, _)| *i == t))
            .unwrap_or(self.slots[0].player_template);
        let color = saved
            .color
            .filter(|&c| c == -1 || (0..self.colour_names.len() as i32).contains(&c))
            .unwrap_or(self.slots[0].color);
        let map = saved
            .map
            .map(|m| m.to_ascii_lowercase())
            .filter(|m| self.maps.iter().any(|e| e.file.eq_ignore_ascii_case(m)))
            .map(String::into_bytes)
            .or_else(|| {
                self.maps
                    .get(self.map)
                    .map(|m| m.file.to_ascii_lowercase().into_bytes())
            })
            .unwrap_or_else(|| defaults.map.clone());
        let cash = saved
            .starting_cash
            .filter(|c| self.cash.contains(c))
            .unwrap_or_else(|| self.cash.get(self.cash_choice).copied().unwrap_or(10000));
        LanPreferences {
            user_name: name.encode_utf16().collect(),
            player_template: template,
            color,
            map,
            starting_cash: cash,
            superweapon_restricted: saved
                .superweapon_restricted
                .unwrap_or(self.superweapons_limited),
        }
    }

    /// Not in retail: `--lan-retail`, else the saved `/profile` choice.
    fn lan_retail_profile() -> (bool, &'static str) {
        if lan_args().retail {
            return (true, "--lan-retail");
        }
        let saved = lan_prefs::LanSettings::read(&lan_direct::read_prefs()).retail_profile;
        (saved == Some(true), "saved; /profile enhanced changes it")
    }

    /// Not in retail: `/profile retail|enhanced` in the lobby picks the
    /// network profile this viewer offers and saves it.
    fn lan_profile_command(&mut self, choice: &str) {
        let retail = match choice.trim().to_ascii_lowercase().as_str() {
            "retail" => true,
            "enhanced" => false,
            _ => {
                let (retail, _) = Self::lan_retail_profile();
                let now = if retail { "Retail" } else { "Enhanced" };
                self.lan_chat(
                    format!("Network profile: {now}. Type /profile retail or /profile enhanced."),
                    SYSTEM_COLOUR,
                );
                return;
            }
        };
        let in_lobby = self.screen == Screen::Lan(LanScreen::Lobby);
        let Some(api) = self.lan.api.as_mut().filter(|_| in_lobby) else {
            self.lan_chat(
                "Change the profile in the lobby, before joining or hosting.".to_owned(),
                ERROR_COLOUR,
            );
            return;
        };
        api.set_capabilities(if retail {
            Capabilities::default()
        } else {
            Capabilities::LOCAL
        });
        let mut prefs = lan_direct::read_prefs();
        lan_prefs::LanSettings::save_profile(&mut prefs, retail);
        lan_direct::write_prefs(&prefs);
        let line = if retail {
            "Network profile: Retail from now on (no rejoin), saved."
        } else {
            "Network profile: Enhanced with rejoin from now on, when every player runs Iron \
             Dunes; saved."
        };
        self.lan_chat(line.to_owned(), SYSTEM_COLOUR);
    }

    /// `OnGameStart` (`starting`) and `OnPlayerLeave`: the game's settings
    /// go to `Network.ini` ([`lan_prefs`]).
    fn lan_save_game_settings(&self, starting: bool) {
        let Some(game) = self.lan.api.as_ref().and_then(LanApi::my_game) else {
            return;
        };
        let Ok(local) = usize::try_from(game.local_slot_num()) else {
            return;
        };
        let info = &game.info;
        let host = game.am_i_host().then_some((
            info.map.as_slice(),
            info.starting_cash,
            info.superweapon_restriction > 0,
        ));
        let mut prefs = lan_direct::read_prefs();
        lan_prefs::LanSettings::save_game(&mut prefs, &info.slots, local, host, starting);
        lan_direct::write_prefs(&prefs);
    }

    /// Not in retail: a game we host gets the saved computer and closed
    /// slots back, on the slots the map left open.
    fn lan_restore_slots(&mut self) {
        let saved = lan_prefs::LanSettings::read(&lan_direct::read_prefs()).slots;
        let now = now_ms();
        let Some(api) = self.lan.api.as_mut().filter(|a| a.am_i_host()) else {
            return;
        };
        for (i, slot) in saved {
            let open = api
                .my_game()
                .is_some_and(|g| g.slot(i).state == SlotState::Open);
            if !open || slot.state == SlotState::Open {
                continue;
            }
            api.select_slot_state(i, slot.state, now);
            if slot.state != SlotState::Closed {
                api.select_player_template(i, slot.player_template, now);
                api.select_color(i, slot.color, now);
                api.select_team(i, slot.team, now);
            }
        }
    }

    /// `ButtonNetwork`: `TheLAN` is made and the lobby comes up
    /// (`LanLobbyMenuInit`).
    fn open_lan_lobby(&mut self) {
        self.lan_load();
        let mut config = self.lan_config();
        let address_line = if config.local_ip == 0 {
            let (ip, fallback) = choose_local_ip(probe_local_ip);
            config.local_ip = u32::from(ip);
            if fallback {
                (
                    format!("No LAN address found; using {ip}. Pass --lan-ip A.B.C.D."),
                    ERROR_COLOUR,
                )
            } else {
                (format!("Your LAN address: {ip}"), SYSTEM_COLOUR)
            }
        } else {
            let ip = std::net::Ipv4Addr::from(config.local_ip);
            (format!("Your LAN address: {ip} (--lan-ip)"), SYSTEM_COLOUR)
        };
        let cache = self
            .lan
            .cache
            .clone()
            .map(|c| Box::new(c) as Box<dyn MapCache>);
        let mut api = LanApi::new(config, cache);
        let (retail, why) = Self::lan_retail_profile();
        if retail {
            api.set_capabilities(Capabilities::default());
        }
        // `LanLobbyMenuInit`: the box shows the preferred name, cut to
        // `g_lanPlayerNameLength`, and `open_lobby` requests it.
        let mut default_name = api.config().prefs.user_name.clone();
        default_name.truncate(LAN_PLAYER_NAME_LENGTH);
        match api.open_lobby(now_ms()) {
            Ok(()) => {
                self.lan.name_entry = ChatEntry::with_max_len(LAN_PLAYER_NAME_LENGTH);
                self.lan
                    .name_entry
                    .set_text(&String::from_utf16_lossy(&default_name));
                self.lan.default_name = default_name;
                self.lan.name_focus = false;
                self.lan.name_edited = false;
                self.lan.lobby_since = Some(Instant::now());
                self.lan.no_host_told = false;
                self.lan.api = Some(api);
                self.lan.chat.clear();
                self.lan.profile_line = None;
                eprintln!("lan: {}", address_line.0);
                self.lan_chat(address_line.0, address_line.1);
                let profile = if retail {
                    format!("Network profile: Retail ({why}; no rejoin).")
                } else {
                    "Network profile: Enhanced with rejoin when every player runs Iron Dunes, \
                     else Retail (/profile retail changes it)."
                        .to_owned()
                };
                self.lan_chat(profile, SYSTEM_COLOUR);
                let files = LAST_GAME_FILES
                    .lock()
                    .map(|mut f| std::mem::take(&mut *f))
                    .unwrap_or_default();
                for (line, colour) in files {
                    self.lan_chat(line, colour);
                }
                self.lan_offer_rejoin();
                self.lan.selected_game = None;
                for layout in [&mut self.lan.lobby, &mut self.lan.options]
                    .into_iter()
                    .flatten()
                {
                    layout.open = None;
                }
                self.screen = Screen::Lan(LanScreen::Lobby);
            }
            Err(e) => {
                self.message = Some(format!("LAN\nThe lobby could not open its socket: {e}"));
            }
        }
    }

    /// The lobby's back: `delete TheLAN` (whose `reset` says goodbye) and
    /// the main menu.
    fn leave_lan(&mut self) {
        if self.screen == Screen::Lan(LanScreen::Lobby) {
            self.lan_lobby_shutdown();
        }
        if let Some(mut api) = self.lan.api.take() {
            api.reset();
        }
        self.screen = Screen::Main { single: false };
    }

    /// Not in retail: a record of a game this viewer died in, still
    /// recent and played with rejoin, is offered in the lobby.
    fn lan_offer_rejoin(&mut self) {
        let record = lan_rejoin::record_path()
            .and_then(|path| lan_rejoin::RejoinRecord::load(&path))
            .filter(|r| r.start.capabilities.has(CAP_REJOIN))
            .filter(|r| r.is_recent(lan_rejoin::unix_now()));
        if let Some(record) = &record {
            let line = format!(
                "Your last game (against {}) is still running: press Rejoin to return to it.",
                record.opponents()
            );
            eprintln!("lan: {line}");
            self.lan_chat(line, SYSTEM_COLOUR);
        }
        self.lan.rejoin = record;
    }

    /// "Rejoin last game": the shell starts the recorded game as a rejoin
    /// ([`run_lan`] then calls `rejoin_lan_game_with`). The lobby closes as
    /// for a start.
    fn lan_rejoin(&mut self) -> Option<Action> {
        let record = self.lan.rejoin.take()?;
        eprintln!(
            "lan: rejoining the game of seed {} in slot {}",
            record.start.seed, record.start.local_slot
        );
        REJOIN_PENDING.store(true, Ordering::SeqCst);
        Some(self.lan_start(Box::new(record.start)))
    }

    /// A rejoin that failed before its game began: the lobby again, with
    /// the reason.
    fn lan_rejoin_failed(&mut self) -> bool {
        let Some(reason) = REJOIN_FAILED.lock().ok().and_then(|mut f| f.take()) else {
            return false;
        };
        self.starting = false;
        self.lan.auto.rejoin_failed();
        self.open_lan_lobby();
        let line = format!("Rejoin failed: {reason}");
        self.lan_chat(line.clone(), ERROR_COLOUR);
        self.message = Some(format!("LAN\n{line}"));
        true
    }

    /// `LanLobbyMenuShutdown`'s preferences: the name box goes to
    /// `Network.ini`. Deviation: only once the box was edited, so a name
    /// from `--lan-name` (scripted runs) is never written.
    fn lan_lobby_shutdown(&mut self) {
        self.lan.name_focus = false;
        if !std::mem::take(&mut self.lan.name_edited) {
            return;
        }
        let name = self.lan.name_entry.text().to_owned();
        match save_lan_name(&name) {
            Ok(()) => eprintln!("lan: saved the lobby name {name:?}"),
            Err(e) => eprintln!("lan: the lobby name was not saved: {e}"),
        }
    }

    /// `GEM_UPDATE_TEXT` on `TextEntryPlayerName`: the box's text is
    /// cleaned ([`sanitize_lobby_name`]) and put back, and the lobby
    /// announces it (`RequestSetName`), or `defaultName` for an empty box.
    fn lan_name_changed(&mut self) {
        let name = sanitize_lobby_name(self.lan.name_entry.text());
        self.lan.name_entry.set_text(&name);
        self.lan.name_edited = true;
        let wide: Vec<u16> = if name.is_empty() {
            self.lan.default_name.clone()
        } else {
            name.encode_utf16().collect()
        };
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        api.request_set_name(&wide, now_ms());
        let events = api.take_events();
        self.lan_events(events);
    }

    /// Not in retail: the LAN doctor's checks
    /// ([`iron_dunes_tools::lan_doctor`]) as lines in the lobby's chat,
    /// with what this lobby has heard. The lobby holds UDP 8086, so the
    /// broadcast probes are left to `iron-dunes-tools lan-doctor`.
    fn lan_doctor(&mut self) {
        use iron_dunes_tools::lan_doctor::{run, DoctorOptions, Level};
        let Some(api) = &self.lan.api else { return };
        let local = api.local_ip();
        let options = DoctorOptions {
            lobby_port: api.config().lobby_port,
            lobby_open: true,
            advertised: Some(std::net::Ipv4Addr::from(local)),
            ..DoctorOptions::default()
        };
        let others = api.lobby_players().iter().filter(|p| p.ip != local).count();
        let games = api.games().count();
        let broadcasts = api.config().broadcast_addrs.len();
        let report = run(&options);
        self.lan_chat("LAN doctor:".to_owned(), SYSTEM_COLOUR);
        for finding in &report.findings {
            let colour = match finding.level {
                Level::Warn | Level::Fail => ERROR_COLOUR,
                Level::Ok | Level::Info => SYSTEM_COLOUR,
            };
            eprintln!("lan doctor: [{}] {}", finding.level, finding.text);
            self.lan_chat(finding.text.clone(), colour);
        }
        let heard = if broadcasts == 0 {
            "This lobby sends no broadcasts (--lan-no-broadcast): use Direct Connect.".to_owned()
        } else if others == 0 && games == 0 {
            "This lobby has heard no other player: broadcast from them does not arrive. \
             For the full probe, close the lobby and run iron-dunes-tools lan-doctor."
                .to_owned()
        } else {
            format!("This lobby has heard {others} other players and {games} games.")
        };
        eprintln!("lan doctor: {heard}");
        self.lan_chat(heard, SYSTEM_COLOUR);
    }

    /// Not in retail: [`NO_HOST_HINT_AFTER`] in the lobby with no game
    /// and no other player heard suggests the doctor and direct connect,
    /// once per lobby.
    fn lan_no_host_hint(&mut self) {
        if self.lan.no_host_told || self.screen != Screen::Lan(LanScreen::Lobby) {
            return;
        }
        let Some(api) = &self.lan.api else { return };
        if !self
            .lan
            .lobby_since
            .is_some_and(|t| t.elapsed() >= NO_HOST_HINT_AFTER)
        {
            return;
        }
        let local = api.local_ip();
        if api.games().count() > 0 || api.lobby_players().iter().any(|p| p.ip != local) {
            return;
        }
        self.lan.no_host_told = true;
        for line in no_host_lines() {
            eprintln!("lan: {line}");
            self.lan_chat(line, ERROR_COLOUR);
        }
    }

    fn lan_chat(&mut self, line: String, colour: [u8; 4]) {
        self.lan.chat.push((line, colour));
        let excess = self.lan.chat.len().saturating_sub(CHAT_LINES);
        self.lan.chat.drain(..excess);
    }

    /// The shell tick: `TheLAN->update()` and its callbacks' work.
    pub fn lan_tick(&mut self) -> Option<Action> {
        if self.starting && self.lan_rejoin_failed() {
            return None;
        }
        if !self.in_lan() || self.starting {
            return None;
        }
        if let Some(action) = self.lan_auto_step() {
            return Some(action);
        }
        if self.starting {
            return None;
        }
        let events = self.lan.api.as_mut()?.update(now_ms());
        let action = self.lan_events(events);
        self.lan_no_host_hint();
        self.lan_profile_line();
        self.sync();
        action
    }

    /// Not in retail: the game options' chat says which network profile
    /// the game will play, each time that changes. The host knows every
    /// joiner's capabilities (`LanApi::request_game_start` combines them);
    /// a joiner learns the host's choice only with the start.
    fn lan_profile_line(&mut self) {
        let Some(api) = &self.lan.api else { return };
        let Some(game) = api.my_game().filter(|_| !api.in_lobby()) else {
            self.lan.profile_line = None;
            return;
        };
        let line = if api.am_i_host() {
            let mut shared = api.capabilities().0;
            for slot in 1..MAX_SLOTS {
                if game.slot(slot).is_human() {
                    shared &= game.lan_slots[slot].capabilities;
                }
            }
            profile_text(Capabilities(shared))
        } else if api.capabilities().has(CAP_ENHANCED_NET) {
            "Network profile: Enhanced if the host's players all run Iron Dunes.".to_owned()
        } else {
            profile_text(api.capabilities())
        };
        if self.lan.profile_line.as_deref() != Some(line.as_str()) {
            self.lan.profile_line = Some(line.clone());
            self.lan_chat(line, SYSTEM_COLOUR);
        }
    }

    /// The `On*` callbacks' GUI work.
    fn lan_events(&mut self, events: Vec<LanEvent>) -> Option<Action> {
        let mut action = None;
        let mut restore_slots = false;
        for event in events {
            match event {
                LanEvent::MenuChange { menu } => {
                    if self.screen == Screen::Lan(LanScreen::Lobby) && menu != LanMenu::Lobby {
                        self.lan_lobby_shutdown();
                    }
                    // `LanGameOptionsMenuInit` has applied the saved
                    // settings to a game we host; the saved slots follow.
                    restore_slots |= menu == LanMenu::GameOptions
                        && self.lan.api.as_ref().is_some_and(LanApi::am_i_host);
                    self.screen = Screen::Lan(match menu {
                        LanMenu::Lobby => LanScreen::Lobby,
                        LanMenu::GameOptions => LanScreen::GameOptions,
                    });
                    self.lan.selected_game = None;
                    // Each menu's init empties its `TextEntryChat`.
                    self.lan.entry.clear();
                }
                LanEvent::GameCreate { result } if result != ReturnType::Ok => {
                    let text = self.return_text(result);
                    self.lan_chat(text, ERROR_COLOUR);
                }
                LanEvent::GameJoin { result }
                    if result != ReturnType::Ok && result != ReturnType::Busy =>
                {
                    let title = self.fetch_or("LAN:JoinFailed", "Unable to join game");
                    let body = self.return_text(result);
                    self.lan_chat(body.clone(), ERROR_COLOUR);
                    self.message = Some(format!("{title}\n{body}"));
                }
                LanEvent::HostLeave => {
                    let text = self.fetch_or("LAN:HostLeft", "The host has left the game.");
                    self.lan_chat(text, ERROR_COLOUR);
                }
                LanEvent::PlayerJoin { name, .. } => {
                    let name = String::from_utf16_lossy(&name);
                    self.lan_chat(format!("{name} joined the game."), SYSTEM_COLOUR);
                }
                LanEvent::PlayerLeave { name } => {
                    let name = String::from_utf16_lossy(&name);
                    self.lan_chat(format!("{name} left the game."), SYSTEM_COLOUR);
                }
                LanEvent::Chat {
                    name,
                    ip,
                    message,
                    chat_type,
                } => {
                    let (name, message) = (
                        String::from_utf16_lossy(&name),
                        String::from_utf16_lossy(&message),
                    );
                    let line = chat_line(&name, &message, chat_type);
                    let local = self.lan.api.as_ref().map(LanApi::local_ip);
                    if Some(ip) != local {
                        lan_auto::lobby_chat_received(&line);
                    }
                    self.lan_chat(line, WHITE);
                }
                LanEvent::System(system) => {
                    let text = self.system_text(&system);
                    match system {
                        SystemMessage::ChecksumMismatch { .. } => {
                            self.message = Some(format!("LAN\n{text}"));
                        }
                        SystemMessage::JoinChecksumMismatch { .. } => {
                            // It follows the join's `GameJoin`: name the
                            // checksum in that message box.
                            let title = self.fetch_or("LAN:JoinFailed", "Unable to join game");
                            eprintln!("lan: {text}");
                            self.message = Some(format!("{title}\n{text}"));
                        }
                        _ => {}
                    }
                    self.lan_chat(text, SYSTEM_COLOUR);
                }
                LanEvent::SocketError => {
                    self.leave_lan();
                    self.message = Some("LAN\nThe lobby's network socket failed.".to_owned());
                }
                LanEvent::GameStart(start) => action = Some(self.lan_start(start)),
                _ => {}
            }
        }
        if restore_slots && action.is_none() {
            self.lan_restore_slots();
            if let Some(events) = self.lan.api.as_mut().map(LanApi::take_events) {
                action = self.lan_events(events);
            }
        }
        action
    }

    /// `getErrorStringFromReturnType`.
    fn return_text(&self, result: ReturnType) -> String {
        let (label, fallback) = match result {
            ReturnType::Ok => ("LAN:OK", "OK"),
            ReturnType::Timeout => ("LAN:ErrorTimeout", "The request timed out."),
            ReturnType::GameFull => ("LAN:ErrorGameFull", "The game is full."),
            ReturnType::DuplicateName => (
                "LAN:ErrorDuplicateName",
                "Someone in the game has your name.",
            ),
            ReturnType::CrcMismatch => (
                "LAN:ErrorCRCMismatch",
                "Your game version or data does not match the host's.",
            ),
            ReturnType::GameStarted => ("LAN:ErrorGameStarted", "The game has started."),
            ReturnType::GameExists => ("LAN:ErrorGameExists", "That game already exists."),
            ReturnType::GameGone => ("LAN:ErrorGameGone", "The game is gone."),
            ReturnType::Busy => ("LAN:ErrorBusy", "Busy; try again."),
            ReturnType::SerialDupe => ("WOL:ChatErrorSerialDup", "Duplicate serial."),
            ReturnType::Unknown => ("LAN:ErrorUnknown", "Unknown error."),
        };
        let text = self.fetch_or(label, fallback);
        if result == ReturnType::CrcMismatch {
            // Name the cause plainly: the label's text is vague.
            format!("{text} (build or game data checksum mismatch)")
        } else {
            text
        }
    }

    /// The system texts the callbacks fetch.
    fn system_text(&self, system: &SystemMessage) -> String {
        let wide = |name: &[u16]| String::from_utf16_lossy(name);
        let text = |label: &str, fallback: &str| self.fetch_or(label, fallback);
        match system {
            SystemMessage::HostNotResponding => {
                text("LAN:HostNotResponding", "The host is not responding.")
            }
            SystemMessage::PlayerDropped { name } => format_text(
                &text("LAN:PlayerDropped", "%ls has been dropped."),
                Some(&wide(name)),
                None,
            ),
            SystemMessage::HostWantsToStart => {
                text("GUI:HostWantsToStart", "The host wants to start the game.")
            }
            SystemMessage::PlayerNoMap {
                name,
                will_transfer,
            } => {
                let (label, fallback) = if *will_transfer {
                    (
                        "GUI:PlayerNoMapWillTransfer",
                        "%ls does not have the map; it will be sent.",
                    )
                } else {
                    ("GUI:PlayerNoMap", "%ls does not have the map.")
                };
                format_text(&text(label, fallback), Some(&wide(name)), None)
            }
            SystemMessage::LocalPlayerNoMap { will_transfer } => {
                if *will_transfer {
                    text(
                        "GUI:LocalPlayerNoMapWillTransfer",
                        "You do not have the map; it will be sent.",
                    )
                } else {
                    text("GUI:LocalPlayerNoMap", "You do not have the map.")
                }
            }
            SystemMessage::GameStartTimer { seconds } => {
                let (label, fallback) = if *seconds == 1 {
                    (
                        "LAN:GameStartTimerSingular",
                        "The game starts in %d second.",
                    )
                } else {
                    ("LAN:GameStartTimerPlural", "The game starts in %d seconds.")
                };
                format_text(&text(label, fallback), None, Some(*seconds))
            }
            SystemMessage::CouldNotTransferMap => {
                text("GUI:CouldNotTransferMap", "The map could not be sent.")
            }
            SystemMessage::TooManyPlayers { max } => format_text(
                &text("LAN:TooManyPlayers", "This map holds only %d players."),
                None,
                Some(*max),
            ),
            SystemMessage::NeedHumanPlayers => {
                text("GUI:NeedHumanPlayers", "The game needs a human player.")
            }
            SystemMessage::NeedMorePlayers { count } => format_text(
                &text("LAN:NeedMorePlayers", "Not enough players (%d)."),
                None,
                Some(*count),
            ),
            SystemMessage::NeedMoreTeams => text("LAN:NeedMoreTeams", "The game needs more teams."),
            SystemMessage::SandboxMode => text("GUI:SandboxMode", "Sandbox mode."),
            SystemMessage::NotifiedStartIntent => text(
                "GUI:NotifiedStartIntent",
                "The other players have been told you want to start.",
            ),
            SystemMessage::ChecksumMismatch { name } => format!(
                "{}'s build or game data checksum does not match yours; the game cannot start.",
                wide(name)
            ),
            SystemMessage::JoinChecksumMismatch { build, content } => {
                join_checksum_text(*build, *content)
            }
        }
    }

    /// `OnGameStart`: the shell's start, with the game network's
    /// parameters. The lobby closes; the network takes over.
    fn lan_start(&mut self, start: Box<LanGameStart>) -> Action {
        self.lan_save_game_settings(true);
        self.lan.api = None;
        self.starting = true;
        self.multiplayer_load_screen(&start.game, start.local_slot.max(0) as usize);
        let choice = Choice {
            game: SkirmishGame {
                game_info: start.game.clone(),
                local_slot: start.local_slot.max(0) as usize,
            },
            fps: self.default_fps.max(15) as u32,
            campaign: None,
            lan: Some(start),
        };
        Action::Start(Box::new(choice))
    }

    /// A push button or list row of a LAN screen (`GBM_SELECTED`,
    /// `GLM_SELECTED`).
    pub(super) fn lan_click(
        &mut self,
        screen: LanScreen,
        name: &str,
        row: Option<usize>,
    ) -> Option<Action> {
        let now = now_ms();
        match (screen, name) {
            (LanScreen::Multi, "ButtonNetwork") => {
                self.open_lan_lobby();
                return None;
            }
            (LanScreen::Multi, "ButtonMultiBack") => {
                self.screen = Screen::Main { single: false };
                return None;
            }
            (LanScreen::Lobby, "ButtonBack") => {
                self.leave_lan();
                return None;
            }
            (LanScreen::Lobby, "ListboxGames") => {
                self.lan.selected_game = row;
                return None;
            }
            (LanScreen::Lobby, "ButtonJoin") => {
                let api = self.lan.api.as_mut()?;
                let game = self
                    .lan
                    .selected_game
                    .and_then(|r| api.lookup_game_by_list_offset(r as i32));
                match game {
                    Some(id) => api.request_game_join(Some(id), 0, now),
                    None => {
                        let text = self.fetch_or("LAN:ErrorNoGameSelected", "No game selected.");
                        self.lan_chat(text, ERROR_COLOUR);
                    }
                }
            }
            (LanScreen::Lobby, REJOIN_BUTTON) => {
                if self.lan.rejoin.is_some() {
                    return self.lan_rejoin();
                }
                self.lan_lobby_shutdown();
                self.open_direct_connect();
                return None;
            }
            (LanScreen::DirectConnect, name) => return self.direct_click(name),
            (LanScreen::Lobby, "TextEntryPlayerName") => {
                self.lan.name_focus = true;
                return None;
            }
            (LanScreen::Lobby, "TextEntryChat") => {
                self.lan.name_focus = false;
                return None;
            }
            (LanScreen::Lobby, "ButtonClear") => {
                // The box emptied, then `GEM_UPDATE_TEXT` for it.
                self.lan.name_entry.clear();
                self.lan_name_changed();
                return None;
            }
            (LanScreen::Lobby, "ButtonHost") => {
                self.lan.api.as_mut()?.request_game_create(&[], false, now);
            }
            (LanScreen::GameOptions, "ButtonBack") => {
                self.lan_save_game_settings(false);
                self.lan.api.as_mut()?.request_game_leave(now);
            }
            (LanScreen::GameOptions, "ButtonStart") => {
                let api = self.lan.api.as_mut()?;
                if api.am_i_host() {
                    api.start_pressed(now);
                } else {
                    api.request_accept();
                }
            }
            (LanScreen::Lobby | LanScreen::GameOptions, "ButtonEmote") => {
                self.lan_send_chat(ChatType::Emote);
                return None;
            }
            (LanScreen::GameOptions, "ButtonSelectMap") => {
                // Only the host has the map select (the button is disabled
                // for the others).
                if !self.lan.api.as_ref()?.am_i_host() {
                    return None;
                }
                self.map_before = self.map;
                self.screen = Screen::Lan(LanScreen::MapSelect);
                self.open_map_list();
                return None;
            }
            (LanScreen::GameOptions, "CheckboxLimitSuperweapons") => {
                // `GBM_SELECTED` toggles the box, then
                // `handleLimitSuperweaponsClick`; only the host's is enabled.
                let api = self.lan.api.as_mut()?;
                let limited = api.my_game()?.info.superweapon_restriction != 0;
                if !api.am_i_host() {
                    return None;
                }
                api.select_superweapon_restriction(!limited, now);
            }
            (LanScreen::GameOptions, spot) if spot.starts_with("ButtonMapStartPosition") => {
                let position = spot["ButtonMapStartPosition".len()..].parse::<i32>().ok()?;
                self.lan_start_spot(position, false);
            }
            (LanScreen::MapSelect, "ListboxMap") => {
                // `GLM_SELECTED`: the preview follows the selection.
                self.map_row_selected(row);
                return None;
            }
            (LanScreen::MapSelect, "RadioButtonSystemMaps") => {
                self.show_map_dir(false);
                return None;
            }
            (LanScreen::MapSelect, "RadioButtonUserMaps") => {
                self.show_map_dir(true);
                return None;
            }
            (LanScreen::MapSelect, "ButtonOK") => self.lan_accept_map(),
            (LanScreen::MapSelect, "ButtonBack") => {
                self.map = self.map_before;
                self.screen = Screen::Lan(LanScreen::GameOptions);
                return None;
            }
            _ => return None,
        }
        let events = self.lan.api.as_mut().map(LanApi::take_events)?;
        self.lan_events(events)
    }

    /// `GCM_SELECTED` on the game options: `handleColorSelection`,
    /// `handlePlayerTemplateSelection` and `handleTeamSelection`.
    pub(super) fn lan_combo_selected(&mut self, name: &str, item: usize, value: Option<i32>) {
        if self.screen == Screen::Lan(LanScreen::DirectConnect) {
            if name == "ComboboxRemoteIP" {
                self.direct_combo_selected(item);
            }
            return;
        }
        let value = value.unwrap_or(item as i32);
        let slot_of = |prefix: &str| {
            name.strip_prefix(prefix)
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|&n| n < MAX_SLOTS)
        };
        let now = now_ms();
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        if name == "ComboBoxStartingCash" {
            // `handleStartingCashSelection`: the row's item data is the
            // amount. Only the host's box is enabled.
            if api.am_i_host() {
                api.select_starting_cash(value.max(0) as u32, now);
            }
        } else if let Some(i) = slot_of("ComboBoxPlayerTemplate") {
            // `handlePlayerTemplateSelection`: becoming or ceasing to be an
            // observer first sets the colour and team boxes to their first
            // row (random), whose `GCM_SELECTED` runs
            // `handleColorSelection` and `handleTeamSelection`.
            let old = api.my_game().map(|g| g.slot(i).player_template);
            if old.is_some_and(|old| old != value)
                && (old == Some(PLAYERTEMPLATE_OBSERVER) || value == PLAYERTEMPLATE_OBSERVER)
            {
                api.select_color(i, -1, now);
                api.select_team(i, -1, now);
            }
            api.select_player_template(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxColor") {
            api.select_color(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxTeam") {
            api.select_team(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxPlayer") {
            if let Some(state) = SLOT_CHOICES.get(value as usize) {
                api.select_slot_state(i, *state, now);
            }
        }
        let events = api.take_events();
        self.lan_events(events);
    }

    /// A start spot's button on the game options (`GBM_SELECTED`, or with
    /// `right` `GBM_SELECTED_RIGHT`): the spot's holder, when it is ours or
    /// (for the host) a computer, gives it up, a left click passing it on
    /// to the next such player still without one; an empty spot goes to the
    /// first player without one (`getNextSelectablePlayer`), else ours
    /// (`getFirstSelectablePlayer`).
    pub(super) fn lan_start_spot(&mut self, position: i32, right: bool) {
        let now = now_ms();
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        let Some(game) = api.my_game() else { return };
        let local = game.local_slot_num();
        let host = game.am_i_host();
        let mine = |j: usize| j as i32 == local || (host && game.slot(j).is_ai());
        let next_selectable = |start: usize| {
            if !host {
                return None;
            }
            (start..MAX_SLOTS).find(|&j| {
                let slot = game.slot(j);
                slot.start_pos == -1
                    && ((j as i32 == local && slot.player_template != PLAYERTEMPLATE_OBSERVER)
                        || slot.is_ai())
            })
        };
        let first_selectable = || {
            let observer = usize::try_from(local)
                .is_ok_and(|l| game.slot(l).player_template == PLAYERTEMPLATE_OBSERVER);
            if !host || !observer {
                return usize::try_from(local).ok();
            }
            (0..MAX_SLOTS)
                .find(|&i| game.slot(i).is_ai())
                .or(usize::try_from(local).ok())
        };
        // `handleStartPositionSelection` calls, decided before any runs.
        let mut moves = Vec::new();
        match (0..MAX_SLOTS).find(|&j| game.slot(j).start_pos == position) {
            Some(j) if mine(j) => {
                let next = (!right).then(|| next_selectable(j + 1)).flatten();
                moves.push((j, -1));
                if let Some(next) = next {
                    moves.push((next, position));
                }
            }
            Some(_) => {}
            None if !right => {
                if let Some(next) = next_selectable(0).or_else(first_selectable) {
                    moves.push((next, position));
                }
            }
            None => {}
        }
        for (slot, spot) in moves {
            api.select_start_position(slot, spot, now);
        }
        let events = api.take_events();
        self.lan_events(events);
    }

    /// The LAN map select's OK: the selected map goes to the game
    /// ([`LanApi::select_map`]) and the game options come back.
    fn lan_accept_map(&mut self) {
        self.screen = Screen::Lan(LanScreen::GameOptions);
        let Some(map) = self.maps.get(self.map) else {
            return;
        };
        let file = map.file.to_ascii_lowercase().into_bytes();
        if let Some(api) = self.lan.api.as_mut() {
            eprintln!("lan: map {}", String::from_utf8_lossy(&file));
            api.select_map(&file, now_ms());
        }
    }

    /// `GEM_EDIT_DONE` on `TextEntryChat` (or `ButtonEmote`): the line goes
    /// out as `RequestChat`, which echoes it here.
    fn lan_send_chat(&mut self, chat_type: ChatType) {
        let Some(line) = self.lan.entry.take_line() else {
            return;
        };
        // Not in retail: `/doctor` runs the LAN doctor and `/profile` picks
        // the network profile, instead of chatting.
        let text = String::from_utf16_lossy(&line);
        if text.eq_ignore_ascii_case("/doctor") {
            self.lan_doctor();
            return;
        }
        let lower = text.to_ascii_lowercase();
        if lower == "/profile" || lower.starts_with("/profile ") {
            self.lan_profile_command(&text["/profile".len()..]);
            return;
        }
        let Some(api) = self.lan.api.as_mut() else {
            return;
        };
        api.request_chat(&line, chat_type);
        let events = api.take_events();
        self.lan_events(events);
    }

    /// A key on a LAN lobby screen, whose `TextEntryChat` has the focus:
    /// `true` when the entry took it. Enter on an empty line and Escape are
    /// left to the screen ([`Setup::enter`], [`Setup::escape`]).
    pub fn lan_key(&mut self, key: &Key, text: Option<&str>) -> bool {
        if self.starting || self.message.is_some() {
            return false;
        }
        if !matches!(
            self.screen,
            Screen::Lan(LanScreen::Lobby | LanScreen::GameOptions | LanScreen::DirectConnect)
        ) || self.lan.api.is_none()
        {
            return false;
        }
        if self.screen == Screen::Lan(LanScreen::DirectConnect) {
            let took = self.direct_key(key, text);
            self.sync();
            return took;
        }
        if self.lan.name_focus && self.screen == Screen::Lan(LanScreen::Lobby) {
            return match entry_key(&mut self.lan.name_entry, key, text) {
                EntryKey::Edited => {
                    self.lan_name_changed();
                    self.sync();
                    true
                }
                // Enter leaves the box: the focus goes back to the chat
                // (retail's `GEM_EDIT_DONE` for the name is commented
                // out; every edit already announced the name).
                EntryKey::Done => {
                    self.lan.name_focus = false;
                    self.sync();
                    true
                }
                EntryKey::Cancel | EntryKey::Ignored => false,
            };
        }
        let empty = self.lan.entry.text().trim().is_empty();
        match entry_key(&mut self.lan.entry, key, text) {
            EntryKey::Edited => {
                self.sync();
                true
            }
            EntryKey::Done if !empty => {
                self.lan_send_chat(ChatType::Normal);
                self.sync();
                true
            }
            EntryKey::Done | EntryKey::Cancel | EntryKey::Ignored => false,
        }
    }

    /// Enter on a LAN screen: the map select's OK.
    pub(super) fn lan_enter(&mut self, screen: LanScreen) -> Option<Action> {
        if screen == LanScreen::MapSelect {
            self.lan_accept_map();
        }
        None
    }

    /// Escape on a LAN screen: its back button.
    pub(super) fn lan_escape(&mut self, screen: LanScreen) {
        match screen {
            LanScreen::Multi => self.screen = Screen::Main { single: false },
            LanScreen::Lobby => self.leave_lan(),
            LanScreen::DirectConnect => self.direct_back(),
            LanScreen::GameOptions => {
                if let Some(api) = self.lan.api.as_mut() {
                    api.request_game_leave(now_ms());
                }
            }
            LanScreen::MapSelect => {
                self.map = self.map_before;
                self.screen = Screen::Lan(LanScreen::GameOptions);
            }
        }
    }

    /// The LAN screens' gadgets from the lobby's state, and the main
    /// menu's multiplayer drop-down.
    pub(super) fn sync_lan(&mut self) {
        let multi = self.screen == Screen::Lan(LanScreen::Multi);
        if let Some(main) = &mut self.main {
            main.hide("MapBorder1", !multi);
            if multi {
                main.hide("MapBorder2", true);
            }
            if let Some(s) = main.state_of("ButtonOnline") {
                s.disabled = true;
            }
        }
        match self.screen {
            Screen::Lan(LanScreen::Lobby) => self.sync_lan_lobby(),
            Screen::Lan(LanScreen::GameOptions) => self.sync_lan_options(),
            Screen::Lan(LanScreen::DirectConnect) => self.sync_direct(),
            _ => {}
        }
    }

    fn sync_lan_lobby(&mut self) {
        let Some(api) = &self.lan.api else { return };
        let games: Vec<_> = api.games().map(|(_, g)| game_row(g)).collect();
        let players = player_rows(api.lobby_players());
        // The caret shows in whichever box has the focus.
        let (name, entry) = if self.lan.name_focus {
            (
                self.lan.name_entry.shown(),
                self.lan.entry.text().to_owned(),
            )
        } else {
            (
                self.lan.name_entry.text().to_owned(),
                self.lan.entry.shown(),
            )
        };
        let selected = self.lan.selected_game.filter(|&r| r < games.len());
        self.lan.selected_game = selected;
        let chat = self.lan.chat.clone();
        let rejoin = self.lan.rejoin.is_some();
        let Some(l) = &mut self.lan.lobby else { return };
        if let Some(s) = l.state_of("TextEntryChat") {
            s.text = Some(entry);
        }
        if let Some(s) = l.state_of(REJOIN_BUTTON) {
            // The layout's own label ("Direct Connect") unless a rejoin
            // is offered.
            s.disabled = false;
            s.text = rejoin.then(|| "Rejoin last game".to_owned());
        }
        if let Some(s) = l.state_of("ListboxGames") {
            s.items = games;
            s.selected = selected;
        }
        if let Some(s) = l.state_of("ListboxPlayers") {
            s.items = players;
        }
        if let Some(s) = l.state_of("TextEntryPlayerName") {
            s.text = Some(name);
        }
        set_chat(l, "ListboxChatWindowLanLobby", chat);
    }

    /// `lanUpdateSlotList` and `updateGameOptions`: the game's slots and
    /// options into the gadgets. The local slot's boxes, and the host's for
    /// a computer, take changes (`EnableAcceptControls`).
    fn sync_lan_options(&mut self) {
        let Some(game) = self.lan.api.as_ref().and_then(LanApi::my_game) else {
            return;
        };
        let slots = game.info.slots.clone();
        let local = game.local_slot_num();
        let host = game.am_i_host();
        let map_file = String::from_utf8_lossy(&game.info.map).into_owned();
        let cash = game.info.starting_cash as i32;
        let limited = game.info.superweapon_restriction != 0;
        // The game's map is the shell's, so its preview loads.
        if let Some(k) = self
            .maps
            .iter()
            .position(|m| m.file.eq_ignore_ascii_case(&map_file))
        {
            self.map = k;
        }
        let map: Option<MapEntry> = self
            .maps
            .get(self.map)
            .filter(|m| m.file.eq_ignore_ascii_case(&map_file))
            .cloned();
        let label = map.as_ref().map_or(map_file, |m| m.label.clone());
        let preview = self
            .preview
            .filter(|(m, _)| *m == self.map && map.is_some())
            .and_then(|(_, size)| size)
            .map(|_| ImageRef {
                texture: PREVIEW_TEXTURE,
                lo: [0.0, 0.0],
                hi: [1.0, 1.0],
            });
        let map_preview = self.map_preview(map.as_ref());
        // `PopulateColorComboBox` against the game's slots.
        let saved = std::mem::replace(&mut self.slots, slots.clone());
        let colours: Vec<_> = (0..MAX_SLOTS).map(|i| self.colour_items(i)).collect();
        self.slots = saved;
        let numbers: Vec<String> = (1..=MAX_SLOTS)
            .map(|n| self.fetch_or(&format!("NUMBER:{n}"), &n.to_string()))
            .collect();
        let start_text = if host {
            self.fetch_or("GUI:Start", "Start")
        } else {
            self.fetch_or("GUI:Accept", "Accept")
        };
        let chat = self.lan.chat.clone();
        let entry = self.lan.entry.shown();
        let observer_label = (self.fetch_or("GUI:Observer", "Observer"), WHITE);
        let slot_labels: Vec<(String, [u8; 4])> = [
            ("GUI:Open", "Open"),
            ("GUI:Closed", "Closed"),
            ("GUI:EasyAI", "Easy Army"),
            ("GUI:MediumAI", "Medium Army"),
            ("GUI:HardAI", "Hard Army"),
        ]
        .iter()
        .map(|(label, fallback)| (self.fetch_or(label, fallback), WHITE))
        .collect();
        let Some(o) = &mut self.lan.options else {
            return;
        };
        if let Some(s) = o.state_of("TextEntryChat") {
            s.text = Some(entry);
        }
        if let Some(s) = o.state_of("ButtonSelectMap") {
            s.disabled = !host;
        }
        for (i, slot) in slots.iter().enumerate() {
            let enabled = i as i32 == local || (host && slot.is_ai());
            let pick = |o: &mut Layout, name: &str, value: i32| {
                if let Some(s) = o.state_of(name) {
                    s.disabled = !enabled;
                    s.selected = s.item_data.iter().position(|&d| d == value);
                }
            };
            // `UpdateSlotList`: a human's name, else the state; the host
            // picks another slot's state from `SLOT_CHOICES`.
            if let Some(s) = o.state_of(&format!("ComboBoxPlayer{i}")) {
                let name = (String::from_utf16_lossy(&slot.name), WHITE);
                if host && i as i32 != local {
                    s.items = slot_labels.clone();
                    s.item_data = (0..SLOT_CHOICES.len() as i32).collect();
                    if slot.is_human() {
                        s.items.insert(0, name);
                        s.item_data.insert(0, SlotState::Player as i32);
                    }
                    s.selected = s.item_data.iter().position(|&d| d == slot.state as i32);
                    s.disabled = false;
                } else {
                    s.items = vec![name];
                    s.item_data = vec![slot.state as i32];
                    s.selected = Some(0);
                    s.disabled = true;
                }
            }
            if let Some(s) = o.state_of(&format!("ComboBoxColor{i}")) {
                (s.items, s.item_data) = colours[i].clone();
            }
            pick(o, &format!("ComboBoxColor{i}"), slot.color);
            // `PopulatePlayerTemplateComboBox(.., allowObservers)`: a human
            // slot's list ends with the observer, a computer's does not.
            if let Some(s) = o.state_of(&format!("ComboBoxPlayerTemplate{i}")) {
                let has = s.item_data.last() == Some(&PLAYERTEMPLATE_OBSERVER);
                if slot.is_ai() && has {
                    s.items.pop();
                    s.item_data.pop();
                } else if !slot.is_ai() && !has && !s.item_data.is_empty() {
                    s.items.push(observer_label.clone());
                    s.item_data.push(PLAYERTEMPLATE_OBSERVER);
                }
            }
            pick(
                o,
                &format!("ComboBoxPlayerTemplate{i}"),
                slot.player_template,
            );
            pick(o, &format!("ComboBoxTeam{i}"), slot.team_number);
            // An observer's colour and team stay random (`PopulateColorComboBox`
            // and `PopulateTeamComboBox` with `isObserver`).
            if slot.player_template == PLAYERTEMPLATE_OBSERVER {
                for name in [format!("ComboBoxColor{i}"), format!("ComboBoxTeam{i}")] {
                    if let Some(s) = o.state_of(&name) {
                        s.disabled = true;
                    }
                }
            }
            o.hide(
                &format!("ButtonAccept{i}"),
                !(slot.is_human() && slot.is_accepted),
            );
        }
        // `updateGameOptions`; only the host may touch them.
        if let Some(s) = o.state_of("ComboBoxStartingCash") {
            s.selected = s.item_data.iter().position(|&d| d == cash);
            s.disabled = !host;
        }
        if let Some(s) = o.state_of("CheckboxLimitSuperweapons") {
            s.checked = limited;
            s.disabled = !host;
        }
        if let Some(s) = o.state_of("TextEntryMapDisplay") {
            s.text = Some(label);
        }
        if let Some(s) = o.state_of("MapWindow") {
            s.picture = preview;
            s.map_preview = Some(map_preview.clone());
        }
        if let Some(s) = o.state_of("ButtonStart") {
            s.text = Some(start_text);
        }
        Setup::position_start_spots(o, map.as_ref(), "MapWindow");
        for i in 0..MAX_SLOTS {
            if let Some(s) = o.state_of(&format!("ButtonMapStartPosition{i}")) {
                s.text = Some(String::new());
            }
        }
        let players = map.as_ref().map_or(0, |m| m.players);
        for (i, slot) in slots.iter().enumerate() {
            if slot.start_pos >= 0
                && slot.start_pos < players
                && slot.player_template > PLAYERTEMPLATE_MIN
            {
                let name = format!("ButtonMapStartPosition{}", slot.start_pos);
                if let Some(s) = o.state_of(&name) {
                    s.text = Some(numbers[i].clone());
                }
            }
        }
        set_chat(o, "ListboxChatWindowLanGame", chat);
    }
}

/// The network profile and rejoin that `caps` give a game.
pub fn profile_text(caps: Capabilities) -> String {
    let profile = if caps.has(CAP_ENHANCED_NET) {
        "Enhanced"
    } else {
        "Retail"
    };
    let rejoin = if caps.has(CAP_REJOIN) {
        "rejoin on"
    } else {
        "no rejoin"
    };
    format!("Network profile: {profile} ({rejoin}).")
}

/// The chat window's lines, scrolled to the last.
fn set_chat(layout: &mut Layout, name: &str, lines: Vec<(String, [u8; 4])>) {
    let Some(i) = layout.find(name) else { return };
    let shown = layout.rows_shown(i, 800.0, 600.0).max(1);
    let s = &mut layout.state[i];
    s.scroll = lines.len().saturating_sub(shown);
    s.items = lines;
}

/// The desync of the LAN game running: the frame its CRCs disagreed on.
/// The logic thread sets it; the window draws [`draw_desync`] from it.
static DESYNC: Mutex<Option<u32>> = Mutex::new(None);

fn set_desync(frame: Option<u32>) {
    if let Ok(mut desync) = DESYNC.lock() {
        *desync = frame;
    }
}

/// Retail's `CRCMismatch.wnd` stand-in: a banner across the top of the
/// game while a desync has been detected.
pub fn draw_desync(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let Some(at) = DESYNC.lock().ok().and_then(|d| *d) else {
        return;
    };
    let scale = 2.0 * h / 800.0;
    let line = format!("DESYNC DETECTED AT FRAME {at}");
    let tw = crate::hud::HudFrame::text_width(&line, scale);
    let tall = 30.0 * scale;
    frame.rect(0.0, h * 0.12, w, tall, [0.4, 0.0, 0.0, 0.85]);
    frame.text(
        (w - tw) / 2.0,
        h * 0.12 + 18.0 * scale,
        scale,
        &line,
        [1.0, 1.0, 1.0, 1.0],
    );
}

/// The LAN game's drawing over the world: the desync banner, the
/// disconnect banner, the in-game chat and the network panel
/// ([`lan_overlay`]).
pub fn draw_overlay(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    draw_desync(frame, w, h);
    draw_net_status(frame, w, h);
    draw_game_chat(frame, w, h);
    lan_overlay::draw(frame, w, h);
    lan_overlay::draw_resync(frame, w, h);
}

/// Set when desync recovery replaced the logic: the game's client state
/// derived from the old logic (animations, effects, fog ghosts) is
/// rebuilt ([`take_resynced`]).
static RESYNCED: AtomicBool = AtomicBool::new(false);

/// Whether desync recovery replaced the logic since the last call.
pub fn take_resynced() -> bool {
    RESYNCED.swap(false, Ordering::SeqCst)
}

/// `InGameChatType`: who an in-game line goes to. (`INGAME_CHAT_PLAYERS`,
/// the line to oneself, has no key.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatScope {
    Everyone,
    Allies,
}

/// How long `TheInGameUI` shows a message.
const GAME_CHAT_SHOWN: std::time::Duration = std::time::Duration::from_secs(10);
/// The most chat lines shown at once.
const GAME_CHAT_LINES: usize = 6;

/// The in-game chat of the LAN game running. The window thread types into
/// it and draws it; the logic thread sends what was typed through the
/// game's `Network` and adds what arrives.
#[derive(Debug)]
struct GameChat {
    /// A LAN game is running.
    active: bool,
    /// `InGameChat.wnd`'s line while it is open, and its chat type.
    typing: Option<(ChatEntry, ChatScope)>,
    /// Lines typed and not yet sent.
    outgoing: Vec<(Vec<u16>, ChatScope)>,
    /// `TheInGameUI->messageColor`'s lines: the text, its colour and when
    /// it arrived.
    lines: Vec<(String, [f32; 4], Instant)>,
}

impl GameChat {
    const fn new() -> Self {
        Self {
            active: false,
            typing: None,
            outgoing: Vec::new(),
            lines: Vec::new(),
        }
    }

    /// `ToggleInGameChat` and the chat line's keys: `true` when the chat
    /// took the key (no hotkey may see it).
    fn key(&mut self, key: &Key, text: Option<&str>, pressed: bool) -> bool {
        if !self.active {
            return false;
        }
        let Some((mut entry, scope)) = self.typing.take() else {
            // `MSG_META_CHAT_EVERYONE` and `MSG_META_CHAT_ALLIES` open it.
            let scope = match key {
                Key::Named(NamedKey::Enter) if pressed => ChatScope::Everyone,
                Key::Named(NamedKey::Backspace) if pressed => ChatScope::Allies,
                _ => return false,
            };
            self.typing = Some((ChatEntry::default(), scope));
            return true;
        };
        if !pressed {
            self.typing = Some((entry, scope));
            return true;
        }
        match entry_key(&mut entry, key, text) {
            // Enter sends what is there (if anything) and hides the line.
            EntryKey::Done => {
                if let Some(line) = entry.take_line() {
                    self.outgoing.push((line, scope));
                }
            }
            EntryKey::Cancel => {}
            EntryKey::Edited | EntryKey::Ignored => self.typing = Some((entry, scope)),
        }
        true
    }

    fn add_line(&mut self, line: String, colour: [f32; 4], now: Instant) {
        self.lines.push((line, colour, now));
        let excess = self.lines.len().saturating_sub(GAME_CHAT_LINES);
        self.lines.drain(..excess);
    }
}

static GAME_CHAT: Mutex<GameChat> = Mutex::new(GameChat::new());

fn game_chat<R>(f: impl FnOnce(&mut GameChat) -> R) -> Option<R> {
    GAME_CHAT.lock().ok().map(|mut chat| f(&mut chat))
}

/// A key in a LAN game: `true` when the in-game chat took it. Enter opens
/// the line to everyone, Backspace to allies; while it is open every key
/// (pressed or `pressed == false` released) is the chat's, Enter sends and
/// Escape closes it.
pub fn game_chat_key(key: &Key, text: Option<&str>, pressed: bool) -> bool {
    game_chat(|chat| chat.key(key, text, pressed)).unwrap_or(false)
}

/// A line typed by automation, as if typed and sent.
pub(crate) fn queue_game_chat(line: &str, scope: ChatScope) {
    game_chat(|chat| chat.outgoing.push((line.encode_utf16().collect(), scope)));
}

/// The chat lines still shown, newest last, over the top left of the game,
/// and the open line at the bottom.
fn draw_game_chat(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let now = Instant::now();
    let Some((lines, typing)) = game_chat(|chat| {
        chat.lines
            .retain(|(_, _, at)| now.duration_since(*at) < GAME_CHAT_SHOWN);
        (chat.lines.clone(), chat.typing.clone())
    }) else {
        return;
    };
    let scale = 1.4 * h / 800.0;
    let step = 16.0 * scale;
    for (k, (line, colour, _)) in lines.iter().enumerate() {
        let y = h * 0.2 + step * k as f32;
        frame.text(
            10.0 * scale + 1.0,
            y + 1.0,
            scale,
            line,
            [0.0, 0.0, 0.0, 0.8],
        );
        frame.text(10.0 * scale, y, scale, line, *colour);
    }
    if let Some((entry, scope)) = typing {
        let to = match scope {
            ChatScope::Everyone => "Everyone",
            ChatScope::Allies => "Allies",
        };
        let line = format!("{to}: {}", entry.shown());
        let y = h * 0.72;
        frame.rect(0.0, y - step, w * 0.6, step * 1.5, [0.0, 0.0, 0.0, 0.7]);
        frame.text(10.0 * scale, y, scale, &line, [1.0, 1.0, 1.0, 1.0]);
    }
}

/// `ToggleInGameChat`'s player mask: every slot with a player for
/// everyone (nobody is muted), else the slots whose players and ours are
/// allies both ways, and ours.
fn chat_mask(live: &mut LiveFrame<'_, '_>, scope: ChatScope) -> i32 {
    use iron_dunes_logic::player::Relationship;
    let local = live.human;
    let mut mask = 0;
    for slot in 0..MAX_SLOTS {
        let key = live
            .ctx
            .name_keys
            .name_to_key(format!("player{slot}").as_bytes());
        let Some(player) = live.ctx.players.find_player_with_name_key(key) else {
            continue;
        };
        let players = &live.ctx.players;
        let towards = |from: usize, to: usize| {
            players.players[to]
                .default_team
                .map_or(Relationship::Neutral, |team| {
                    players.players[from].get_relationship(live.ctx.teams, team)
                })
        };
        let to = match scope {
            ChatScope::Everyone => true,
            ChatScope::Allies => {
                player == local
                    || (towards(player, local) == Relationship::Allies
                        && towards(local, player) == Relationship::Allies)
            }
        };
        if to {
            mask |= 1 << slot;
        }
    }
    mask
}

/// `ConnectionManager::processChat`'s display: `[name] text` in the
/// sender's colour, when the mask holds our slot. (Every player is active
/// and nobody muted, so the observer and mute checks always pass.)
fn show_game_chat(
    live: &mut LiveFrame<'_, '_>,
    local_slot: i32,
    from_slot: u32,
    name: &[u16],
    text: &[u16],
    player_mask: i32,
) -> Option<String> {
    let line = format!(
        "[{}] {}",
        String::from_utf16_lossy(name),
        String::from_utf16_lossy(text)
    );
    if local_slot < 0 || (1 << local_slot) & player_mask == 0 {
        return None;
    }
    let key = live
        .ctx
        .name_keys
        .name_to_key(format!("player{from_slot}").as_bytes());
    let colour = live
        .ctx
        .players
        .find_player_with_name_key(key)
        .map_or([1.0; 4], |p| {
            let c = live.ctx.players.players[p].color;
            let channel = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
            [channel(16), channel(8), channel(0), 1.0]
        });
    game_chat(|chat| chat.add_line(line.clone(), colour, Instant::now()));
    Some(line)
}

/// The LAN game's connection state as the window shows it: retail's
/// disconnect screen (`DisconnectMenu`) as a banner over the game, and the
/// rejoin's progress. While the game is frozen on a missing player,
/// `run_lan_game_with` keeps calling the frame callback as `idle`, so the
/// network's events (`DisconnectScreenOn`, `RejoinStarted`, ...) arrive
/// as they happen.
#[derive(Debug)]
struct NetStatus {
    /// A LAN game is running.
    active: bool,
    /// Each slot's name.
    names: Vec<String>,
    /// The other human players' names.
    others: String,
    /// The disconnect screen is up.
    disconnect_screen: bool,
    /// The player rejoining.
    rejoining: Option<String>,
    /// We are rejoining: loading and re-simulating up to the game's frame.
    catching_up: bool,
}

impl NetStatus {
    const fn new() -> Self {
        Self {
            active: false,
            names: Vec::new(),
            others: String::new(),
            disconnect_screen: false,
            rejoining: None,
            catching_up: false,
        }
    }

    fn for_game(start: &LanGameStart) -> Self {
        let names: Vec<String> = start.game.slots.iter().map(|s| s.name_text()).collect();
        let others: Vec<&str> = start
            .game
            .slots
            .iter()
            .enumerate()
            .filter(|&(i, s)| s.is_human() && i as i32 != start.local_slot)
            .map(|(i, _)| names[i].as_str())
            .collect();
        let others = if others.is_empty() {
            "the other players".to_owned()
        } else {
            others.join(", ")
        };
        Self {
            active: true,
            names,
            others,
            ..Self::new()
        }
    }

    fn name(&self, slot: u32) -> String {
        self.names
            .get(slot as usize)
            .filter(|n| !n.is_empty())
            .cloned()
            .unwrap_or_else(|| format!("Player {}", slot + 1))
    }

    /// A network event: the state it changes, and the line it shows, if
    /// any.
    fn event(&mut self, event: &iron_dunes_net::connection_manager::NetEvent) -> Option<String> {
        use iron_dunes_net::connection_manager::NetEvent;
        match event {
            NetEvent::DisconnectScreenOn => {
                self.disconnect_screen = true;
                None
            }
            NetEvent::DisconnectScreenOff => {
                self.disconnect_screen = false;
                self.rejoining = None;
                None
            }
            NetEvent::RejoinStarted { slot, frame } => {
                let name = self.name(*slot);
                self.rejoining = Some(name.clone());
                Some(format!("{name} is rejoining at frame {frame}..."))
            }
            NetEvent::PlayerRejoined { slot } => {
                self.rejoining = None;
                self.disconnect_screen = false;
                Some(format!("{} rejoined", self.name(*slot)))
            }
            NetEvent::RejoinFailed { slot } => {
                self.rejoining = None;
                Some(format!("Rejoin failed for {}", self.name(*slot)))
            }
            NetEvent::RejoinedGame { frame } => Some(format!("Rejoined the game at frame {frame}")),
            NetEvent::PlayerLeftGame { slot, name } => {
                let name = String::from_utf16_lossy(name);
                let name = if name.is_empty() {
                    self.name(*slot)
                } else {
                    name
                };
                Some(format!("{name} left the game"))
            }
            _ => None,
        }
    }

    /// The banner while the game waits on its network.
    fn banner(&self) -> Option<String> {
        if !self.active {
            return None;
        }
        if let Some(name) = &self.rejoining {
            return Some(format!("{name} is reconnecting - catching up..."));
        }
        self.disconnect_screen
            .then(|| format!("{} disconnected - waiting (reconnecting...)", self.others))
    }
}

static NET_STATUS: Mutex<NetStatus> = Mutex::new(NetStatus::new());

fn net_status<R>(f: impl FnOnce(&mut NetStatus) -> R) -> Option<R> {
    NET_STATUS.lock().ok().map(|mut status| f(&mut status))
}

/// The shell's loading banner while we rejoin a game, in place of
/// "Loading...".
pub fn catch_up_text() -> Option<String> {
    net_status(|s| s.catching_up)
        .unwrap_or(false)
        .then(|| "Rejoining the game: catching up...".to_owned())
}

/// The disconnect banner over the game.
fn draw_net_status(frame: &mut crate::hud::HudFrame, w: f32, h: f32) {
    let Some(line) = net_status(|s| s.banner()).flatten() else {
        return;
    };
    let scale = 1.6 * h / 800.0;
    let tw = crate::hud::HudFrame::text_width(&line, scale);
    let tall = 30.0 * scale;
    let y = h * 0.3;
    frame.rect(0.0, y, w, tall, [0.0, 0.0, 0.0, 0.8]);
    frame.text(
        (w - tw) / 2.0,
        y + 19.0 * scale,
        scale,
        &line,
        [1.0, 0.85, 0.3, 1.0],
    );
}

/// The colour of the network's lines in the game chat.
const NET_LINE_COLOUR: [f32; 4] = [1.0, 0.9, 0.4, 1.0];

/// The logic thread's LAN game:
/// [`iron_dunes_tools::lan_game::run_lan_game_with`] with the shell's frame
/// callback (which must not pace: the network does), its desync,
/// disconnects and rejoins shown, its chat carried and its summary as a
/// skirmish's.
///
/// Not in retail: the game is recorded for a rejoin
/// ([`lan_rejoin::RejoinRecord`]) while it runs and the record deleted
/// when it ends; after "Rejoin last game" this rejoins the recorded game
/// with `rejoin_lan_game_with` instead, the shell showing
/// [`catch_up_text`] while the game re-simulates.
pub fn run_lan<F>(
    paths: &InstallPaths,
    start: &LanGameStart,
    mut on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    use iron_dunes_net::connection_manager::NetEvent;
    use iron_dunes_tools::lan_game::{
        lan_checksums, rejoin_lan_game_with, run_lan_game_with, LanFrame, LanGameEvent,
        LanGameOptions,
    };
    let rejoin = REJOIN_PENDING.swap(false, Ordering::SeqCst);
    set_desync(None);
    game_chat(|chat| *chat = GameChat::new());
    net_status(|s| {
        *s = NetStatus::for_game(start);
        s.catching_up = rejoin;
    });
    lan_overlay::begin_game();
    let mut driver = lan_auto::GameDriver::new(start, rejoin);
    let mut options = driver
        .as_ref()
        .map_or_else(LanGameOptions::default, lan_auto::GameDriver::options);
    options.build_checksums = BUILD_CRCS
        .lock()
        .ok()
        .and_then(|c| *c)
        .or_else(|| lan_checksums(paths).ok())
        .unwrap_or((0, 0));
    let record_path = lan_rejoin::record_path();
    let mut record = lan_rejoin::RejoinRecord::new(start, lan_rejoin::unix_now());
    let save = |record: &lan_rejoin::RejoinRecord| {
        if let Some(path) = &record_path {
            if let Err(e) = record.save(path) {
                eprintln!("lan: the rejoin record was not saved: {e}");
            }
        }
    };
    let can_rejoin = start.capabilities.has(CAP_REJOIN);
    if can_rejoin {
        save(&record);
    }
    let mut last_saved = Instant::now();
    let mut called = false;
    // A test knob, `IRON_DUNES_LAN_PERTURB=<slot>:<frame>`: that slot's
    // logic draws one extra random number before that frame, a deliberate
    // desync (for desync recovery's banner in `tools/lan_two_viewers.sh`).
    let perturb = std::env::var("IRON_DUNES_LAN_PERTURB")
        .ok()
        .and_then(|v| {
            let (slot, frame) = v.split_once(':')?;
            Some((
                slot.trim().parse::<i32>().ok()?,
                frame.trim().parse::<u32>().ok()?,
            ))
        })
        .filter(|&(slot, _)| slot == start.local_slot)
        .map(|(_, frame)| frame);
    // Its pair, `IRON_DUNES_LAN_FAIL_RESTORE=<slot>`: that slot's restore of
    // the host's state fails, so the desync is never recovered.
    if std::env::var("IRON_DUNES_LAN_FAIL_RESTORE")
        .ok()
        .and_then(|v| v.trim().parse::<i32>().ok())
        == Some(start.local_slot)
    {
        options.fail_restore = true;
    }
    eprintln!(
        "lan: {} with the {:?} profile, capabilities {:#x}",
        if rejoin { "rejoining" } else { "starting" },
        start.net_profile,
        start.capabilities.0
    );
    let mut callback = |frame: &mut LanFrame<'_, '_, '_>| -> io::Result<bool> {
        if !called {
            called = true;
            net_status(|s| s.catching_up = false);
            let line = profile_text(start.capabilities);
            game_chat(|chat| chat.add_line(line, NET_LINE_COLOUR, Instant::now()));
        }
        game_chat(|chat| chat.active = true);
        lan_overlay::observe(frame.network);
        lan_overlay::observe_recovery(frame.recovery);
        if can_rejoin && last_saved.elapsed() >= lan_rejoin::ALIVE_EVERY {
            last_saved = Instant::now();
            record.alive = lan_rejoin::unix_now();
            save(&record);
        }
        for event in &frame.events {
            match event {
                LanGameEvent::CrcMismatch(desync) => {
                    eprintln!(
                        "lan: desync detected at frame {} (our CRC frame {:?}): {:?}",
                        desync.frame, desync.crc_frame, desync.crcs
                    );
                    set_desync(Some(desync.frame));
                }
                LanGameEvent::Recovery(event) => {
                    use iron_dunes_net::recovery::RecoveryEvent;
                    eprintln!("lan: resync: {event:?}");
                    let line = match event {
                        RecoveryEvent::Done { frame, .. } => {
                            set_desync(None);
                            RESYNCED.store(true, Ordering::SeqCst);
                            Some(format!("Resynced from the host at frame {frame}"))
                        }
                        RecoveryEvent::Failed { failure, .. } => Some(format!(
                            "Resync failed: {}",
                            iron_dunes_tools::lan_recovery::failure_text(*failure)
                        )),
                        _ => None,
                    };
                    if let Some(line) = line {
                        game_chat(|chat| chat.add_line(line, NET_LINE_COLOUR, Instant::now()));
                    }
                }
                LanGameEvent::Net(NetEvent::Chat {
                    from_slot,
                    name,
                    text,
                    player_mask,
                }) => {
                    let shown = show_game_chat(
                        frame.live,
                        start.local_slot,
                        *from_slot,
                        name,
                        text,
                        *player_mask,
                    );
                    eprintln!("lan: chat from slot {from_slot}: {shown:?}");
                    if let (Some(driver), Some(line)) = (&mut driver, shown) {
                        driver.game_chat(*from_slot, &line);
                    }
                }
                LanGameEvent::Net(event) => {
                    // The disconnect screen's countdown and votes come
                    // with every idle call; they are not worth a log line.
                    if !matches!(
                        event,
                        NetEvent::DisconnectPlayerTimeout { .. } | NetEvent::DisconnectVotes { .. }
                    ) {
                        eprintln!("lan: {event:?}");
                    }
                    if let Some(line) = net_status(|s| s.event(event)).flatten() {
                        eprintln!("lan: {line}");
                        game_chat(|chat| chat.add_line(line, NET_LINE_COLOUR, Instant::now()));
                    }
                    if let Some(driver) = &mut driver {
                        driver.net_event(event);
                    }
                }
            }
        }
        // What was typed goes out as `TheNetwork->sendChat`, also while
        // the game is frozen.
        let outgoing = game_chat(|chat| std::mem::take(&mut chat.outgoing)).unwrap_or_default();
        for (line, scope) in outgoing {
            let mask = chat_mask(frame.live, scope);
            frame.network.send_chat(line, mask);
        }
        // An idle call (the game frozen, waiting on the network) only
        // carries events: no frame for the window, the bot or the cap.
        if frame.idle {
            return Ok(true);
        }
        if let Some(driver) = &mut driver {
            if !driver.before(frame.live) {
                return Ok(false);
            }
        }
        if perturb == Some(frame.live.ctx.frame) {
            // The desync test knob: one extra logic random draw here.
            eprintln!(
                "lan: perturbing the logic at frame {}",
                frame.live.ctx.frame
            );
            frame.live.ctx.random.next_u32();
        }
        let go = on_frame(frame.live)?;
        if let (true, Some(driver)) = (go, &mut driver) {
            driver.after(frame.live)?;
        }
        Ok(go)
    };
    let summary = if rejoin {
        rejoin_lan_game_with(paths, start, &options, &mut callback)
    } else {
        run_lan_game_with(paths, start, &options, &mut callback)
    };
    game_chat(|chat| *chat = GameChat::new());
    net_status(|s| *s = NetStatus::new());
    lan_overlay::end_game();
    let summary = match summary {
        // A rejoin refused or unreachable: back to the lobby, which says
        // why; the record stays while it is recent, for another try.
        Err(e) if rejoin && !called => {
            eprintln!("lan: the rejoin failed: {e}");
            if let Ok(mut failed) = REJOIN_FAILED.lock() {
                *failed = Some(e.to_string());
            }
            return Ok(ScenarioSummary {
                map_name: String::from_utf8_lossy(&start.game.map).into_owned(),
                object_count: 0,
                player_count: 0,
                frames_run: 0,
                stop: None,
            });
        }
        other => other,
    };
    // The game is over (or failed in this process): nothing to rejoin.
    if let Some(path) = &record_path {
        let _ = std::fs::remove_file(path);
    }
    let summary = summary?;
    if let Some(desync) = &summary.desync {
        eprintln!("lan: the game desynced at frame {}", desync.frame);
    }
    let files = last_game_lines(
        summary.replay.as_deref(),
        summary.record_error.as_deref(),
        summary.desync_report.as_deref(),
    );
    for (line, _) in &files {
        eprintln!("lan: {line}");
    }
    if let Ok(mut last) = LAST_GAME_FILES.lock() {
        *last = files;
    }
    if let Some(driver) = &driver {
        driver.finish(&summary, start.local_slot)?;
    }
    Ok(ScenarioSummary {
        map_name: summary.map_name,
        object_count: 0,
        player_count: start.game.slots.iter().filter(|s| s.is_occupied()).count(),
        frames_run: summary.frames_run,
        stop: summary.stop,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_formats::game_info::{GameSlot, SlotState};

    #[test]
    fn a_finished_game_names_its_replay_and_desync_report() {
        assert!(last_game_lines(None, None, None).is_empty());
        let lines = last_game_lines(
            Some(std::path::Path::new("/r/LastReplay.rep")),
            None,
            Some(std::path::Path::new("/r/desync.txt")),
        );
        assert_eq!(
            lines[0],
            ("Replay saved: /r/LastReplay.rep".to_owned(), SYSTEM_COLOUR)
        );
        assert_eq!(
            lines[1],
            ("Desync report: /r/desync.txt".to_owned(), ERROR_COLOUR)
        );
    }

    #[test]
    fn lobby_names_are_cleaned_as_gem_update_text_does() {
        assert_eq!(sanitize_lobby_name("  Ann"), "Ann");
        // Trailing blanks stay in the box (`RequestSetName` trims them).
        assert_eq!(sanitize_lobby_name("Ann "), "Ann ");
        assert_eq!(sanitize_lobby_name("abcdefghijklmnop"), "abcdefghijkl");
        // One each of `,`, `:` and `;`, in that order, from the end.
        assert_eq!(sanitize_lobby_name("Ann;"), "Ann");
        assert_eq!(sanitize_lobby_name("Ann,:;"), "Ann,:");
        assert_eq!(sanitize_lobby_name("Ann;:,"), "Ann");
        assert_eq!(sanitize_lobby_name("Ann;:"), "Ann");
        assert_eq!(sanitize_lobby_name("Ann:;"), "Ann:");
        assert_eq!(sanitize_lobby_name("Ann,,"), "Ann,");
        // The cut comes first: the 12th character is then checked.
        assert_eq!(sanitize_lobby_name("abcdefghijk;xyz"), "abcdefghijk");
        assert_eq!(sanitize_lobby_name("   "), "");
        assert_eq!(sanitize_lobby_name("Zoë"), "Zoë");
    }

    #[test]
    fn the_name_box_takes_twelve_characters() {
        let mut entry = ChatEntry::with_max_len(LAN_PLAYER_NAME_LENGTH);
        entry.type_text("ThirteenChars");
        assert_eq!(entry.text(), "ThirteenChar");
        entry.set_text("Bob");
        assert_eq!(entry.text(), "Bob");
        // The chat's entry keeps the chat length.
        let mut chat = ChatEntry::default();
        chat.type_text(&"x".repeat(LAN_MAX_CHAT_LENGTH + 5));
        assert_eq!(chat.text().len(), LAN_MAX_CHAT_LENGTH);
    }

    #[test]
    fn names_round_trip_through_quoted_printable() {
        // `UnicodeStringToQuotedPrintable` writes both bytes of each unit.
        assert_eq!(unicode_to_quoted_printable("Bob"), "B_00o_00b_00");
        assert_eq!(unicode_to_quoted_printable("A b"), "A_00_20_00b_00");
        for name in ["Bob", "A b", "x,y:z;", "Zoë", "名前"] {
            let encoded = unicode_to_quoted_printable(name);
            assert_eq!(quoted_printable_to_unicode(&encoded), name, "{encoded}");
        }
        // Retail's decoder also reads a value without the high bytes.
        assert_eq!(quoted_printable_to_unicode("B"), "B");
    }

    #[test]
    fn a_refused_join_names_the_checksum() {
        let build = join_checksum_text(true, false);
        let content = join_checksum_text(false, true);
        assert!(build.starts_with("Build mismatch"), "{build}");
        assert!(content.starts_with("Content mismatch"), "{content}");
        assert!(join_checksum_text(true, true).contains("Build and content"));
    }

    #[test]
    fn game_rows_bracket_games_in_progress() {
        let mut game = LanGameInfo::new(0x7F00_0001, 0, GameInfoConfig::default());
        let slot = GameSlot {
            state: SlotState::Player,
            name: "Ann".encode_utf16().collect(),
            ..GameSlot::default()
        };
        game.set_game_slot(0, slot);
        assert_eq!(game_row(&game), ("Ann".to_owned(), WHITE));
        game.set_game_in_progress(true);
        assert_eq!(game_row(&game), ("[Ann]".to_owned(), IN_PROGRESS_COLOUR));
    }

    #[test]
    fn player_rows_keep_the_lobby_order() {
        let players = ["Bo", "Al"].map(|n| LanPlayer {
            name: n.encode_utf16().collect(),
            ..LanPlayer::default()
        });
        let rows: Vec<String> = player_rows(&players).into_iter().map(|r| r.0).collect();
        assert_eq!(rows, ["Bo", "Al"]);
    }

    #[test]
    fn lan_flags_parse() {
        let args: Vec<String> = ["--lan-ip", "127.0.0.2", "--lan-loopback", "--lan-name", "B"]
            .map(String::from)
            .to_vec();
        assert_eq!(parse_arg(&args, 0), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 2), Ok(Some(1)));
        assert_eq!(parse_arg(&args, 3), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 1), Ok(None));
        let lan = lan_args();
        assert_eq!(lan.ip, 0x7F00_0002);
        assert!(lan.loopback);
        assert_eq!(lan.name.as_deref(), Some("B"));
        assert!(parse_arg(&["--lan-ip".to_owned(), "nope".to_owned()], 0).is_err());
    }

    #[test]
    fn the_local_address_is_the_first_routable_probe() {
        use std::net::Ipv4Addr;
        let lan = Ipv4Addr::new(192, 168, 1, 20);
        let (ip, fallback) = choose_local_ip(|t| match t {
            "10.255.255.255:9" => Some(Ipv4Addr::UNSPECIFIED),
            "8.8.8.8:80" => Some(lan),
            _ => Some(Ipv4Addr::new(10, 0, 0, 9)),
        });
        assert_eq!((ip, fallback), (lan, false));
        let (ip, fallback) =
            choose_local_ip(|t| (t == "255.255.255.255:9").then_some(Ipv4Addr::LOCALHOST));
        assert_eq!((ip, fallback), (Ipv4Addr::LOCALHOST, true));
        assert_eq!(choose_local_ip(|_| None), (Ipv4Addr::LOCALHOST, true));
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn the_chat_entry_types_erases_and_sends_a_trimmed_line() {
        let mut entry = ChatEntry::default();
        for c in [" ", "g", "l"] {
            let key = if c == " " {
                Key::Named(NamedKey::Space)
            } else {
                ch(c)
            };
            assert_eq!(entry_key(&mut entry, &key, Some(c)), EntryKey::Edited);
        }
        entry_key(&mut entry, &ch("x"), Some("x"));
        entry_key(&mut entry, &Key::Named(NamedKey::Backspace), None);
        // Shift's text wins over the key's character; control text is no
        // text.
        entry_key(&mut entry, &ch("!"), Some("!\r"));
        assert_eq!(entry.text(), " gl!");
        assert_eq!(entry.shown(), " gl!_");
        assert_eq!(
            entry_key(&mut entry, &Key::Named(NamedKey::Enter), None),
            EntryKey::Done
        );
        assert_eq!(
            entry.take_line(),
            Some("gl!".encode_utf16().collect::<Vec<_>>())
        );
        assert_eq!(entry.text(), "");
        entry.type_text("   ");
        assert_eq!(entry.take_line(), None, "a blank line is not sent");
        assert_eq!(
            entry_key(&mut entry, &Key::Named(NamedKey::Escape), None),
            EntryKey::Cancel
        );
        assert_eq!(
            entry_key(&mut entry, &Key::Named(NamedKey::F1), None),
            EntryKey::Ignored
        );
    }

    #[test]
    fn the_chat_entry_stops_at_the_message_length() {
        let mut entry = ChatEntry::default();
        entry.type_text(&"a".repeat(LAN_MAX_CHAT_LENGTH + 20));
        assert_eq!(entry.text().len(), LAN_MAX_CHAT_LENGTH);
        // A surrogate pair that would not fit is left out whole.
        let mut entry = ChatEntry::default();
        entry.type_text(&"a".repeat(LAN_MAX_CHAT_LENGTH - 1));
        entry.type_text("\u{1F600}");
        assert_eq!(entry.text().encode_utf16().count(), LAN_MAX_CHAT_LENGTH - 1);
    }

    #[test]
    fn chat_lines_follow_the_chat_type() {
        assert_eq!(chat_line("Ann", "hi", ChatType::Normal), "[Ann] hi");
        assert_eq!(chat_line("Ann", "waves", ChatType::Emote), "Ann waves");
        assert_eq!(chat_line("SYSTEM", "note", ChatType::System), "note");
    }

    #[test]
    fn the_game_chat_opens_takes_every_key_and_queues_the_line() {
        let mut chat = GameChat::new();
        let enter = Key::Named(NamedKey::Enter);
        assert!(!chat.key(&enter, None, true), "no LAN game, no chat");
        chat.active = true;
        assert!(
            !chat.key(&ch("a"), Some("a"), true),
            "a hotkey while closed"
        );
        assert!(chat.key(&enter, None, true));
        assert!(chat.typing.is_some());
        // Released keys are the chat's too, so no hotkey fires.
        assert!(chat.key(&ch("a"), Some("a"), false));
        for c in ["h", "i"] {
            assert!(chat.key(&ch(c), Some(c), true));
        }
        assert!(chat.key(&enter, None, true));
        assert!(chat.typing.is_none());
        assert_eq!(
            chat.outgoing,
            [("hi".encode_utf16().collect(), ChatScope::Everyone)]
        );
        // Backspace opens it to allies; Escape drops the line.
        let backspace = Key::Named(NamedKey::Backspace);
        assert!(chat.key(&backspace, None, true));
        assert_eq!(chat.typing.as_ref().map(|t| t.1), Some(ChatScope::Allies));
        assert!(chat.key(&ch("x"), Some("x"), true));
        assert!(chat.key(&Key::Named(NamedKey::Escape), None, true));
        assert!(chat.typing.is_none());
        assert_eq!(chat.outgoing.len(), 1);
        // An empty line sends nothing.
        assert!(chat.key(&enter, None, true));
        assert!(chat.key(&enter, None, true));
        assert_eq!(chat.outgoing.len(), 1);
    }

    #[test]
    fn the_game_chat_keeps_its_last_lines() {
        let mut chat = GameChat::new();
        let now = Instant::now();
        for k in 0..GAME_CHAT_LINES + 2 {
            chat.add_line(format!("line {k}"), [1.0; 4], now);
        }
        assert_eq!(chat.lines.len(), GAME_CHAT_LINES);
        assert_eq!(chat.lines[0].0, "line 2");
    }

    #[test]
    fn the_retail_flag_parses() {
        assert_eq!(parse_arg(&["--lan-retail".to_owned()], 0), Ok(Some(1)));
        assert!(lan_args().retail);
        LAN_ARGS.lock().unwrap().retail = false;
    }

    #[test]
    fn the_profile_line_names_profile_and_rejoin() {
        assert_eq!(
            profile_text(Capabilities::LOCAL),
            "Network profile: Enhanced (rejoin on)."
        );
        assert_eq!(
            profile_text(Capabilities::default()),
            "Network profile: Retail (no rejoin)."
        );
    }

    #[test]
    fn the_net_status_shows_disconnects_and_rejoins() {
        use iron_dunes_net::connection_manager::NetEvent;
        use iron_dunes_tools::lan_game::two_player_lan_game;
        let game = two_player_lan_game(b"maps\\x\\x.map", 1, [1, 2], 8088);
        let start = LanGameStart {
            game,
            options: Vec::new(),
            local_slot: 0,
            local_ip: 1,
            local_port: 8088,
            seed: 1,
            capabilities: Capabilities::LOCAL,
            net_profile: iron_dunes_net::profile::NetProfile::Enhanced,
        };
        let mut s = NetStatus::for_game(&start);
        assert_eq!(s.banner(), None);
        assert_eq!(s.event(&NetEvent::DisconnectScreenOn), None);
        assert_eq!(
            s.banner().as_deref(),
            Some("Peer2 disconnected - waiting (reconnecting...)")
        );
        let line = s.event(&NetEvent::RejoinStarted { slot: 1, frame: 99 });
        assert_eq!(line.as_deref(), Some("Peer2 is rejoining at frame 99..."));
        assert_eq!(
            s.banner().as_deref(),
            Some("Peer2 is reconnecting - catching up...")
        );
        let line = s.event(&NetEvent::PlayerRejoined { slot: 1 });
        assert_eq!(line.as_deref(), Some("Peer2 rejoined"));
        assert_eq!(s.banner(), None);
        s.event(&NetEvent::DisconnectScreenOn);
        s.event(&NetEvent::DisconnectScreenOff);
        assert_eq!(s.banner(), None, "the screen went off");
        let line = s.event(&NetEvent::RejoinFailed { slot: 1 });
        assert_eq!(line.as_deref(), Some("Rejoin failed for Peer2"));
        let line = s.event(&NetEvent::RejoinedGame { frame: 7 });
        assert_eq!(line.as_deref(), Some("Rejoined the game at frame 7"));
        assert_eq!(NetStatus::new().banner(), None, "no game");
    }

    #[test]
    fn texts_take_their_arguments() {
        assert_eq!(format_text("%ls left", Some("Ann"), None), "Ann left");
        assert_eq!(format_text("in %d s", None, Some(3)), "in 3 s");
    }
}
