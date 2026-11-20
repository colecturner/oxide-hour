// Based on EA's GameNetwork/LANAPI.cpp, LANAPIhandlers.cpp, LANAPICallbacks.cpp
// and the LAN menus in GameClient/GUI/GUICallbacks/Menus (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN lobby state machine, retail's `LANAPI` singleton.
//!
//! Retail splits the lobby across `LANAPI.cpp` (requests and `update`),
//! `LANAPIhandlers.cpp` (incoming messages), `LANAPICallbacks.cpp` (the `On*`
//! callbacks, which mix GUI work with lobby decisions) and the two menus
//! (`LanLobbyMenu.cpp`, `LanGameOptionsMenu.cpp`), whose init/shutdown hooks
//! and button handlers drive more of it. [`LanApi`] keeps every non-GUI
//! decision in retail's order and reports the GUI work as [`LanEvent`]s,
//! which [`LanApi::update`] and the request methods leave in a queue for
//! [`LanApi::take_events`].
//!
//! Time is passed in as `now`, the `timeGetTime()`/`GetTickCount()` value
//! in milliseconds; the arithmetic on it wraps at 32 bits as in retail.
//!
//! ## The shell model
//!
//! Retail's menus run `TheLAN->update()` only while `LANbuttonPushed` is
//! clear. A callback that changes screens sets the flag and asks the shell to
//! push or pop a menu; `update` stops handling messages at once (the rest
//! stay queued) and the next menu's init clears the flag a frame or more
//! later. Here the leaving menu's shutdown runs immediately and the next
//! menu's init runs at the start of the following [`LanApi::update`].
//!
//! ## Deviations from retail
//!
//! - Same-machine testing knobs: [`LanConfig::lobby_port`] (retail 8086) and
//!   [`LanConfig::broadcast_addrs`] (retail one entry, `INADDR_BROADCAST`).
//!   A "broadcast" goes to every listed address. For several lobbies on one
//!   machine, bind each to its own loopback address (127.0.0.1, 127.0.0.2, ...)
//!   and list 127.0.0.1..=127.0.0.8 as the broadcast addresses; each lobby
//!   drops its own copy because the sender address equals its local IP, the
//!   same filter retail uses.
//! - Checksum checks ([`LanConfig::check_crcs`], on by default). Retail
//!   1.04 sends `GameToJoin.exeCRC`/`iniCRC` but ships the host's comparison
//!   in `handleRequestJoin` commented out, so mismatched peers can join. With
//!   the flag set this port runs that comparison (before the serial check,
//!   where the commented block sits) and denies with `RET_CRC_MISMATCH`; and
//!   `start_pressed` refuses to start while any human slot did not join with
//!   matching checksums ([`SystemMessage::ChecksumMismatch`]). Retail has no
//!   start check at all. Clear the flag for retail behaviour. A joiner whose
//!   request carries no capability block is a retail peer and skips both
//!   checks: its checksums are retail's, never the port's, and the game it
//!   joins plays the Retail profile, as between retail peers. A port host's
//!   `RET_CRC_MISMATCH` deny also carries its own checksums in the union's
//!   unused tail ([`CHECKSUM_OFFSET`]), from which the joiner reports
//!   whether the build or the content differs
//!   ([`SystemMessage::JoinChecksumMismatch`]); retail ignores those bytes.
//! - Bind address ([`LanConfig::bind_ip`]): retail binds the lobby socket to
//!   the chosen local IP. Windows delivers broadcasts to a socket bound to a
//!   unicast address; Linux does not (checked: a 127.0.0.1-bound socket
//!   misses a 255.255.255.255 datagram that a 0.0.0.0-bound one receives).
//!   The default therefore binds `INADDR_ANY` while `local_ip` stays the
//!   identity; our own broadcasts come back from `local_ip` and are dropped
//!   as usual. On a multi-homed machine `local_ip` must be the address the
//!   route to the LAN uses, or peers will see a different sender address.
//! - Received datagrams are handled first-in first-out; retail walks its
//!   fixed transport table in slot order.
//! - Returning to the lobby re-runs `LanLobbyMenuInit` without re-binding the
//!   socket (retail resets and re-creates it).
//! - Preferences are read from [`LanPreferences`] and never written; the
//!   MOTD check (debug builds only), map transfers (`DoAnyMapTransfers`) and
//!   the language filter are not ported. A missing map counts as one that
//!   would transfer.
//! - `OnGameStart` does not create `TheNetwork`; it emits
//!   [`LanEvent::GameStart`] with everything `Network::parseUserList` and
//!   `InitGameLogicRandom` need.
//! - Where retail would dereference a null slot (`RequestHasMap` with no
//!   local slot) or a deleted game (a failed re-parse of the current game in
//!   `handleGameAnnounce`), this port returns or forgets the game instead.
//!
//! ## Where things are
//!
//! - this file: the types, [`LanApi`]'s state, accessors, the shell model,
//!   the game list, and [`LanApi::update`] with its message dispatch;
//! - `requests`: the `Request*` methods (`LANAPI.cpp`);
//! - `handlers`: the incoming message handlers (`LANAPIhandlers.cpp`);
//! - `callbacks`: the `On*` callbacks (`LANAPICallbacks.cpp`);
//! - `game_options`: the game options menu's init, slot and map choices
//!   and Start button (`LanGameOptionsMenu.cpp`).

use std::collections::VecDeque;
use std::io;

use iron_dunes_formats::game_info::{GameInfo, MAX_SLOTS};

