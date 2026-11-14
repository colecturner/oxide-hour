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
//! Not ported (the shell has no text entry): chat and emotes, the player
//! name box (the name comes from `--lan-name`), direct connect and GameSpy
//! (`ButtonOnline`). The host cannot change the map (`LanMapSelectMenu`),
//! the slot states, the starting cash or the superweapon restriction here;
//! the game takes the skirmish screen's map, cash and restriction.

use super::{Action, Choice, MapEntry, Screen, Setup, PREVIEW_TEXTURE};
use crate::hud::ImageRef;
use crate::wnd::Layout;
use iron_dunes_data::GameData;
use iron_dunes_formats::game_info::{SlotLabels, MAX_SLOTS, PLAYERTEMPLATE_MIN};
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_net::lan::api::{
    LanApi, LanConfig, LanEvent, LanGameStart, LanMenu, LanPreferences, SystemMessage,
};
use iron_dunes_net::lan::game_info::{
    GameInfoConfig, LanGameInfo, LanPlayer, MapCache, MapMetaData,
};
use iron_dunes_net::lan::message::{ChatType, ReturnType};
use iron_dunes_tools::headless::{InstallPaths, LiveFrame, ScenarioSummary, SkirmishGame};
use std::collections::HashMap;
use std::io;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Which LAN screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanScreen {
    /// The main menu's multiplayer drop-down (`MapBorder1`).
    Multi,
    /// `LanLobbyMenu.wnd`.
    Lobby,
    /// `LanGameOptionsMenu.wnd`.
    GameOptions,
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
}

static LAN_ARGS: Mutex<LanArgs> = Mutex::new(LanArgs {
    name: None,
    ip: 0,
    loopback: false,
});

fn lan_args() -> LanArgs {
    LAN_ARGS.lock().map(|a| a.clone()).unwrap_or(LanArgs {
        name: None,
        ip: 0,
        loopback: false,
    })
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
        _ => Ok(None),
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
}

