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
//!
//! # Layout
//!
//! This file keeps [`LanScreen`], the shell's LAN state ([`LanShell`]) and
//! the dispatch from [`Setup`]'s sync. The children: `args` (command-line
//! options, local address), `map_cache`, `text` (chat entry, list rows,
//! names), `config` (loading the screens and `Network.ini`), `lobby`,
//! `game_options`, `input`, `in_game` (chat, desync and network status
//! over a running game) and `run` ([`run_lan`], the logic thread's game).
//! The older children are [`lan_auto`] (scripted LAN runs),
//! [`lan_direct`] (direct connect), [`lan_overlay`] (the F11 panel),
//! [`lan_prefs`] (saved settings) and [`lan_rejoin`].

pub(crate) mod lan_auto;
pub(crate) mod lan_direct;
pub mod lan_overlay;
pub(crate) mod lan_prefs;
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

mod args;
mod config;
mod game_options;
mod in_game;
mod input;
mod lobby;
mod map_cache;
mod run;
mod text;

use args::*;
pub use args::{local_ip, parse_arg};
pub(crate) use in_game::queue_game_chat;
use in_game::*;
pub use in_game::{catch_up_text, draw_overlay, game_chat_key, take_resynced, ChatScope};
use lobby::*;
pub use map_cache::LanMapCache;
pub use run::run_lan;
use text::*;
pub use text::{
    chat_line, entry_key, game_row, join_checksum_text, player_rows, profile_text,
    quoted_printable_to_unicode, sanitize_lobby_name, unicode_to_quoted_printable, ChatEntry,
    EntryKey,
};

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
}

#[cfg(test)]
mod tests;