use super::game_info::{compare_no_case, GameInfoConfig, LanGameInfo, LanPlayer, MapCache};
use super::message::{
    strncpy, wcsncpy, ChatType, LanMessage, LanMessageType, ReturnType, LAN_GAME_NAME_LENGTH,
    LAN_HOST_NAME_LENGTH, LAN_LOGIN_NAME_LENGTH, LAN_MAX_OPTIONS_LENGTH, LAN_MESSAGE_BODY_SIZE,
    LAN_PLAYER_NAME_LENGTH,
};
use crate::profile::{Capabilities, NetProfile, CAPABILITY_BLOCK_LEN};
use crate::transport::Transport;

mod callbacks;
mod game_options;
mod handlers;
mod requests;

/// `lobbyPort` (`LANAPI.cpp:47`).
pub const LOBBY_PORT: u16 = 8086;
/// `INADDR_BROADCAST`, retail's `m_broadcastAddr`.
pub const INADDR_BROADCAST: u32 = 0xFFFF_FFFF;
/// `LANAPI::s_resendDelta`: how often we announce ourselves (ms). Lobby
/// players and games expire after twice this, a host after sixteen times
/// and a joiner (as seen by the host) after eight times.
pub const RESEND_DELTA: u32 = 10 * 1000;
/// `LANAPIUpdateDelay`: `update` runs at most every 200 ms.
pub const LAN_API_UPDATE_DELAY: u32 = 200;
/// `m_actionTimeout`: a join or leave gives up after 5 s.
pub const ACTION_TIMEOUT: u32 = 5000;

/// `LANAPI::PendingActionType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingAction {
    None,
    Join,
    JoinDirectConnect,
    Leave,
}

/// The values `LANPreferences` would supply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanPreferences {
    /// `getUserName`: the lobby name, cut to `g_lanPlayerNameLength`.
    pub user_name: Vec<u16>,
    /// `getPreferredFaction` (already validated, `-1` random).
    pub player_template: i32,
    /// `getPreferredColor` (already validated, `-1` random).
    pub color: i32,
    /// `getPreferredMap`: a real (lower-case) map path.
    pub map: Vec<u8>,
    /// `getStartingCash`.
    pub starting_cash: u32,
    /// `getSuperweaponRestricted`.
    pub superweapon_restricted: bool,
}

impl Default for LanPreferences {
    fn default() -> Self {
        Self {
            user_name: "Player".encode_utf16().collect(),
            player_template: -1,
            color: -1,
            map: b"maps\\alpine assault\\alpine assault.map".to_vec(),
            starting_cash: 10000,
            superweapon_restricted: false,
        }
    }
}

/// Everything `LANAPI` reads from the machine and the global stores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanConfig {
    /// The local IPv4 address in host order (`SetLocalIP`).
    pub local_ip: u32,
    /// Deviation knob: retail always uses [`LOBBY_PORT`].
    pub lobby_port: u16,
    /// Deviation knob: retail sends broadcasts to [`INADDR_BROADCAST`] only.
    pub broadcast_addrs: Vec<u32>,
    /// `GetUserName` (retail keeps only its first byte on the wire).
    pub user_name: Vec<u8>,
    /// `GetComputerName`.
    pub host_name: Vec<u8>,
    /// The `\ergc` registry serial.
    pub serial: Vec<u8>,
    /// Deviation knob: the address the lobby socket binds. `None` binds
    /// `local_ip` as retail does; the default `Some(0)` binds `INADDR_ANY`,
    /// which Linux needs to receive broadcasts (Windows receives them
    /// either way). Same-machine loopback tests use `None`.
    pub bind_ip: Option<u32>,
    /// `TheGlobalData->m_exeCRC`: the build checksum, computed by the caller
    /// (the port hashes the simulation's source, identical across
    /// platforms; `iron_dunes_tools::lan_game::lan_checksums`).
    pub exe_crc: u32,
    /// `TheGlobalData->m_iniCRC`: the game-content checksum, computed by the
    /// caller (the port folds its non-INI content checks into it).
    pub ini_crc: u32,
    /// Deviation knob (default on): deny joins whose checksums differ from
    /// ours and refuse to start with unmatched slots. Retail 1.04 has the
    /// join check commented out and no start check.
    pub check_crcs: bool,
    /// `TheGlobalData->m_netMinPlayers` (the engine default is 1).
    pub net_min_players: i32,
    /// `TheMultiplayerSettings->getStartCountdownTimerSeconds()`; zero, the
    /// `MultiplayerSettings` constructor default, starts at once.
    pub start_countdown_seconds: i32,
    pub prefs: LanPreferences,
    pub game: GameInfoConfig,
}

impl Default for LanConfig {
    fn default() -> Self {
        Self {
            local_ip: 0,
            lobby_port: LOBBY_PORT,
            broadcast_addrs: vec![INADDR_BROADCAST],
            user_name: b"unknown".to_vec(),
            host_name: b"unknown".to_vec(),
            serial: Vec::new(),
            bind_ip: Some(0),
            exe_crc: 0,
            ini_crc: 0,
            check_crcs: true,
            net_min_players: 1,
            start_countdown_seconds: 0,
            prefs: LanPreferences::default(),
            game: GameInfoConfig::default(),
        }
    }
}