const WHITE: [u8; 4] = [255, 255, 255, 255];
const SYSTEM_COLOUR: [u8; 4] = [255, 255, 100, 255];
const ERROR_COLOUR: [u8; 4] = [255, 120, 120, 255];
const IN_PROGRESS_COLOUR: [u8; 4] = [128, 128, 128, 255];
const CHAT_LINES: usize = 100;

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
        }
    }

    pub(super) fn lan_layout_mut(&mut self, screen: LanScreen) -> Option<&mut Layout> {
        match screen {
            LanScreen::Multi => self.main.as_mut(),
            LanScreen::Lobby => self.lan.lobby.as_mut(),
            LanScreen::GameOptions => self.lan.options.as_mut(),
        }
    }

    /// A LAN screen is up: the window keeps drawing so the lobby polls.
    pub fn in_lan(&self) -> bool {
        matches!(self.screen, Screen::Lan(_))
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
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        self.lan.lobby = Layout::load(fs, images, text, b"Window\\Menus\\LanLobbyMenu.wnd");
        self.lan.options = Layout::load(fs, images, text, b"Window\\Menus\\LanGameOptionsMenu.wnd");
        self.lan.cache = Some(LanMapCache::load(fs));
        if let Some(lobby) = &mut self.lan.lobby {
            for name in [
                "ButtonDirectConnect",
                "ButtonEmote",
                "ButtonClear",
                "TextEntryChat",
                "TextEntryPlayerName",
            ] {
                if let Some(s) = lobby.state_of(name) {
                    s.disabled = true;
                }
            }
        }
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
            for name in [
                "ButtonEmote",
                "TextEntryChat",
                "ButtonSelectMap",
                "ComboBoxStartingCash",
                "CheckboxLimitSuperweapons",
            ] {
                if let Some(s) = dst.state_of(name) {
                    s.disabled = true;
                }
            }
        }
    }

    /// The lobby's configuration: the command line's name and address, the
    /// skirmish screen's choices as the preferences.
    fn lan_config(&self) -> LanConfig {
        let args = lan_args();
        let login = login_name();
        let name = args.name.clone().unwrap_or_else(|| login.clone());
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
            broadcast_addrs: if args.loopback {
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
            prefs: LanPreferences {
                user_name: name.encode_utf16().collect(),
                player_template: self.slots[0].player_template,
                color: self.slots[0].color,
                map: self
                    .maps
                    .get(self.map)
                    .map_or(defaults.prefs.map.clone(), |m| {
                        m.file.to_ascii_lowercase().into_bytes()
                    }),
                starting_cash: self.cash.get(self.cash_choice).copied().unwrap_or(10000),
                superweapon_restricted: self.superweapons_limited,
            },
            game,
            ..defaults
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
        match api.open_lobby(now_ms()) {
            Ok(()) => {
                self.lan.api = Some(api);
                self.lan.chat.clear();
                eprintln!("lan: {}", address_line.0);
                self.lan_chat(address_line.0, address_line.1);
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
        if let Some(mut api) = self.lan.api.take() {
            api.reset();
        }
        self.screen = Screen::Main { single: false };
    }

    fn lan_chat(&mut self, line: String, colour: [u8; 4]) {
        self.lan.chat.push((line, colour));
        let excess = self.lan.chat.len().saturating_sub(CHAT_LINES);
        self.lan.chat.drain(..excess);
    }

    /// The shell tick: `TheLAN->update()` and its callbacks' work.
    pub fn lan_tick(&mut self) -> Option<Action> {
        if !self.in_lan() || self.starting {
            return None;
        }
        let events = self.lan.api.as_mut()?.update(now_ms());
        let action = self.lan_events(events);
        self.sync();
        action
    }

    /// The `On*` callbacks' GUI work.
    fn lan_events(&mut self, events: Vec<LanEvent>) -> Option<Action> {
        let mut action = None;
        for event in events {
            match event {
                LanEvent::MenuChange { menu } => {
                    self.screen = Screen::Lan(match menu {
                        LanMenu::Lobby => LanScreen::Lobby,
                        LanMenu::GameOptions => LanScreen::GameOptions,
                    });
                    self.lan.selected_game = None;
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
                    message,
                    chat_type,
                    ..
                } => {
                    let (name, message) = (
                        String::from_utf16_lossy(&name),
                        String::from_utf16_lossy(&message),
                    );
                    let line = match chat_type {
                        ChatType::Normal => format!("[{name}] {message}"),
                        ChatType::Emote => format!("{name} {message}"),
                        ChatType::System => message,
                    };
                    self.lan_chat(line, WHITE);
                }
                LanEvent::System(system) => {
                    let mismatch = matches!(system, SystemMessage::ChecksumMismatch { .. });
                    let text = self.system_text(&system);
                    if mismatch {
                        self.message = Some(format!("LAN\n{text}"));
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
        }
    }

    /// `OnGameStart`: the shell's start, with the game network's
    /// parameters. The lobby closes; the network takes over.
    fn lan_start(&mut self, start: Box<LanGameStart>) -> Action {
        self.lan.api = None;
        self.starting = true;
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
            (LanScreen::Lobby, "ButtonHost") => {
                self.lan.api.as_mut()?.request_game_create(&[], false, now);
            }
            (LanScreen::GameOptions, "ButtonBack") => {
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
            (LanScreen::GameOptions, spot) if spot.starts_with("ButtonMapStartPosition") => {
                let position = spot["ButtonMapStartPosition".len()..].parse::<i32>().ok()?;
                let api = self.lan.api.as_mut()?;
                let game = api.my_game()?;
                let local = usize::try_from(game.local_slot_num()).ok()?;
                // The local player takes a free spot, or gives back its own.
                match (0..MAX_SLOTS).find(|&j| game.slot(j).start_pos == position) {
                    None => api.select_start_position(local, position, now),
                    Some(j) if j == local => api.select_start_position(local, -1, now),
                    Some(_) => {}
                }
            }
            _ => return None,
        }
        let events = self.lan.api.as_mut().map(LanApi::take_events)?;
        self.lan_events(events)
    }

    /// `GCM_SELECTED` on the game options: `handleColorSelection`,
    /// `handlePlayerTemplateSelection` and `handleTeamSelection`.
    pub(super) fn lan_combo_selected(&mut self, name: &str, item: usize, value: Option<i32>) {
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
        if let Some(i) = slot_of("ComboBoxPlayerTemplate") {
            api.select_player_template(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxColor") {
            api.select_color(i, value, now);
        } else if let Some(i) = slot_of("ComboBoxTeam") {
            api.select_team(i, value, now);
        }
    }

    /// Escape on a LAN screen: its back button.
    pub(super) fn lan_escape(&mut self, screen: LanScreen) {
        match screen {
            LanScreen::Multi => self.screen = Screen::Main { single: false },
            LanScreen::Lobby => self.leave_lan(),
            LanScreen::GameOptions => {
                if let Some(api) = self.lan.api.as_mut() {
                    api.request_game_leave(now_ms());
                }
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
            _ => {}
        }
    }

    fn sync_lan_lobby(&mut self) {
        let Some(api) = &self.lan.api else { return };
        let games: Vec<_> = api.games().map(|(_, g)| game_row(g)).collect();
        let players = player_rows(api.lobby_players());
        let name = String::from_utf16_lossy(api.my_name());
        let selected = self.lan.selected_game.filter(|&r| r < games.len());
        self.lan.selected_game = selected;
        let chat = self.lan.chat.clone();
        let Some(l) = &mut self.lan.lobby else { return };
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
        let Some(o) = &mut self.lan.options else {
            return;
        };
        for (i, slot) in slots.iter().enumerate() {
            let enabled = i as i32 == local || (host && slot.is_ai());
            let pick = |o: &mut Layout, name: &str, value: i32| {
                if let Some(s) = o.state_of(name) {
                    s.disabled = !enabled;
                    s.selected = s.item_data.iter().position(|&d| d == value);
                }
            };
            if let Some(s) = o.state_of(&format!("ComboBoxPlayer{i}")) {
                s.items = vec![(String::from_utf16_lossy(&slot.name), WHITE)];
                s.item_data = vec![slot.state as i32];
                s.selected = Some(0);
                s.disabled = true;
            }
            if let Some(s) = o.state_of(&format!("ComboBoxColor{i}")) {
                (s.items, s.item_data) = colours[i].clone();
            }
            pick(o, &format!("ComboBoxColor{i}"), slot.color);
            pick(
                o,
                &format!("ComboBoxPlayerTemplate{i}"),
                slot.player_template,
            );
            pick(o, &format!("ComboBoxTeam{i}"), slot.team_number);
            o.hide(
                &format!("ButtonAccept{i}"),
                !(slot.is_human() && slot.is_accepted),
            );
        }
        if let Some(s) = o.state_of("ComboBoxStartingCash") {
            s.selected = s.item_data.iter().position(|&d| d == cash);
        }
        if let Some(s) = o.state_of("CheckboxLimitSuperweapons") {
            s.checked = limited;
        }
        if let Some(s) = o.state_of("TextEntryMapDisplay") {
            s.text = Some(label);
        }
        if let Some(s) = o.state_of("MapWindow") {
            s.picture = preview;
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

/// The logic thread's LAN game:
/// [`iron_dunes_tools::lan_game::run_lan_game_with`] with the shell's frame
/// callback (which must not pace: the network does), its desync shown and
/// its summary as a skirmish's.
pub fn run_lan<F>(
    paths: &InstallPaths,
    start: &LanGameStart,
    mut on_frame: F,
) -> io::Result<ScenarioSummary>
where
    F: FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
{
    use iron_dunes_tools::lan_game::{run_lan_game_with, LanGameEvent, LanGameOptions};
    set_desync(None);
    let summary = run_lan_game_with(paths, start, &LanGameOptions::default(), |frame| {
        for event in &frame.events {
            match event {
                LanGameEvent::CrcMismatch(desync) => {
                    eprintln!(
                        "lan: desync detected at frame {} (our CRC frame {:?}): {:?}",
                        desync.frame, desync.crc_frame, desync.crcs
                    );
                    set_desync(Some(desync.frame));
                }
                LanGameEvent::Net(event) => eprintln!("lan: {event:?}"),
            }
        }
        on_frame(frame.live)
    })?;
    if let Some(desync) = &summary.desync {
        eprintln!("lan: the game desynced at frame {}", desync.frame);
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

    #[test]
    fn texts_take_their_arguments() {
        assert_eq!(format_text("%ls left", Some("Ann"), None), "Ann left");
        assert_eq!(format_text("in %d s", None, Some(3)), "in 3 s");
    }
}