/// System texts retail fetches from `TheGameText` and shows in a chat box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemMessage {
    /// `LAN:HostNotResponding`.
    HostNotResponding,
    /// `LAN:PlayerDropped`.
    PlayerDropped { name: Vec<u16> },
    /// `GUI:HostWantsToStart`.
    HostWantsToStart,
    /// `GUI:PlayerNoMap` / `GUI:PlayerNoMapWillTransfer`.
    PlayerNoMap { name: Vec<u16>, will_transfer: bool },
    /// `GUI:LocalPlayerNoMap` / `GUI:LocalPlayerNoMapWillTransfer`.
    LocalPlayerNoMap { will_transfer: bool },
    /// `LAN:GameStartTimerSingular` / `LAN:GameStartTimerPlural`.
    GameStartTimer { seconds: i32 },
    /// `GUI:CouldNotTransferMap`.
    CouldNotTransferMap,
    /// `LAN:TooManyPlayers`.
    TooManyPlayers { max: i32 },
    /// `GUI:NeedHumanPlayers`.
    NeedHumanPlayers,
    /// `LAN:NeedMorePlayers`.
    NeedMorePlayers { count: i32 },
    /// `LAN:NeedMoreTeams`.
    NeedMoreTeams,
    /// `GUI:SandboxMode`.
    SandboxMode,
    /// `GUI:NotifiedStartIntent`.
    NotifiedStartIntent,
    /// Not in retail: the start check found a player whose build or content
    /// checksum was not confirmed to match ours.
    ChecksumMismatch { name: Vec<u16> },
    /// Not in retail: the host refused our join with `RET_CRC_MISMATCH` and
    /// sent its checksums ([`read_host_checksums`]): which of ours differ.
    /// `build` is `exe_crc` (the simulation's source), `content` is
    /// `ini_crc` (the game data). Follows the join's
    /// [`LanEvent::GameJoin`].
    JoinChecksumMismatch { build: bool, content: bool },
}

/// Which LAN menu the shell shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LanMenu {
    Lobby,
    GameOptions,
}

/// What a peer needs to start the game network once `OnGameStart` runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanGameStart {
    /// The game after `startGame(0)`: open slots closed, every slot's IP and
    /// port filled in for `Network::parseUserList`.
    pub game: GameInfo,
    /// `GameInfoToAsciiString` of that game, the replay header's options.
    pub options: Vec<u8>,
    /// Our slot.
    pub local_slot: i32,
    /// `TheNetwork->setLocalAddress(m_localIP, 8088)`.
    pub local_ip: u32,
    pub local_port: u16,
    /// `InitGameLogicRandom(seed)`.
    pub seed: i32,
    /// Not in retail: the capabilities every human in the game shares, as
    /// the host announced them with `MSG_GAME_START` (none from a retail
    /// host).
    pub capabilities: Capabilities,
    /// Not in retail: the network profile those capabilities select.
    pub net_profile: NetProfile,
}

/// Where the capability block sits in a lobby message's union: its last
/// [`CAPABILITY_BLOCK_LEN`] bytes, past every member retail reads for
/// `MSG_REQUEST_JOIN` (`GameToJoin`, 35 bytes) and `MSG_GAME_START` (none).
/// Retail sends those bytes as uninitialised stack and never reads them.
pub const CAPABILITY_OFFSET: usize = LAN_MESSAGE_BODY_SIZE - CAPABILITY_BLOCK_LEN;

fn write_capabilities(msg: &mut LanMessage, caps: Capabilities) {
    msg.body[CAPABILITY_OFFSET..].copy_from_slice(&caps.encode());
}

/// The capability block of `msg`, if a port peer wrote one.
pub fn read_capabilities(msg: &LanMessage) -> Option<Capabilities> {
    Capabilities::decode(&msg.body[CAPABILITY_OFFSET..])
}

/// Not in retail: the tag of the host's checksums in a `RET_CRC_MISMATCH`
/// deny, so the joiner can say whether the build or the content differs.
pub const CHECKSUM_MAGIC: [u8; 8] = *b"IrnDnsCk";
/// The tag, then the host's `exe_crc` and `ini_crc`, little-endian.
pub const CHECKSUM_BLOCK_LEN: usize = CHECKSUM_MAGIC.len() + 8;
/// Where the checksum block sits in a `MSG_JOIN_DENY`'s union: just before
/// the capability block, far past `GameNotJoined` (46 bytes), the only
/// member retail reads. Retail leaves those bytes zero.
pub const CHECKSUM_OFFSET: usize = CAPABILITY_OFFSET - CHECKSUM_BLOCK_LEN;

fn write_host_checksums(msg: &mut LanMessage, exe_crc: u32, ini_crc: u32) {
    let block = &mut msg.body[CHECKSUM_OFFSET..CAPABILITY_OFFSET];
    block[..8].copy_from_slice(&CHECKSUM_MAGIC);
    block[8..12].copy_from_slice(&exe_crc.to_le_bytes());
    block[12..16].copy_from_slice(&ini_crc.to_le_bytes());
}

/// The host's `(exe_crc, ini_crc)` in a deny, if a port host wrote them.
pub fn read_host_checksums(msg: &LanMessage) -> Option<(u32, u32)> {
    let block = &msg.body[CHECKSUM_OFFSET..CAPABILITY_OFFSET];
    if block[..8] != CHECKSUM_MAGIC {
        return None;
    }
    let word =
        |at: usize| u32::from_le_bytes([block[at], block[at + 1], block[at + 2], block[at + 3]]);
    Some((word(8), word(12)))
}

/// The `On*` callbacks' GUI work and a few menu-level outcomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanEvent {
    /// `OnGameList` while in the lobby.
    GameList,
    /// `OnPlayerList` (also via `OnNameChange`) while in the lobby.
    PlayerList,
    /// `OnGameCreate`.
    GameCreate { result: ReturnType },
    /// `OnGameJoin`; anything but OK or busy shows a message box.
    GameJoin { result: ReturnType },
    /// `OnPlayerJoin` (host only).
    PlayerJoin { slot: i32, name: Vec<u16> },
    /// `OnHostLeave`.
    HostLeave,
    /// `OnPlayerLeave` for someone else.
    PlayerLeave { name: Vec<u16> },
    /// The shell pushes or pops a LAN menu.
    MenuChange { menu: LanMenu },
    /// `OnAccept`.
    Accept { ip: u32, accepted: bool },
    /// `OnHasMap`.
    HasMap { ip: u32, has_map: bool },
    /// `OnChat`.
    Chat {
        name: Vec<u16>,
        ip: u32,
        message: Vec<u16>,
        chat_type: ChatType,
    },
    /// A system text shown as `LANCHAT_SYSTEM` chat.
    System(SystemMessage),
    /// `OnGameStartTimer`.
    GameStartTimer { seconds: i32 },
    /// `lanUpdateSlotList`.
    SlotListChanged,
    /// `updateGameOptions`.
    GameOptionsChanged,
    /// `LANSocketErrorDetected`: the lobby shows an error and backs out.
    SocketError,
    /// `OnGameStart` succeeded; hand this to the game network.
    GameStart(Box<LanGameStart>),
}

/// A game in the lobby's list. Ids stay valid while the game is listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GameId(u64);

#[derive(Debug, Clone)]
struct ListedGame {
    id: GameId,
    game: LanGameInfo,
}

/// `UnicodeString::trim` (`iswspace` on both ends).
fn trim_wide(text: &[u16]) -> Vec<u16> {
    let is_space = |unit: &u16| matches!(*unit, 0x20 | 0x09..=0x0d);
    let start = text.iter().position(|u| !is_space(u)).unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|u| !is_space(u))
        .map_or(start, |end| end + 1);
    text[start..end].to_vec()
}

/// `AsciiString::nextToken(&key, "=")`: returns the key and leaves the rest
/// starting at the `=`.
fn split_key(options: &[u8]) -> (&[u8], &[u8]) {
    let start = options
        .iter()
        .position(|b| *b != b'=')
        .unwrap_or(options.len());
    let end = options[start..]
        .iter()
        .position(|b| *b == b'=')
        .map_or(options.len(), |offset| start + offset);
    if end > start {
        (&options[start..end], &options[end..])
    } else {
        (&[], &[])
    }
}

/// `str() + 1` on the remainder after [`split_key`]. An empty `AsciiString`
/// is a one-byte NUL buffer, so `+1` reads past it; it reads as empty here.
fn after_separator(rest: &[u8]) -> &[u8] {
    rest.get(1..).unwrap_or(&[])
}

fn c_atoi(bytes: &[u8]) -> i32 {
    let mut index = 0;
    while bytes
        .get(index)
        .is_some_and(|b| matches!(*b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r'))
    {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let mut value = 0i32;
    while let Some(&byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add(i32::from(byte - b'0'));
        index += 1;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

fn widen(bytes: &[u8]) -> Vec<u16> {
    bytes.iter().map(|b| u16::from(*b)).collect()
}

/// `LANAPI`.
pub struct LanApi {
    config: LanConfig,
    cache: Option<Box<dyn MapCache>>,
    transport: Transport,
    incoming: VecDeque<crate::transport::TransportMessage>,
    events: Vec<LanEvent>,

    lobby_players: Vec<LanPlayer>,
    games: Vec<ListedGame>,
    next_game_id: u64,
    name: Vec<u16>,
    user_name: Vec<u8>,
    host_name: Vec<u8>,
    game_start_time: u32,
    game_start_seconds: i32,
    pending_action: PendingAction,
    expiration: u32,
    action_timeout: u32,
    direct_connect_remote_ip: u32,
    last_resend_time: u32,
    is_in_lan_menu: bool,
    in_lobby: bool,
    current_game: Option<GameId>,
    local_ip: u32,
    last_update: u32,
    last_gameopt: Vec<u8>,
    is_active: bool,
    /// Retail's `TheNetwork->isPacketRouter()`, consulted by the in-game
    /// announce replies.
    pub is_packet_router: bool,

    /// `LANbuttonPushed`.
    button_pushed: bool,
    menu: LanMenu,
    pending_menu_init: Option<LanMenu>,
    /// Not in retail: what this peer advertises in its join requests and
    /// (as host) puts into the start negotiation.
    capabilities: Capabilities,
    /// Not in retail: the capabilities the host announced for the game
    /// being started.
    game_capabilities: Capabilities,
}

impl LanApi {
    /// `LANAPI::LANAPI`. Nothing is bound until [`LanApi::open_lobby`].
    pub fn new(config: LanConfig, cache: Option<Box<dyn MapCache>>) -> Self {
        Self {
            local_ip: config.local_ip,
            config,
            cache,
            transport: Transport::new(),
            incoming: VecDeque::new(),
            events: Vec::new(),
            lobby_players: Vec::new(),
            games: Vec::new(),
            next_game_id: 1,
            name: Vec::new(),
            user_name: Vec::new(),
            host_name: Vec::new(),
            game_start_time: 0,
            game_start_seconds: 0,
            pending_action: PendingAction::None,
            expiration: 0,
            action_timeout: ACTION_TIMEOUT,
            direct_connect_remote_ip: 0,
            last_resend_time: 0,
            is_in_lan_menu: true,
            in_lobby: true,
            current_game: None,
            last_update: 0,
            last_gameopt: Vec::new(),
            is_active: true,
            is_packet_router: false,
            button_pushed: false,
            menu: LanMenu::Lobby,
            pending_menu_init: None,
            capabilities: Capabilities::LOCAL,
            game_capabilities: Capabilities::default(),
        }
    }

    /// What this peer advertises (default: everything this build has).
    /// Advertising none makes every game it is in play exactly retail.
    pub fn set_capabilities(&mut self, capabilities: Capabilities) {
        self.capabilities = capabilities;
    }

    /// What this peer advertises.
    pub fn capabilities(&self) -> Capabilities {
        self.capabilities
    }

    fn cache(&self) -> Option<&dyn MapCache> {
        self.cache.as_deref()
    }

    // ---------------------------------------------------------------------
    // Accessors

    pub fn config(&self) -> &LanConfig {
        &self.config
    }

    /// `GetLocalIP`.
    pub fn local_ip(&self) -> u32 {
        self.local_ip
    }

    /// `GetMyName`.
    pub fn my_name(&self) -> &[u16] {
        &self.name
    }

    pub fn in_lobby(&self) -> bool {
        self.in_lobby
    }

    pub fn menu(&self) -> LanMenu {
        self.menu
    }

    pub fn pending_action(&self) -> PendingAction {
        self.pending_action
    }

    /// `m_lobbyPlayers`, in retail's list order.
    pub fn lobby_players(&self) -> &[LanPlayer] {
        &self.lobby_players
    }

    /// `m_games`, in retail's list order.
    pub fn games(&self) -> impl Iterator<Item = (GameId, &LanGameInfo)> {
        self.games.iter().map(|listed| (listed.id, &listed.game))
    }

    pub fn game(&self, id: GameId) -> Option<&LanGameInfo> {
        self.games
            .iter()
            .find(|listed| listed.id == id)
            .map(|listed| &listed.game)
    }

    /// `GetMyGame`.
    pub fn my_game(&self) -> Option<&LanGameInfo> {
        self.current_game.and_then(|id| self.game(id))
    }

    /// `GetMyGame` for the menus' direct edits (map choice, slot states).
    pub fn my_game_mut(&mut self) -> Option<&mut LanGameInfo> {
        let id = self.current_game?;
        self.game_mut(id)
    }

    fn game_mut(&mut self, id: GameId) -> Option<&mut LanGameInfo> {
        self.games
            .iter_mut()
            .find(|listed| listed.id == id)
            .map(|listed| &mut listed.game)
    }

    /// The current game; only call where retail has checked it.
    fn cur(&self) -> &LanGameInfo {
        self.my_game().expect("current game")
    }

    fn cur_mut(&mut self) -> &mut LanGameInfo {
        self.my_game_mut().expect("current game")
    }

    /// Drains the queued callbacks.
    pub fn take_events(&mut self) -> Vec<LanEvent> {
        std::mem::take(&mut self.events)
    }

    fn emit(&mut self, event: LanEvent) {
        self.events.push(event);
    }

    // ---------------------------------------------------------------------
    // Lifecycle

    /// `LanLobbyMenuInit` on first entry: `TheLAN->init()`, `SetLocalIP`,
    /// `RequestSetName(defaultName)` and `RequestLocations()`.
    pub fn open_lobby(&mut self, now: u32) -> io::Result<()> {
        self.button_pushed = false;
        self.init_state();
        self.transport.reset();
        let bind_ip = self.config.bind_ip.unwrap_or(self.local_ip);
        self.transport.init(bind_ip, self.config.lobby_port)?;
        self.transport.allow_broadcasts(true);
        self.menu = LanMenu::Lobby;
        self.lobby_menu_requests(now);
        Ok(())
    }

    fn lobby_menu_requests(&mut self, now: u32) {
        let mut default_name = self.config.prefs.user_name.clone();
        default_name.truncate(LAN_PLAYER_NAME_LENGTH);
        self.request_set_name(&default_name, now);
        self.request_locations();
    }

    /// `LANAPI::init` minus the socket (see [`LanApi::open_lobby`]).
    fn init_state(&mut self) {
        self.game_start_time = 0;
        self.game_start_seconds = 0;
        self.pending_action = PendingAction::None;
        self.expiration = 0;
        self.in_lobby = true;
        self.is_in_lan_menu = true;
        self.current_game = None;
        self.direct_connect_remote_ip = 0;
        self.last_gameopt.clear();
        self.user_name = self.config.user_name.clone();
        self.host_name = self.config.host_name.clone();
    }

    /// `LANAPI::reset`.
    pub fn reset(&mut self) {
        if self.in_lobby {
            let mut msg = LanMessage::new(LanMessageType::RequestLobbyLeave);
            self.fill_in_lan_message(&mut msg);
            self.send_message(&msg, 0);
        }
        self.pump_transport();
        self.games.clear();
        self.lobby_players.clear();
        self.direct_connect_remote_ip = 0;
        self.pending_action = PendingAction::None;
        self.expiration = 0;
        self.in_lobby = true;
        self.is_in_lan_menu = true;
        self.current_game = None;
    }

    /// `LANAPI::setIsActive`.
    pub fn set_is_active(&mut self, is_active: bool) {
        if is_active != self.is_active
            && !is_active
            && !self.in_lobby
            && self.current_game.is_some()
        {
            let mut msg = LanMessage::new(LanMessageType::Inactive);
            self.fill_in_lan_message(&mut msg);
            self.send_message(&msg, 0);
        }
        self.is_active = is_active;
    }

    /// `m_transport->update()`: sends and receives now; what arrived is
    /// handled by the next [`LanApi::update`].
    fn pump_transport(&mut self) -> bool {
        let ok = self.transport.update();
        self.incoming.extend(self.transport.take_incoming());
        ok
    }

    // ---------------------------------------------------------------------
    // Shell

    fn shell_push_game_options(&mut self) {
        // `LanLobbyMenuShutdown` runs as the push starts.
        self.request_lobby_leave(true);
        self.menu = LanMenu::GameOptions;
        self.pending_menu_init = Some(LanMenu::GameOptions);
        self.emit(LanEvent::MenuChange {
            menu: LanMenu::GameOptions,
        });
    }

    fn shell_pop_to_lobby(&mut self) {
        // `LanGameOptionsMenuShutdown`.
        self.reset_game_start_timer();
        self.menu = LanMenu::Lobby;
        self.pending_menu_init = Some(LanMenu::Lobby);
        self.emit(LanEvent::MenuChange {
            menu: LanMenu::Lobby,
        });
    }

    fn run_menu_init(&mut self, menu: LanMenu, now: u32) {
        match menu {
            LanMenu::Lobby => {
                // `LanLobbyMenuInit` on return: reset, init, name, locations.
                self.button_pushed = false;
                self.reset();
                self.init_state();
                self.lobby_menu_requests(now);
            }
            LanMenu::GameOptions => self.game_options_menu_init(now),
        }
    }

    // ---------------------------------------------------------------------
    // Sending

    /// `LANAPI::sendMessage`.
    fn send_message(&mut self, msg: &LanMessage, ip: u32) {
        let bytes = msg.to_bytes();
        let port = self.config.lobby_port;
        if ip != 0 {
            self.transport.queue_send(ip, port, &bytes);
        } else if let Some(game) = self.my_game().filter(|game| game.is_direct_connect) {
            let local_slot = game.local_slot_num();
            let targets: Vec<u32> = (0..MAX_SLOTS)
                .filter(|i| *i as i32 != local_slot && game.slot(*i).is_human())
                .map(|i| game.ip(i))
                .collect();
            for target in targets {
                self.transport.queue_send(target, port, &bytes);
            }
        } else {
            for target in self.config.broadcast_addrs.clone() {
                self.transport.queue_send(target, port, &bytes);
            }
        }
    }

    /// `LANAPI::fillInLANMessage`.
    pub fn fill_in_lan_message(&self, msg: &mut LanMessage) {
        wcsncpy(&mut msg.name, &self.name, LAN_PLAYER_NAME_LENGTH);
        msg.name[LAN_PLAYER_NAME_LENGTH] = 0;
        strncpy(&mut msg.user_name, &self.user_name, LAN_LOGIN_NAME_LENGTH);
        msg.user_name[LAN_LOGIN_NAME_LENGTH] = 0;
        strncpy(&mut msg.host_name, &self.host_name, LAN_HOST_NAME_LENGTH);
        msg.host_name[LAN_HOST_NAME_LENGTH] = 0;
    }

    fn game_name_field(name: &[u16]) -> [u16; LAN_GAME_NAME_LENGTH + 1] {
        let mut field = [0u16; LAN_GAME_NAME_LENGTH + 1];
        wcsncpy(&mut field, name, LAN_GAME_NAME_LENGTH);
        field[LAN_GAME_NAME_LENGTH] = 0;
        field
    }

    fn options_field(options: &[u8]) -> [u8; LAN_MAX_OPTIONS_LENGTH + 1] {
        let mut field = [0u8; LAN_MAX_OPTIONS_LENGTH + 1];
        strncpy(&mut field, options, LAN_MAX_OPTIONS_LENGTH);
        field
    }

    fn current_name(&self) -> Vec<u16> {
        self.my_game()
            .map(|game| game.name.clone())
            .unwrap_or_default()
    }

    // ---------------------------------------------------------------------
    // Helpers ported from LANGameInfo.cpp

    /// `AmIHost`.
    pub fn am_i_host(&self) -> bool {
        self.my_game()
            .is_some_and(|game| game.ip(0) == self.local_ip)
    }

    /// `GenerateGameOptionsString`: empty unless we host.
    pub fn generate_game_options_string(&self) -> Vec<u8> {
        match self.my_game() {
            Some(game) if game.am_i_host() => game.to_ascii_string(),
            _ => Vec::new(),
        }
    }

    /// `LANGameInfo::resetAccepted` on our game, with its
    /// `TheLAN->ResetGameStartTimer()`.
    fn reset_accepted_current(&mut self) {
        self.reset_game_start_timer();
        if let Some(game) = self.my_game_mut() {
            game.reset_accepted();
        }
    }

    /// `ParseGameOptionsString` (`LANGameInfo.cpp:253-319`).
    fn parse_game_options_string(&mut self, id: GameId, options: &[u8], now: u32) -> bool {
        let am_i_host = self.am_i_host();
        let cache = self.cache.take();
        let Some(game) = self.game_mut(id) else {
            self.cache = cache;
            return false;
        };
        let old_local = if game.is_in_game() {
            game.local_slot_num()
        } else {
            -1
        };
        let was_in_game = old_local >= 0;
        let old_map_crc = game.info.map_crc;
        let mut old_users: Vec<(Vec<u16>, Vec<u16>, Vec<u16>)> = Vec::new();
        for index in 0..MAX_SLOTS {
            if game.slot(index).is_human() {
                let name = game.slot(index).name.clone();
                let extra = &game.lan_slots[index];
                // `std::map::operator[]` keeps the last value per name.
                old_users.retain(|(n, _, _)| *n != name);
                old_users.push((name, extra.login.clone(), extra.host.clone()));
            }
        }
        let ok = game.parse_ascii_string(options, cache.as_deref());
        let mut send_has_map = false;
        if ok {
            let new_local = if game.is_in_game() {
                game.local_slot_num()
            } else {
                -1
            };
            let is_in_game = new_local >= 0;
            if !am_i_host
                && is_in_game
                && ((old_map_crc ^ game.info.map_crc) != 0 || (!was_in_game && is_in_game))
            {
                send_has_map = true;
            }
            for index in 0..MAX_SLOTS {
                if game.slot(index).is_human() {
                    game.lan_slots[index].last_heard = now;
                    let name = game.slot(index).name.clone();
                    if let Some((_, login, host)) = old_users.iter().find(|(n, _, _)| *n == name) {
                        game.lan_slots[index].login = login.clone();
                        game.lan_slots[index].host = host.clone();
                    }
                }
            }
        }
        self.cache = cache;
        if send_has_map {
            self.request_has_map();
            self.emit(LanEvent::SlotListChanged);
            self.emit(LanEvent::GameOptionsChanged);
        }
        ok
    }

    // ---------------------------------------------------------------------
    // Lists

    /// `LANAPI::LookupGame`.
    pub fn lookup_game(&self, name: &[u16]) -> Option<GameId> {
        self.games
            .iter()
            .find(|listed| listed.game.name == name)
            .map(|listed| listed.id)
    }

    /// `LANAPI::LookupGameByListOffset`.
    pub fn lookup_game_by_list_offset(&self, offset: i32) -> Option<GameId> {
        if offset < 0 {
            return None;
        }
        self.games.get(offset as usize).map(|listed| listed.id)
    }

    /// `LANAPI::LookupPlayer`.
    pub fn lookup_player(&self, ip: u32) -> Option<&LanPlayer> {
        self.lobby_players.iter().find(|player| player.ip == ip)
    }

    /// `LANAPI::addGame`: before the head if it sorts first (no case), else
    /// after the run of games whose names sort after it.
    fn add_game(&mut self, game: LanGameInfo) -> GameId {
        let id = GameId(self.next_game_id);
        self.next_game_id += 1;
        let listed = ListedGame { id, game };
        if self.games.is_empty()
            || compare_no_case(&listed.game.name, &self.games[0].game.name).is_lt()
        {
            self.games.insert(0, listed);
        } else {
            let mut at = 0;
            while at + 1 < self.games.len()
                && compare_no_case(&self.games[at + 1].game.name, &listed.game.name).is_gt()
            {
                at += 1;
            }
            self.games.insert(at + 1, listed);
        }
        id
    }

    /// `LANAPI::removeGame`. Retail leaves `m_currentGame` dangling when it
    /// is removed without being cleared; this forgets it.
    fn remove_game(&mut self, id: GameId) {
        self.games.retain(|listed| listed.id != id);
        if self.current_game == Some(id) {
            self.current_game = None;
        }
    }

    /// `LANAPI::addPlayer`, the same ordering as `addGame`.
    fn add_player(&mut self, player: LanPlayer) {
        if self.lobby_players.is_empty()
            || compare_no_case(&player.name, &self.lobby_players[0].name).is_lt()
        {
            self.lobby_players.insert(0, player);
        } else {
            let mut at = 0;
            while at + 1 < self.lobby_players.len()
                && compare_no_case(&self.lobby_players[at + 1].name, &player.name).is_gt()
            {
                at += 1;
            }
            self.lobby_players.insert(at + 1, player);
        }
    }

    /// The `LookupPlayer` / `removePlayer` / `addPlayer` refresh every
    /// announce handler shares.
    fn refresh_player(
        &mut self,
        ip: u32,
        name: Vec<u16>,
        host: Vec<u16>,
        login: Vec<u16>,
        now: u32,
    ) {
        let position = self.lobby_players.iter().position(|p| p.ip == ip);
        let mut player = match position {
            Some(position) => self.lobby_players.remove(position),
            None => LanPlayer {
                ip,
                ..LanPlayer::default()
            },
        };
        player.name = name;
        player.host = host;
        player.login = login;
        player.last_heard = now;
        self.add_player(player);
        self.on_name_change();
    }

    // ---------------------------------------------------------------------
    // update

    /// `LANAPI::update`, called every frame by the LAN menus. Runs at most
    /// every [`LAN_API_UPDATE_DELAY`] ms.
    pub fn update(&mut self, now: u32) -> Vec<LanEvent> {
        if let Some(menu) = self.pending_menu_init.take() {
            self.run_menu_init(menu, now);
        }
        if self.button_pushed {
            return self.take_events();
        }
        if now > self.last_update.wrapping_add(LAN_API_UPDATE_DELAY) {
            self.last_update = now;
        } else {
            return self.take_events();
        }

        if !self.pump_transport() && self.is_in_lan_menu {
            // The lobby menu shows the error and clears the flag at once.
            self.emit(LanEvent::SocketError);
        }

        while !self.button_pushed {
            let Some(packet) = self.incoming.pop_front() else {
                break;
            };
            let sender = packet.addr;
            if sender == self.local_ip {
                continue;
            }
            let msg = LanMessage::from_bytes(&packet.data);
            self.dispatch(&msg, sender, now);
        }
        if self.button_pushed {
            return self.take_events();
        }

        if now > RESEND_DELTA.wrapping_add(self.last_resend_time) {
            self.last_resend_time = now;
            if self.in_lobby {
                let name = self.name.clone();
                self.request_set_name(&name, now);
            } else if self.my_game().is_some_and(|g| !g.is_game_in_progress()) {
                if self.am_i_host() {
                    let options = self.generate_game_options_string();
                    self.request_game_options(&options, true, 0, now);
                    self.request_game_announce();
                } else {
                    let mut text = b"User=".to_vec();
                    text.extend_from_slice(&self.user_name);
                    self.request_game_options(&text, true, 0, now);
                    let mut text = b"Host=".to_vec();
                    text.extend_from_slice(&self.host_name);
                    self.request_game_options(&text, true, 0, now);
                    self.request_game_options(b"HELLO", false, 0, now);
                }
            } else if self.current_game.is_some() {
                self.request_game_announce();
            }
        }

        // Weed out people and games we haven't heard from in a while.
        let before = self.lobby_players.len();
        self.lobby_players
            .retain(|p| p.last_heard.wrapping_add(RESEND_DELTA * 2) >= now);
        let player_list_changed = self.lobby_players.len() != before;
        let before = self.games.len();
        let current = self.current_game;
        self.games.retain(|listed| {
            Some(listed.id) == current
                || listed.game.last_heard.wrapping_add(RESEND_DELTA * 2) >= now
        });
        let game_list_changed = self.games.len() != before;

        if self.my_game().is_some_and(|g| !g.is_game_in_progress()) {
            if !self.am_i_host() && self.cur().last_heard.wrapping_add(RESEND_DELTA * 16) < now {
                // The host went quiet: fake its leave message.
                let mut msg = LanMessage::new(LanMessageType::RequestGameLeave);
                self.fill_in_lan_message(&mut msg);
                let host_name = self.cur().player_name(0).to_vec();
                wcsncpy(&mut msg.name, &host_name, LAN_PLAYER_NAME_LENGTH);
                msg.name[LAN_PLAYER_NAME_LENGTH] = 0;
                let host_ip = self.cur().ip(0);
                self.handle_request_game_leave(&msg, host_ip, now);
                let local_ip = self.local_ip;
                self.on_chat(
                    Vec::new(),
                    local_ip,
                    None,
                    ChatType::System,
                    Some(SystemMessage::HostNotResponding),
                );
            } else if self.am_i_host() {
                for p in 1..MAX_SLOTS {
                    let Some(game) = self.my_game() else { break };
                    if game.ip(p) != 0
                        && game.player_last_heard(p).wrapping_add(RESEND_DELTA * 8) < now
                    {
                        let name = game.player_name(p).to_vec();
                        let ip = game.ip(p);
                        let mut msg = LanMessage::new(LanMessageType::RequestGameLeave);
                        self.fill_in_lan_message(&mut msg);
                        wcsncpy(&mut msg.name, &name, LAN_PLAYER_NAME_LENGTH);
                        msg.name[LAN_PLAYER_NAME_LENGTH] = 0;
                        self.handle_request_game_leave(&msg, ip, now);
                        let local_ip = self.local_ip;
                        self.on_chat(
                            Vec::new(),
                            local_ip,
                            None,
                            ChatType::System,
                            Some(SystemMessage::PlayerDropped { name }),
                        );
                    }
                }
            }
        }

        if player_list_changed {
            self.on_player_list();
        }
        if game_list_changed {
            self.on_game_list();
        }

        // Time out old actions.
        if self.pending_action != PendingAction::None && now > self.expiration {
            match self.pending_action {
                PendingAction::Join | PendingAction::JoinDirectConnect => {
                    self.on_game_join(ReturnType::Timeout, now);
                    self.pending_action = PendingAction::None;
                    self.current_game = None;
                    self.in_lobby = true;
                }
                PendingAction::Leave => {
                    let name = self.name.clone();
                    self.on_player_leave(&name, now);
                    self.pending_action = PendingAction::None;
                    self.current_game = None;
                    self.in_lobby = true;
                }
                PendingAction::None => {}
            }
        }

        // Send out "game starting" messages.
        if self.game_start_time != 0 && self.game_start_seconds != 0 && self.game_start_time <= now
        {
            let seconds = self.game_start_seconds;
            self.request_game_start_timer(seconds, now);
        } else if self.game_start_time != 0 && self.game_start_time <= now {
            self.reset_game_start_timer();
            self.request_game_start(now);
        }

        self.take_events()
    }

    fn dispatch(&mut self, msg: &LanMessage, sender: u32, now: u32) {
        use LanMessageType::*;
        match msg.kind() {
            Some(RequestLocations) => self.handle_request_locations(msg, sender, now),
            Some(GameAnnounce) => self.handle_game_announce(msg, sender, now),
            Some(LobbyAnnounce) => self.handle_lobby_announce(msg, sender, now),
            Some(RequestGameInfo) => self.handle_request_game_info(sender),
            Some(RequestJoin) => self.handle_request_join(msg, sender, now),
            Some(JoinAccept) => self.handle_join_accept(msg, sender, now),
            Some(JoinDeny) => self.handle_join_deny(msg, now),
            Some(RequestGameLeave) => self.handle_request_game_leave(msg, sender, now),
            Some(RequestLobbyLeave) => self.handle_request_lobby_leave(sender),
            Some(SetAccept) => self.handle_set_accept(msg, sender, now),
            Some(MapAvailability) => self.handle_has_map(msg, sender),
            Some(Chat) => self.handle_chat(msg, sender, now),
            Some(GameStart) => self.handle_game_start(msg, sender, now),
            Some(GameStartTimer) => self.handle_game_start_timer(msg, sender),
            Some(GameOptions) => self.handle_game_options(msg, sender, now),
            Some(Inactive) => self.handle_in_active(msg, sender, now),
            // "Unknown LAN message type".
            None => {}
        }
    }

    // ---------------------------------------------------------------------
    // Requests (LANAPI.cpp)

    // ---------------------------------------------------------------------
    // Handlers (LANAPIhandlers.cpp)

    // ---------------------------------------------------------------------
    // Callbacks (LANAPICallbacks.cpp)

    // ---------------------------------------------------------------------
    // Game options menu handlers (LanGameOptionsMenu.cpp)
}

/// `FirewallHelperClass::FIREWALL_TYPE_DESTINATION_PORT_DELTA`, the top of
/// the NAT range `OnGameOptions` accepts.
pub const FIREWALL_TYPE_DESTINATION_PORT_DELTA: i32 = 64;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_split_matches_next_token() {
        assert_eq!(split_key(b"Color=3"), (&b"Color"[..], &b"=3"[..]));
        assert_eq!(after_separator(split_key(b"User=bob").1), b"bob");
        assert_eq!(split_key(b"HELLO"), (&b"HELLO"[..], &b""[..]));
        assert_eq!(c_atoi(b"-1"), -1);
    }

    #[test]
    fn trim_strips_both_ends() {
        let text: Vec<u16> = "  Ann \t".encode_utf16().collect();
        assert_eq!(String::from_utf16(&trim_wide(&text)).unwrap(), "Ann");
    }
}
