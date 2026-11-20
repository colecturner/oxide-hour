// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A LAN game: the lobby's [`LanGameStart`] started as retail's `GAME_LAN`
//! and run in lockstep through `oxide_hour_net`'s `Network`.
//!
//! The loop is retail's `GameEngine::update` with the globals explicit:
//! the client's messages for the frame (`on_frame` stands in for the
//! client and its input) go to `Network::update`, and only when
//! `isFrameDataReady` does `GameLogic::update` run, on exactly the commands
//! the network relayed for the frame. Otherwise the loop sleeps about a
//! millisecond and services the network again.
//!
//! The logic CRC runs at `GameInfo::getCRCInterval` frames in the network
//! mode of [`update_network_frame`]: the computed CRC goes out as
//! `MSG_LOGIC_CRC(crc, FALSE)` through the network like any command
//! (`GameLogic.cpp:3650-3676`), each peer caches the human players' CRCs
//! when they execute and compares them after the frame's commands
//! (`GameLogic::processCommandList`, `GameLogic.cpp:2540-2605`). A mismatch
//! sets `Network::setSawCRCMismatch`; as in retail the game keeps running
//! and later intervals are no longer compared. Every peer executes the CRC
//! messages on the same frame, so all of them report the mismatch on the
//! same frame. Phase-2 recovery can hang off [`LanGameEvent::CrcMismatch`].
//!
//! ## Deviations from retail
//!
//! - Messages outside the network range that `on_frame` appends are
//!   dropped: retail's logic dispatches them locally, but the port's client
//!   sends only network commands, and a local-only message would make the
//!   peers diverge.
//! - The display frame rate `Network` averages is not a render rate (the
//!   port's viewer renders inside `on_frame`); [`LanGameOptions::display_fps`]
//!   fixes it, else it is the rate the loop could sustain, one second over
//!   the time spent in `on_frame` and the logic frame.
//! - A `crc_interval` that is not positive uses `NET_CRC_INTERVAL` (retail
//!   would divide by zero).
//! - `Network::setSlotLastFrameInGame` is called for a defeated AI slot
//!   after the frame that defeated it, from the logic's `is_defeated`.
//! - `on_frame` returning `false` is the disconnect screen's quit
//!   (`Network::quitGame`); the loop then services the network for up to
//!   two seconds so the peers get our last packets, and ends. Under
//!   `NetProfile::Enhanced` that quit lets the others finish our frames
//!   first (`Network::quit_game`), so it cannot desync them; the quit
//!   menu's exit ([`exit_game`]) is the retail-exact, frame-synchronised
//!   leave.
//!
//! ## Not in retail
//!
//! - `LanGameStart::net_profile` (negotiated in the lobby) picks the
//!   network's `NetProfile`; `Retail` is retail's exact behaviour.
//! - Under `Enhanced` a quitting player's missing CRC on or after its last
//!   counted frame is no CRC mismatch (`Network::crc_excused_slots`, into
//!   `NetworkCrc::slot_crc_excused`): it left before computing that CRC,
//!   and retail's "Not enough CRCs!" would report a desync nobody has. Any
//!   other missing CRC is still a mismatch.
//! - With `CAP_REJOIN` negotiated, the game serves rejoins on TCP at the
//!   game address and records the execution frame of every CRC it sends;
//!   [`rejoin_lan_game_with`] is the returning side.
//! - [`LanGameOptions::link`] simulates a bad link, for tests.
//! - Desync recovery ([`crate::lan_recovery`]): under `NetProfile::Enhanced`
//!   with `CAP_RECOVERY` negotiated, a CRC mismatch holds every peer at the
//!   next frame while the host's logic snapshot replaces the others', then
//!   the game goes on in step. The replay simply continues: it records
//!   commands, which every peer executes identically, so the host's state
//!   is what playing it back reproduces; its header keeps the desync flag.
//! - A desync writes a [`crate::desync_report`] into
//!   [`LanGameOptions::replay_dir`]: the failed validation and the CRC dump
//!   of the CRC frame our compared CRC came from. The loop builds that dump
//!   on every CRC frame and keeps the last three.
//!
//! ## The replay
//!
//! As retail's `RecorderClass` does, the game is recorded as it runs into
//! [`LanGameOptions::replay_dir`] ([`crate::lan_replay`]): every
//! network-range command the logic executes (the logic CRCs included) on
//! the frame it executes, then `MSG_CLEAR_GAME_DATA` when the game ends
//! (quit, exit or game over; not after a logic error), with the header's
//! desync and disconnect flags set as they happen. The recording is
//! finished on every exit path, an error included.
//!
//! ## The end of a game
//!
//! Retail ends a LAN game from the logic: the multiplayer scripts'
//! `VICTORY` or `DEFEAT` (`ScriptActions::doVictory`, `doDefeat`) start
//! the end-game timer, and when it runs out `ScriptEngine::update` appends
//! `MSG_CLEAR_GAME_DATA` to `TheMessageStream` (`ScriptEngine.cpp:5538`).
//! The loop hands it to the network ahead of the frame's CRC, as the
//! logic's other stream messages, so `Network::processCommand` starts the
//! local player's leave and the game ends when the queues drain. The quit
//! menu's Surrender is [`surrender`]: the `MSG_SELF_DESTRUCT(TRUE)` it
//! sends through the network like any order.

use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use oxide_hour_formats::game_info::{GameInfo, GameSlot, SlotState, MAX_SLOTS, NET_CRC_INTERVAL};
use oxide_hour_formats::ini::engine_ini_crc;
use oxide_hour_formats::replay::ReplayArgument;
use oxide_hour_logic::command_list::{
    CommandList, GameMessage as LogicMessage, MessageArgument, ScheduledCommand,
};
use oxide_hour_logic::dispatch::misc::{NetworkCrc, NetworkCrcCheck};
use oxide_hour_logic::frame::{update_network_frame, FrameHooks, LogicCrc};
use oxide_hour_logic::logic_crc::{set_crc_debug, take_crc_debug, CrcDebug};
use oxide_hour_logic::player::GameMode;
use oxide_hour_net::command::{GameMessage as NetMessage, NetLocalStatus};
use oxide_hour_net::connection_manager::NetEvent;
use oxide_hour_net::frame_metrics::NetworkTiming;
use oxide_hour_net::lan::api::LanGameStart;
use oxide_hour_net::link_sim::{link_filter_by_source, LinkSpec, TcpLinkProxy, TcpStall};
use oxide_hour_net::network::{
    is_transfer_command, Network, MSG_CLEAR_GAME_DATA, MSG_FRAME_TICK, MSG_LOGIC_CRC,
};
use oxide_hour_net::profile::{Capabilities, NetProfile, CAP_MESH, CAP_REJOIN};
use oxide_hour_net::recovery::{RecoveryConfig, RecoveryEvent};
use oxide_hour_net::rejoin::{
    choose_rejoin_path, RejoinAccept, RejoinClient, RejoinDeny, RejoinPath, RejoinReadyHandle,
    RejoinRequest, RejoinServer, RejoinServerEvent, SnapshotFallback, SnapshotOffer,
    TransferProgress,
};
use oxide_hour_net::transport::TransportMessage;

use crate::headless::{start_game, InstallPaths, LiveFrame};

/// The build identity in [`lan_checksums`]' `exe_crc`. Bump it whenever a
/// change makes this build's simulation or network protocol incompatible
/// with the previous one.
pub const SIM_PROTOCOL_VERSION: u32 = 1;

/// The longest gap between two callbacks while the game waits.
pub const IDLE_CALLBACK_INTERVAL: Duration = Duration::from_millis(100);
/// The gap between idle callbacks while events are pending.
pub const IDLE_EVENT_INTERVAL: Duration = Duration::from_millis(16);

/// `PROGRESS_COMPLETE_TIMEOUT` (`GameLogic.h:363`): how long a peer may
/// stay silent while loading before the game starts without it.
const PROGRESS_COMPLETE_TIMEOUT: Duration = Duration::from_millis(60_000);

/// A wait for a frame's commands at least this long (network clock) is a
/// stall in [`LanGameSummary::stalls`]: three of retail's 30 Hz frames.
pub const STALL_THRESHOLD: Duration = Duration::from_millis(100);

/// `GameMessage::MSG_SELF_DESTRUCT`.
const MSG_SELF_DESTRUCT: i32 = oxide_hour_net::network::MSG_SELF_DESTRUCT;

/// Knobs for [`run_lan_game_with`].
#[derive(Debug, Clone, PartialEq)]
pub struct LanGameOptions {
    /// `TheGlobalData`'s network timing values.
    pub timing: NetworkTiming,
    /// The `TheDisplay->getAverageFPS()` reported to the network; `None`
    /// estimates it (see the module docs).
    pub display_fps: Option<f32>,
    /// The sleep while the next frame's commands are not ready.
    pub idle_sleep: Duration,
    /// A test knob: the network's clock runs this many times faster than
    /// real time (1 for play). Retail paces lockstep to at most 30 frames a
    /// second (the packet router hands the slowest player at most 30,
    /// `ConnectionManager::updateRunAhead`), so a soak test speeds the
    /// clock up instead; scale the `timing` timeouts by the same factor to
    /// keep them in real time.
    pub clock_scale: u32,
    /// A test knob: received game packets pass through this simulated
    /// link (on the network's clock).
    pub link: Option<LinkSpec>,
    /// A test knob: varies the link's random loss, jitter and bursts (each
    /// peer's stream is also seeded by its slot); 0 is the original stream.
    pub link_seed: u64,
    /// A test knob: the peer at this address (host order) sits behind this
    /// link instead of [`LanGameOptions::link`], both ways: it receives
    /// everything over it, and the others receive its packets over it.
    pub slow_peer: Option<(u32, LinkSpec)>,
    /// This build's `(exe_crc, ini_crc)` ([`lan_checksums`]): a rejoin
    /// request must carry the same.
    pub build_checksums: (u32, u32),
    /// Retail's `getReplayDir`: the game is recorded here as
    /// [`crate::lan_replay::LAST_REPLAY_FILE`] (and a timestamped copy), and
    /// a desync writes its [`crate::desync_report`] here. `None` records
    /// nothing. The default is [`crate::lan_replay::default_replay_dir`],
    /// `<user data>/Replays`.
    pub replay_dir: Option<std::path::PathBuf>,
    /// A test knob: this peer's desync-recovery restores fail
    /// ([`crate::lan_recovery::LanSnapshot::fail_restore`]).
    pub fail_restore: bool,
    /// Plays the Enhanced mesh when every human can and there are three or
    /// four of them. Off by default: it wins over a VPN but loses to the
    /// star on lossy links (target/tmp/net13-results.md), so it is opt-in.
    pub mesh: bool,
    /// A soak knob: plays the mesh for any number of humans who can.
    pub force_mesh: bool,
    /// A test knob: `(from, to, after)` addresses (host order): from
    /// `after` past the network's start, the peer at `to` never receives a
    /// game packet from the one at `from`. One way only.
    pub block: Option<(u32, u32, Duration)>,
    /// A rejoin asks the survivor for a snapshot of its logic and loads it
    /// ([`oxide_hour_net::rejoin`]); false re-simulates the game from the
    /// survivor's command log, as protocol version 1 did.
    pub rejoin_snapshot: bool,
    /// A test knob: a rejoiner's check of the survivor's snapshot fails
    /// (as a CRC mismatch), so it falls back to re-simulating.
    pub rejoin_bad_snapshot: bool,
    /// A test knob: a rejoiner that has caught up waits this long before it
    /// enters lockstep, as a slow re-simulation would keep the survivors
    /// frozen.
    pub rejoin_hold: Duration,
    /// A test knob: the rejoin connection to the first survivor asked
    /// stalls once ([`TcpStall`]; it needs [`LanGameOptions::link`]).
    pub rejoin_tcp_stall: Option<TcpStall>,
}

impl Default for LanGameOptions {
    fn default() -> Self {
        Self {
            timing: NetworkTiming::RETAIL,
            display_fps: None,
            idle_sleep: Duration::from_millis(1),
            clock_scale: 1,
            link: None,
            link_seed: 0,
            slow_peer: None,
            build_checksums: (0, 0),
            replay_dir: crate::lan_replay::default_replay_dir(),
            fail_restore: false,
            mesh: false,
            force_mesh: false,
            block: None,
            rejoin_snapshot: true,
            rejoin_bad_snapshot: false,
            rejoin_hold: Duration::ZERO,
            rejoin_tcp_stall: None,
        }
    }
}

/// One player's CRC in a failed validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerCrc {
    /// `ThePlayerList` index.
    pub player: i32,
    /// The game slot of that player (`"player{slot}"`), if any.
    pub slot: Option<usize>,
    pub crc: u32,
}

/// The CRC validation that found the desync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesyncInfo {
    /// The logic frame on which the mismatching CRCs executed and were
    /// compared. Every peer reports the same frame.
    pub frame: u32,
    /// The logic frame whose state our compared CRC describes: the latest
    /// CRC frame before `frame` that computed our cached value.
    pub crc_frame: Option<u32>,
    /// Each cached CRC by player index.
    pub crcs: Vec<PlayerCrc>,
    /// The connected players the CRCs were counted against; fewer CRCs
    /// than players is a mismatch too.
    pub num_players: usize,
    /// Our own player index.
    pub local_player: i32,
}

/// What happened since the previous `on_frame`.
#[derive(Debug, Clone, PartialEq)]
pub enum LanGameEvent {
    /// A network notification (chat, disconnect screen, players leaving).
    Net(NetEvent),
    /// The per-frame CRC exchange found a desync.
    CrcMismatch(DesyncInfo),
    /// Not in retail: desync recovery ([`crate::lan_recovery`]). After
    /// [`RecoveryEvent::Done`] the logic is the host's: a client rebuilds
    /// what it derived from the old state (drawables, sounds).
    Recovery(RecoveryEvent),
}

/// What [`run_lan_game_with`]'s callback sees before each logic frame, and
/// while the game waits for a frame's commands (`idle`).
pub struct LanFrame<'a, 'f, 'c> {
    /// The game is waiting for other players' commands (or frame pacing)
    /// and no logic frame follows this call. Idle calls come at most every
    /// [`IDLE_CALLBACK_INTERVAL`], sooner ([`IDLE_EVENT_INTERVAL`]) while
    /// events are pending, so the viewer can draw the disconnect screen and
    /// react to its events while the game is frozen. Commands an idle call
    /// appends to `live.commands` are dropped: only a frame's own callback
    /// can order. Chat through `network` works in both.
    pub idle: bool,
    /// Not in retail: a frame's callback sets this to keep the logic frame
    /// from running yet. The loop then only services the network
    /// (`liteupdate`), drops what the callback appended to `live.commands`,
    /// and calls back again after [`LanGameOptions::idle_sleep`]. Ignored
    /// on idle calls.
    pub hold: bool,
    /// The live game. `commands` are this client's commands; only the
    /// network-range ones are sent, and they execute `run_ahead` frames on.
    /// `MSG_CLEAR_GAME_DATA` is sent too: it is the quit menu's exit (see
    /// [`exit_game`]).
    pub live: &'a mut LiveFrame<'f, 'c>,
    /// The events since the previous callback, oldest first.
    pub events: Vec<LanGameEvent>,
    /// The desync, from the frame it was detected on; the game keeps
    /// running as retail's does.
    pub desync: Option<&'a DesyncInfo>,
    /// Not in retail: the latest desync recovery, kept after it ends. While
    /// its phase is `Running` the game is held and only idle calls come.
    pub recovery: Option<crate::lan_recovery::RecoveryStatus>,
    /// The network, for chat and statistics. Driving it (`update`) is the
    /// loop's job.
    pub network: &'a mut Network,
}

/// The state after a LAN game.
#[derive(Debug)]
pub struct LanGameSummary {
    pub map_name: String,
    /// Logic frames run.
    pub frames_run: u32,
    /// Our CRC on every CRC frame: (frame, CRC).
    pub crc_history: Vec<(u32, u32)>,
    /// Every validation that ran (one per CRC message delivery while no
    /// mismatch has been seen).
    pub crc_checks: Vec<NetworkCrcCheck>,
    /// The desync, if one was detected.
    pub desync: Option<DesyncInfo>,
    /// Every command the logic executed: (frame, message), in order.
    pub executed: Vec<(u32, NetMessage)>,
    /// The first logic error (frame and error), if a frame stopped.
    pub stop: Option<(u32, io::Error)>,
    /// The network's state at the end.
    pub local_status: NetLocalStatus,
    /// Every player `VictoryConditions` defeated: (frame, player index),
    /// in order.
    pub defeats: Vec<(u32, i32)>,
    /// The frame `VictoryConditions` found a single alliance left
    /// (`m_singleAllianceRemaining`).
    pub alliance_end: Option<u32>,
    /// The frame the scripts' `VICTORY` or `DEFEAT` started the end-game
    /// timer, and whether it was a victory for us.
    pub outcome: Option<(u32, bool)>,
    /// The frame the end-game timer ran out and the logic appended
    /// `MSG_CLEAR_GAME_DATA`.
    pub game_over: Option<u32>,
    /// Every wait for a frame's commands of at least [`STALL_THRESHOLD`]
    /// on the network clock: (the frame waited for, how long).
    pub stalls: Vec<(u32, Duration)>,
    /// Network-clock time spent waiting for frames' commands overall.
    pub waited: Duration,
    /// Network-clock time from the first logic frame to the end.
    pub game_time: Duration,
    /// The game's replay: the timestamped copy of
    /// [`crate::lan_replay::LAST_REPLAY_FILE`] in
    /// [`LanGameOptions::replay_dir`], once finished.
    pub replay: Option<std::path::PathBuf>,
    /// The desync report ([`crate::desync_report`]) this peer wrote.
    pub desync_report: Option<std::path::PathBuf>,
    /// A replay or report that could not be written.
    pub record_error: Option<String>,
    /// Every desync detected, in order (a recovered one is no longer in
    /// [`LanGameSummary::desync`]).
    pub desyncs: Vec<DesyncInfo>,
    /// Every desync-recovery event, in order.
    pub recovery_events: Vec<RecoveryEvent>,
    /// Each recovery session's barrier frame and how long, in wall time,
    /// the game was frozen for it (to the session's end, success or not).
    pub resync_holds: Vec<(u32, Duration)>,
    /// Not in retail: where the network-clock time went and what commands
    /// cost ([`crate::lan_soak`]).
    pub net: crate::lan_soak::NetMeasure,
    /// A rejoiner: the frame it came back into lockstep on.
    pub rejoined_at: Option<u32>,
    /// A rejoiner: how it caught up with that frame.
    pub rejoin_via: Option<RejoinVia>,
    /// A rejoiner that loaded a snapshot of this frame: its own CRCs
    /// ([`LanGameSummary::crc_history`]) start here, and its frames before
    /// it count as run (the survivor ran them). Its
    /// [`LanGameSummary::executed`] still lists every command from frame 0
    /// (the survivor's log).
    pub snapshot_from: Option<u32>,
    /// A survivor: each rejoin it served, `(slot, frame, snapshot bytes
    /// sent, state bytes, capture and packing time)` (no bytes: the
    /// rejoiner asked for the log only).
    pub rejoins_served: Vec<(u32, u32, u32, u32, Duration)>,
}

/// How a rejoiner caught up ([`LanGameSummary::rejoin_via`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RejoinVia {
    /// It loaded the survivor's snapshot of the rejoin frame.
    Snapshot {
        /// The snapshot's size.
        bytes: u32,
        /// From asking to holding the last byte (wall time).
        transfer: Duration,
        /// Loading it and checking its CRC.
        load: Duration,
    },
    /// It re-simulated from the log, without asking for a snapshot.
    Replay,
    /// A snapshot failed its check, so it re-simulated from the log.
    Fallback(String),
}

impl LanGameSummary {
    /// Logic frames per second of network-clock time (retail caps 30).
    pub fn effective_fps(&self) -> f64 {
        let secs = self.game_time.as_secs_f64();
        if secs > 0.0 {
            f64::from(self.frames_run) / secs
        } else {
            0.0
        }
    }
}

/// `surrenderQuitMenu` (`QuitMenu.cpp:186-197`): unless our alliance has
/// already won, order `MSG_SELF_DESTRUCT(TRUE)` for the local player, which
/// the network relays like any order; every peer then hands our assets to
/// a living ally or kills us. Returns whether it ordered. Retail then
/// silences the client (`setClientQuiet`); the caller stops ordering.
pub fn surrender(live: &mut LiveFrame<'_, '_>) -> bool {
    if oxide_hour_logic::frame::is_local_allied_victory(live.list, live.ctx) {
        return false;
    }
    let mut message = LogicMessage::new(MSG_SELF_DESTRUCT, live.human as i32);
    message.append_boolean_argument(true);
    live.commands.append(message);
    true
}

/// `exitQuitMenu` (`QuitMenu.cpp:140-161`) in a network game: order
/// `MSG_SELF_DESTRUCT(TRUE)` (our units blow up or go to an ally), then
/// `MSG_CLEAR_GAME_DATA`, which the network turns into a frame-synchronised
/// `PlayerLeave` that every peer processes on the same frame. The game runs
/// on until the leave executes and our queues drain, then ends. Retail then
/// silences the client; the caller stops ordering.
pub fn exit_game(live: &mut LiveFrame<'_, '_>) {
    let mut message = LogicMessage::new(MSG_SELF_DESTRUCT, live.human as i32);
    message.append_boolean_argument(true);
    live.commands.append(message);
    live.commands
        .append(LogicMessage::new(MSG_CLEAR_GAME_DATA, live.human as i32));
}

/// `(exe_crc, ini_crc)` for the lobby's `LanConfig`: the build and the
/// content checksums. The lobby refuses a join whose pair differs
/// (`CrcMismatch`) and tells the joiner which of the two did, so
/// mismatched builds or game data never meet in a game.
///
/// - `exe_crc` names the simulation's source, not the executable's bytes:
///   the CRC of [`sim_identity`]. Retail's `GlobalData` constructor CRCs the
///   running executable file (`GetModuleFileName`), which a Linux build and
///   a Windows build of one tree could never share; the source hash
///   `build.rs` computes is the same for both, and for a packaged build
///   without git.
/// - `ini_crc` is the content: retail's `GlobalData::m_iniCRC` (the CRC of
///   every INI file `GameEngine::init` loads, in its order, which is the
///   startup data [`crate::headless::load_game_data`] loads), continued
///   with [`content_crc`]'s game data outside the INI files. The lobby
///   message has no room beside the capability block for a third
///   checksum, so the content folds in here. With the folded-in part the
///   value is no longer retail's `m_iniCRC`; no retail peer matches our
///   `exe_crc` anyway.
pub fn lan_checksums(paths: &InstallPaths) -> io::Result<(u32, u32)> {
    let exe_crc = oxide_hour_net::crc::crc_of(sim_identity().as_bytes());
    let mut fs = paths.open_file_system()?;
    let ini_crc = engine_ini_crc(&mut fs)?.total;
    Ok((exe_crc, content_crc(&mut fs, ini_crc)?))
}

/// The string [`lan_checksums`]' `exe_crc` covers: `"iron-dunes <version>
/// sim<SIM_PROTOCOL_VERSION> simsrc-<hash>"`, where the hash is
/// `build.rs`'s `OXIDE_HOUR_SIM_SOURCE`, a hash of the source files of
/// every crate the simulation is built from. A build of the same source
/// on any machine or platform has the same identity; any change to the
/// simulation's source changes it, committed or not.
pub fn sim_identity() -> String {
    // "iron-dunes" is a wire name, kept from Iron Dunes for 1.0.0
    // compatibility: it is part of the identity the lobby compares.
    format!(
        "iron-dunes {} sim{} {}",
        env!("CARGO_PKG_VERSION"),
        SIM_PROTOCOL_VERSION,
        env!("OXIDE_HOUR_SIM_SOURCE")
    )
}

/// The build as people read it: `"oxide-hour <version> <commit>
/// sim<SIM_PROTOCOL_VERSION> simsrc-<hash>"`, where `<commit>` is what
/// `build.rs` sets: the `HEAD` commit, with `-dirty-<crc>` of the
/// uncommitted source changes, or `OXIDE_HOUR_BUILD_COMMIT` from the
/// build environment (`unknown` without git). The commit is shown only;
/// [`sim_identity`], without it, is what the lobby compares.
pub fn build_identity() -> String {
    format!(
        "oxide-hour {} {} sim{} {}",
        env!("CARGO_PKG_VERSION"),
        option_env!("OXIDE_HOUR_BUILD_COMMIT").unwrap_or("unknown"),
        SIM_PROTOCOL_VERSION,
        env!("OXIDE_HOUR_SIM_SOURCE")
    )
}

/// `ini_crc` continued (retail's `CRC::computeCRC`, from `ini_crc`'s
/// little-endian bytes) over the game data the simulation reads beyond the
/// INI files:
///
/// - `Data\Scripts\SkirmishScripts.scb` and `MultiplayerScripts.scb`, which
///   retail folds into `m_exeCRC` ("the game will go out of sync if they
///   change"), read whole: they are small;
/// - for a mod profile, each archive mounted from a mod directory, as its
///   lower-case `\`-separated name below the mod root and its size. The
///   archives are not read: a mod's INI changes are already in `ini_crc`,
///   and hashing whole archives would make the lobby slow to open.
///
/// Archives in the game directory itself (a mod copied in as retail's
/// mods are) are not listed, since stock installs of different languages
/// differ there; their INI and script changes count as above.
pub fn content_crc(fs: &mut oxide_hour_formats::vfs::FileSystem, ini_crc: u32) -> io::Result<u32> {
    let mut crc = oxide_hour_net::crc::Crc::new();
    crc.compute(&ini_crc.to_le_bytes());
    for script in [
        &b"Data\\Scripts\\SkirmishScripts.scb"[..],
        b"Data\\Scripts\\MultiplayerScripts.scb",
    ] {
        let mut data = Vec::new();
        if fs.copy(script, &mut data)?.is_some() {
            crc.compute(&data);
        }
    }
    let roots: Vec<std::path::PathBuf> = fs.mod_dirs().to_vec();
    for archive in fs.archives() {
        let Some(rel) = roots
            .iter()
            .find_map(|root| archive.strip_prefix(root).ok())
        else {
            continue;
        };
        let name: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect();
        crc.compute(name.join("\\").as_bytes());
        crc.compute(&std::fs::metadata(archive)?.len().to_le_bytes());
    }
    Ok(crc.get())
}

/// [`run_lan_game_with`] with the default options and a callback that sees
/// only the live game.
pub fn run_lan_game<F: FnMut(&mut LiveFrame) -> io::Result<bool>>(
    paths: &InstallPaths,
    start: &LanGameStart,
    mut on_frame: F,
) -> io::Result<LanGameSummary> {
    run_lan_game_with(paths, start, &LanGameOptions::default(), |frame| {
        if frame.idle {
            Ok(true)
        } else {
            on_frame(frame.live)
        }
    })
}

/// The LAN game from the lobby's `start`: the network bound to
/// `start.local_ip:local_port`, the game started as `GAME_LAN` with the
/// local slot's player as the local player, the load handshake, then
/// lockstep frames until `on_frame` returns `false` or the network ends the
/// game. `on_frame` runs once before each logic frame; it also receives the
/// network events and the desync as they happen ([`LanFrame`]).
///
/// When every human advertised [`CAP_REJOIN`] (`start.capabilities`), the
/// game also serves rejoins ([`oxide_hour_net::rejoin`]) on TCP at the game
/// address: a player whose process died can come back with
/// [`rejoin_lan_game_with`] while we hold the game frozen.
pub fn run_lan_game_with<F>(
    paths: &InstallPaths,
    start: &LanGameStart,
    options: &LanGameOptions,
    on_frame: F,
) -> io::Result<LanGameSummary>
where
    F: FnMut(&mut LanFrame<'_, '_, '_>) -> io::Result<bool>,
{
    run_lan_game_inner(paths, start, options, &mut None, on_frame)
}

/// How long a rejoiner waits for the next bytes of a snapshot before it
/// takes the survivor for gone and asks the next one.
pub const SNAPSHOT_STALL: Duration = Duration::from_secs(20);

/// The margin on the survivor's logic time ([`RejoinAccept::logic_ms`])
/// as an estimate of our re-simulation: the same frames on another
/// machine, or this one busier.
pub const RESIMULATE_MARGIN: f64 = 1.25;

/// How often a rejoiner whose map is loaded looks at its snapshot transfer
/// again ([`choose_rejoin_path`]).
const TRANSFER_POLL: Duration = Duration::from_millis(20);

/// Rejoins the running game `start` describes (the same `LanGameStart` the
/// dead process had: game, slot, seed): asks each other human's game
/// address in turn for the game, then plays on as [`run_lan_game_with`]
/// does. With [`LanGameOptions::rejoin_snapshot`] the survivor sends a
/// snapshot of its logic at the frozen frame, which is loaded and proved by
/// its CRC; otherwise, or when the snapshot fails a check, every frame up to
/// the frozen one is re-simulated from the survivor's command log. The
/// snapshot arrives on a thread while the map loads; once it is loaded the
/// rejoiner re-simulates instead when that is sooner than the rest of the
/// transfer ([`choose_rejoin_path`], the survivor's logic time with
/// [`RESIMULATE_MARGIN`]). A survivor that drops while it sends is given
/// up for the next (twice round the survivors). Either
/// way `on_frame` is first called at the frozen frame, and that call's
/// events include `NetEvent::RejoinedGame`.
pub fn rejoin_lan_game_with<F>(
    paths: &InstallPaths,
    start: &LanGameStart,
    options: &LanGameOptions,
    mut on_frame: F,
) -> io::Result<LanGameSummary>
where
    F: FnMut(&mut LanFrame<'_, '_, '_>) -> io::Result<bool>,
{
    let request = RejoinRequest {
        game_id: start.seed,
        slot: start.local_slot as u8,
        exe_crc: options.build_checksums.0,
        ini_crc: options.build_checksums.1,
        snapshot: options.rejoin_snapshot,
    };
    let mut last_error = io::Error::new(io::ErrorKind::NotFound, "no other player to rejoin");
    let mut stall = options.rejoin_tcp_stall;
    // Twice round: with two humans there is no next survivor to ask after a
    // transfer that stalled, and the one we asked still holds the game.
    let survivors = start
        .game
        .slots
        .iter()
        .enumerate()
        .filter(|&(slot, entry)| slot as i32 != start.local_slot && entry.is_human());
    for (slot, entry) in survivors.clone().chain(survivors) {
        let asked = Instant::now();
        // Soaks: the rejoin's TCP crosses the simulated link as the game's
        // UDP does (`link_sim::TcpShaper`), through a proxy of our own.
        let proxy = match options.link {
            Some(spec) => {
                let spec = match options.slow_peer {
                    Some((addr, slow)) if addr == start.local_ip || addr == entry.ip => slow,
                    _ => spec,
                };
                let listen = SocketAddr::from((Ipv4Addr::from(start.local_ip), 0));
                let target = SocketAddr::from((Ipv4Addr::from(entry.ip), entry.port));
                let seed = 0x7cb0_0000 + slot as u64 + (options.link_seed << 8);
                Some(TcpLinkProxy::spawn(
                    listen,
                    target,
                    spec,
                    seed,
                    stall.take(),
                )?)
            }
            None => None,
        };
        let (ip, port) = match proxy.as_ref().map(TcpLinkProxy::local_addr) {
            Some(SocketAddr::V4(addr)) => (u32::from(*addr.ip()), addr.port()),
            _ => (entry.ip, entry.port),
        };
        let attempt =
            RejoinClient::connect(ip, port, Duration::from_secs(3)).and_then(|mut client| {
                let answer = client.request(request, Duration::from_secs(60))?;
                Ok((client, answer))
            });
        match attempt {
            Ok((client, Ok(accept))) => {
                let ready = match client.ready_handle() {
                    Ok(ready) => ready,
                    Err(error) => {
                        last_error = error;
                        continue;
                    }
                };
                // The snapshot arrives on its own thread while the map
                // loads; the game loop then decides (`settle_snapshot`).
                let download = accept
                    .snapshot
                    .map(|offer| SnapshotDownload::spawn(client, offer));
                let mut catch_up = Some(CatchUp {
                    accept,
                    ready,
                    download,
                    asked,
                    cursor: 0,
                    pending_crcs: Vec::new(),
                    snapshot: None,
                    transfer: Duration::ZERO,
                    loaded: None,
                    fallback: None,
                    restart: false,
                    next_survivor: None,
                });
                let result =
                    run_lan_game_inner(paths, start, options, &mut catch_up, &mut on_frame);
                // The survivor dropped while it sent the snapshot (or its
                // link did): ask the next one.
                if let Some(error) = catch_up.as_mut().and_then(|c| c.next_survivor.take()) {
                    eprintln!("rejoin: slot {slot} stopped sending its snapshot: {error}");
                    last_error = error;
                    continue;
                }
                // The snapshot failed its check: start the game over and
                // re-simulate (on_frame has not been called yet).
                if let Some(c) = catch_up.as_mut().filter(|c| c.restart) {
                    eprintln!(
                        "rejoin: {}; re-simulating from the log",
                        c.fallback.as_deref().unwrap_or("the snapshot failed")
                    );
                    c.restart = false;
                    c.cursor = 0;
                    c.pending_crcs.clear();
                    return run_lan_game_inner(paths, start, options, &mut catch_up, &mut on_frame);
                }
                return result;
            }
            Ok((_, Err(reason))) => {
                last_error = io::Error::new(
                    io::ErrorKind::ConnectionRefused,
                    format!("slot {slot} refused the rejoin: {reason:?}"),
                );
            }
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

/// A snapshot arriving on its own thread.
struct SnapshotDownload {
    offer: SnapshotOffer,
    began: Instant,
    /// Bytes received (the chunks' framing included).
    bytes: Arc<AtomicU64>,
    give_up: Arc<AtomicBool>,
    /// The transfer's end and when it came.
    done: mpsc::Receiver<(io::Result<Option<Vec<u8>>>, Instant)>,
}

impl SnapshotDownload {
    fn spawn(mut client: RejoinClient, offer: SnapshotOffer) -> SnapshotDownload {
        let bytes = Arc::new(AtomicU64::new(0));
        client.count_bytes(bytes.clone());
        let give_up = Arc::new(AtomicBool::new(false));
        let (send, done) = mpsc::channel();
        let g = give_up.clone();
        std::thread::spawn(move || {
            let result = client
                .receive_snapshot_unless(offer, SNAPSHOT_STALL, |_, _| !g.load(Ordering::Relaxed));
            let _ = send.send((result, Instant::now()));
        });
        SnapshotDownload {
            offer,
            began: Instant::now(),
            bytes,
            give_up,
            done,
        }
    }

    fn progress(&self) -> TransferProgress {
        let total = u64::from(self.offer.len);
        TransferProgress {
            done: self.bytes.load(Ordering::Relaxed).min(total),
            total,
            elapsed: self.began.elapsed(),
            complete: false,
        }
    }
}

/// The rejoiner's map is loaded: waits for its snapshot while that is
/// sooner than re-simulating (`choose_rejoin_path`), then takes it, or
/// gives it up for the log. `Err` when the survivor stopped sending (the
/// caller asks the next one).
fn settle_snapshot(c: &mut CatchUp) -> Result<(), io::Error> {
    let Some(download) = c.download.take() else {
        return Ok(());
    };
    let resimulate =
        Duration::from_secs_f64(f64::from(c.accept.logic_ms) / 1000.0 * RESIMULATE_MARGIN);
    loop {
        match download.done.try_recv() {
            Ok((Ok(Some(bytes)), at)) => {
                c.transfer = at - c.asked;
                c.snapshot = Some((download.offer, bytes));
                return Ok(());
            }
            Ok((Ok(None), _)) => {
                c.fallback
                    .get_or_insert_with(|| "snapshot transfer given up".to_owned());
                return Ok(());
            }
            // Bad bytes from a survivor that holds the game for us:
            // re-simulate with its log.
            Ok((Err(error), _)) if error.kind() == io::ErrorKind::InvalidData => {
                c.fallback = Some(format!("snapshot transfer: {error}"));
                return Ok(());
            }
            Ok((Err(error), _)) => return Err(error),
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(io::Error::other("the snapshot thread ended"))
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        match choose_rejoin_path(download.progress(), resimulate) {
            RejoinPath::Load | RejoinPath::Wait => std::thread::sleep(TRANSFER_POLL),
            RejoinPath::Resimulate { rest } => {
                // The thread stops after its next chunk; the survivor's
                // queue of chunks simply never drains.
                download.give_up.store(true, Ordering::Relaxed);
                c.fallback = Some(format!(
                    "snapshot transfer: {rest:.1} s more, re-simulating {} frames \
                     (about {:.1} s) is sooner",
                    c.accept.point.frame,
                    resimulate.as_secs_f64()
                ));
                return Ok(());
            }
        }
    }
}

/// A rejoin in progress on the rejoiner's side.
struct CatchUp {
    accept: RejoinAccept,
    /// Sends `Ready` on the rejoin connection.
    ready: RejoinReadyHandle,
    /// The snapshot still arriving, until the map is loaded.
    download: Option<SnapshotDownload>,
    /// When we asked the survivor.
    asked: Instant,
    /// The next log entry to execute.
    cursor: usize,
    /// Logic CRCs to send for their listed execution frames on resuming.
    pending_crcs: Vec<(u32, NetMessage)>,
    /// The survivor's snapshot, until it is loaded.
    snapshot: Option<(SnapshotOffer, Vec<u8>)>,
    /// From asking to holding the snapshot (or the log).
    transfer: Duration,
    /// The loaded snapshot's size and load time.
    loaded: Option<(u32, Duration)>,
    /// Why the snapshot was not played on.
    fallback: Option<String>,
    /// The snapshot failed its check after it was loaded: the caller
    /// starts the game over and re-simulates.
    restart: bool,
    /// The survivor stopped sending the snapshot: the caller asks the next.
    next_survivor: Option<io::Error>,
}

/// `MSG_LOGIC_CRC(crc, FALSE)` from `player`.
fn logic_crc_message(player: i32, value: u32) -> NetMessage {
    let mut message = NetMessage::new(MSG_LOGIC_CRC);
    message.player_index = player;
    message
        .arguments
        .push(ReplayArgument::Integer(value as i32));
    message.arguments.push(ReplayArgument::Boolean(false));
    message
}

/// A rejoin being served on the survivor's side.
struct Serving {
    session: u32,
    slot: u32,
}

/// The survivor's side of the rejoins: the one being served, and a request
/// held until its point settles.
#[derive(Default)]
struct RejoinService {
    serving: Option<Serving>,
    held: Option<HeldRequest>,
}

/// A rejoin request held until its point is settled
/// (`Network::rejoin_pending`).
struct HeldRequest {
    session: u32,
    request: RejoinRequest,
    since: Instant,
}

/// How long a survivor holds a rejoin request whose point is not settled
/// before it refuses it. The rejoiner waits 60 s for the answer.
const REJOIN_SETTLE_LIMIT: Duration = Duration::from_secs(45);

fn run_lan_game_inner<F>(
    paths: &InstallPaths,
    start: &LanGameStart,
    options: &LanGameOptions,
    catch_up: &mut Option<CatchUp>,
    mut on_frame: F,
) -> io::Result<LanGameSummary>
where
    F: FnMut(&mut LanFrame<'_, '_, '_>) -> io::Result<bool>,
{
    let invalid = |message: String| io::Error::new(io::ErrorKind::InvalidInput, message);
    let local_slot = usize::try_from(start.local_slot)
        .ok()
        .filter(|&slot| slot < MAX_SLOTS)
        .ok_or_else(|| invalid(format!("local slot {} out of range", start.local_slot)))?;
    let game = &start.game;
    let interval = if game.crc_interval > 0 {
        game.crc_interval as u32
    } else {
        NET_CRC_INTERVAL as u32
    };
    let clock = Instant::now();
    // Retail's clocks are never zero; start at one second.
    let scale = options.clock_scale.max(1);
    let now = || clock.elapsed() * scale + Duration::from_secs(1);

    // `OnGameStart`: the network exists, bound, with its user list, before
    // the map loads, so a peer that loads faster finds our socket.
    let mut network = Network::with_profile(options.timing, start.net_profile);
    // Not in retail: the Enhanced mesh, when every human can play it and
    // there are three or four of them.
    let humans = start
        .game
        .slots
        .iter()
        .filter(|slot| slot.is_human())
        .count();
    network.set_mesh(
        start.capabilities.has(CAP_MESH)
            && options.mesh
            && (options.force_mesh || oxide_hour_net::profile::mesh_suits(humans)),
    );
    network.set_local_address(start.local_ip, start.local_port);
    network.init_transport()?;
    if let Some(spec) = options.link {
        let link_clock = std::sync::Arc::new(move || {
            (clock.elapsed() * scale + Duration::from_secs(1)).as_millis() as u64
        });
        // The slow peer receives everything over its link; the others
        // receive its packets over it.
        let (spec, overrides) = match options.slow_peer {
            Some((addr, slow)) if addr == start.local_ip => (slow, Vec::new()),
            Some((addr, slow)) => (spec, vec![((addr, start.local_port), slow)]),
            None => (spec, Vec::new()),
        };
        network.set_incoming_filter(Some(link_filter_by_source(
            spec,
            overrides,
            link_clock,
            0x11d0_0000 + local_slot as u64 + (options.link_seed << 8),
        )));
    }
    if let Some((from, _, after)) = options.block.filter(|&(_, to, _)| to == start.local_ip) {
        let mut inner = network.take_incoming_filter();
        let from_time = Instant::now() + after;
        network.set_incoming_filter(Some(Box::new(move |messages: Vec<TransportMessage>| {
            let blocking = Instant::now() >= from_time;
            let kept: Vec<TransportMessage> = messages
                .into_iter()
                .filter(|m| !blocking || m.addr != from)
                .collect();
            match inner.as_mut() {
                Some(inner) => inner(kept),
                None => kept,
            }
        })));
    }
    network.parse_user_list(game, local_slot);
    // Not in retail: the rejoin service, when every human can rejoin.
    let mut rejoin_server = if start.capabilities.has(CAP_REJOIN) {
        RejoinServer::bind(start.local_ip, start.local_port).ok()
    } else {
        None
    };
    // Every sent command is logged: the rejoin service's CRC sends, and the
    // command latency measurement.
    network.set_record_sent(true);
    // NET-M recovery hook 1 (crate::lan_recovery): desync recovery, if negotiated.
    let mut resync_since: Option<Instant> = None;
    let mut recovery = crate::lan_recovery::LanRecovery::with_config(
        start.capabilities,
        start.net_profile,
        RecoveryConfig {
            // In real time on a scaled test clock.
            stall_timeout_ms: RecoveryConfig::default().stall_timeout_ms * u64::from(scale),
            ..RecoveryConfig::default()
        },
    );
    let mut service = RejoinService::default();
    // (crc frame, execution frame) of every logic CRC we sent.
    let mut crc_sends: Vec<(u32, u32)> = Vec::new();
    let mut stream_crc_frame: Option<u32> = None;

    // Start the game the logic way; the seed is the lobby's.
    let mut game_info = game.clone();
    game_info.seed = start.seed;
    start_game(paths, &game_info, local_slot, GameMode::Lan, |started| {
        let mut summary = LanGameSummary {
            map_name: started.map_name.to_owned(),
            frames_run: 0,
            crc_history: Vec::new(),
            crc_checks: Vec::new(),
            desync: None,
            executed: Vec::new(),
            stop: started.stop.take(),
            local_status: network.local_status(),
            defeats: Vec::new(),
            alliance_end: None,
            outcome: None,
            game_over: None,
            stalls: Vec::new(),
            waited: Duration::ZERO,
            game_time: Duration::ZERO,
            replay: None,
            desync_report: None,
            record_error: None,
            desyncs: Vec::new(),
            recovery_events: Vec::new(),
            resync_holds: Vec::new(),
            net: crate::lan_soak::NetMeasure::new(),
            rejoined_at: None,
            rejoin_via: None,
            snapshot_from: None,
            rejoins_served: Vec::new(),
        };
        // `"player{slot}"` for every slot, and the opponent: the first
        // other occupied, non-observer slot.
        let mut slot_players = [None; MAX_SLOTS];
        for (slot, entry) in slot_players.iter_mut().enumerate() {
            let key = started
                .ctx
                .name_keys
                .name_to_key(format!("player{slot}").as_bytes());
            *entry = started.ctx.players.find_player_with_name_key(key);
            network.set_slot_player_index(slot, entry.map(|p| p as i32));
        }
        let human = started.human;
        let computer = (0..MAX_SLOTS)
            .filter(|&slot| slot != local_slot && game_info.slots[slot].is_occupied())
            .filter(|&slot| {
                game_info.slots[slot].player_template
                    != oxide_hour_formats::game_info::PLAYERTEMPLATE_OBSERVER
            })
            .find_map(|slot| slot_players[slot])
            .unwrap_or(human);
        let slot_of = |player: i32| {
            slot_players
                .iter()
                .position(|&p| p.map(|p| p as i32) == Some(player))
        };
        if summary.stop.is_some() {
            return Ok(summary);
        }
        // `RecorderClass::startRecording` on `MSG_NEW_GAME` (a rejoin
        // records too, its catch-up included).
        let mut recorder = match &options.replay_dir {
            Some(dir) => {
                let setup = crate::lan_replay::RecordingSetup {
                    game: game_info.clone(),
                    local_slot: local_slot as i32,
                    checksums: options.build_checksums,
                    replay_name: crate::lan_replay::last_replay_name(paths),
                };
                match crate::lan_replay::LanRecorder::start(dir, &setup) {
                    Ok(recorder) => Some(recorder),
                    Err(error) => {
                        summary.record_error = Some(format!("{}: {error}", dir.display()));
                        None
                    }
                }
            }
            None => None,
        };
        // The CRC dumps of the last few CRC frames, for a desync report.
        let mut dumps: std::collections::VecDeque<CrcDebug> = std::collections::VecDeque::new();

        let mut events = Vec::new();
        if catch_up.is_none() {
            wait_for_load_complete(&mut network, &game_info, &mut events, &now, options);
        }

        let mut net_crc = NetworkCrc::default();
        let mut commands = CommandList::default();
        // What the logic appended to `TheMessageStream` (the CRC), and the
        // client's orders from `on_frame`.
        let mut stream: Vec<NetMessage> = Vec::new();
        let mut orders: Vec<NetMessage> = Vec::new();
        let mut local: Vec<NetMessage> = Vec::new();
        let mut defeated = [false; MAX_SLOTS];
        // `(slot, frame)` of each defeated AI slot's last frame, for a
        // rejoiner that loads a snapshot.
        let mut ai_last_frames: Vec<(u8, u32)> = Vec::new();
        let mut player_defeated = started.ctx.players.is_defeated;
        let mut wait_start: Option<Duration> = None;
        // The wait being measured: the last poll's time and cause.
        let mut last_poll: Option<(Duration, oxide_hour_net::network::WaitCause)> = None;
        // Our sent commands not run yet: (execution frame, sent at, frame
        // ordered on).
        let mut in_flight: Vec<(u32, Duration, u32)> = Vec::new();
        let mut last_run: Option<Duration> = None;
        let mut first_frame_at: Option<Duration> = None;
        let mut need_client_frame = true;
        let mut quit = false;
        // The smoothed busy time of a client frame plus logic frame: the
        // client frame's time waits in `client_secs` for its logic frame,
        // so each sample is the pair's sum, as one `GameEngine::update`
        // (the client then the logic) is one of retail's display frames.
        let mut busy_secs = 1.0f64 / 30.0;
        let mut client_secs = 0.0f64;
        // Not in retail: the logic's time for every frame run (or, after a
        // snapshot, the survivor's for the frames before it), a rejoiner's
        // estimate of re-simulating them (`RejoinAccept::logic_ms`).
        let mut logic_secs = 0.0f64;
        let mut last_callback = Instant::now();
        loop {
            // Rejoiner with the survivor's snapshot: load it and prove it
            // by its CRC. A failed check starts the rejoin over,
            // re-simulating (`rejoin_lan_game_with`).
            if let Some(c) = catch_up.as_mut() {
                if let Err(error) = settle_snapshot(c) {
                    let message = format!("rejoin: {error}");
                    c.next_survivor = Some(error);
                    return Err(io::Error::other(message));
                }
                if let Some((offer, bytes)) = c.snapshot.take() {
                    let point = c.accept.point;
                    let at = Instant::now();
                    let mut checked = oxide_hour_net::rejoin::load_rejoin_snapshot(
                        &mut crate::lan_recovery::snapshot_of(started, false),
                        point.frame,
                        &bytes,
                        &offer,
                    );
                    if checked.is_ok() && options.rejoin_bad_snapshot {
                        checked = Err(SnapshotFallback::CrcMismatch {
                            expected: offer.crc,
                            loaded: !offer.crc,
                        });
                    }
                    if let Err(why) = checked {
                        c.fallback = Some(why.to_string());
                        c.restart = true;
                        return Err(io::Error::other(format!("rejoin: {why}")));
                    }
                    c.loaded = Some((offer.len, at.elapsed()));
                    logic_secs = f64::from(c.accept.logic_ms) / 1000.0;
                    // The survivor ran frames 0 to the rejoin point.
                    summary.frames_run = point.frame;
                    summary.snapshot_from = Some(point.frame);
                    summary.executed.extend(c.accept.log.iter().cloned());
                    with_recorder(&mut recorder, &mut summary.record_error, |r| {
                        for (frame, message) in &c.accept.log {
                            r.record(*frame, message)?;
                        }
                        r.flush()
                    });
                    c.cursor = c.accept.log.len();
                    player_defeated = started.ctx.players.is_defeated;
                    for &(slot, frame) in &c.accept.ai_last_frames {
                        let slot = usize::from(slot);
                        if slot < MAX_SLOTS {
                            defeated[slot] = true;
                            ai_last_frames.push((slot as u8, frame));
                            network.set_slot_last_frame_in_game(slot, frame);
                        }
                    }
                    // The CRCs the dead process had computed, as the
                    // re-simulation below would send them (a game in sync
                    // has the survivor's values).
                    for &(crc_frame, value) in &c.accept.crcs {
                        let message = logic_crc_message(human as i32, value);
                        let listed = c
                            .accept
                            .crc_sends
                            .iter()
                            .find(|&&(f, _)| f == crc_frame)
                            .map(|&(_, exec)| exec);
                        if let Some(exec) = listed {
                            c.pending_crcs.push((exec, message));
                            crc_sends.push((crc_frame, exec));
                        } else if crc_frame + 1 == point.frame {
                            stream.push(message);
                            stream_crc_frame = Some(crc_frame);
                        }
                    }
                }
            }
            // Rejoiner: caught up with the frozen frame, so enter lockstep.
            if catch_up
                .as_ref()
                .is_some_and(|c| started.ctx.frame >= c.accept.point.frame)
            {
                let mut c = catch_up.take().expect("checked");
                std::thread::sleep(options.rejoin_hold);
                network.resume_at(c.accept.point);
                for (frame, message) in c.pending_crcs.drain(..) {
                    network.send_at_frame(&message, frame);
                }
                c.ready.ready()?;
                summary.rejoined_at = Some(c.accept.point.frame);
                summary.rejoin_via = Some(match (c.loaded, c.fallback.take()) {
                    (Some((bytes, load)), _) => RejoinVia::Snapshot {
                        bytes,
                        transfer: c.transfer,
                        load,
                    },
                    (None, Some(why)) => RejoinVia::Fallback(why),
                    (None, None) => RejoinVia::Replay,
                });
                events.push(LanGameEvent::Net(NetEvent::RejoinedGame {
                    frame: c.accept.point.frame,
                }));
                need_client_frame = true;
            }
            let replaying = catch_up.is_some();
            if replaying {
                need_client_frame = false;
            }
            if need_client_frame {
                need_client_frame = false;
                let started_at = Instant::now();
                last_callback = started_at;
                let go = {
                    let mut live = LiveFrame {
                        list: started.list,
                        ctx: started.ctx,
                        height_map: started.height_map,
                        commands: &mut commands,
                        human,
                        computer,
                        map_name: started.map_name.as_bytes(),
                        map_file: started.map_file,
                        triggers: started.triggers,
                        waypoints: started.waypoints,
                        kaiju: Some(started.kaiju),
                    };
                    let mut frame = LanFrame {
                        idle: false,
                        hold: false,
                        live: &mut live,
                        events: std::mem::take(&mut events),
                        desync: summary.desync.as_ref(),
                        recovery: recovery.status(),
                        network: &mut network,
                    };
                    let go = on_frame(&mut frame)?;
                    (go, frame.hold)
                };
                let (go, hold) = go;
                if go && hold {
                    // Not this frame yet: keep the network serviced and
                    // ask again.
                    commands.reset();
                    network.liteupdate(started.ctx.frame, now());
                    let new = network.take_events();
                    note_disconnects(&mut recorder, &mut summary.record_error, &new);
                    events.extend(new.into_iter().map(LanGameEvent::Net));
                    std::thread::sleep(options.idle_sleep);
                    need_client_frame = true;
                    continue;
                }
                for message in commands.iter() {
                    // The quit menu's exit (`exitQuitMenu`) is
                    // `MSG_CLEAR_GAME_DATA` on `TheMessageStream`, which the
                    // network turns into the local player's leave.
                    if is_transfer_command(message.kind) || message.kind == MSG_CLEAR_GAME_DATA {
                        orders.push(net_message(message));
                    }
                }
                commands.reset();
                client_secs += started_at.elapsed().as_secs_f64();
                if !go {
                    quit = true;
                    break;
                }
            }

            let logic_frame = started.ctx.frame;
            // NET-M recovery hook 2: a desync recovery holds the game here.
            let held = recovery.hold(
                &mut network,
                logic_frame,
                now(),
                &mut crate::lan_recovery::snapshot_of(started, options.fail_restore),
            );
            for event in recovery.take_events() {
                match event {
                    RecoveryEvent::Started { .. } => resync_since = Some(Instant::now()),
                    RecoveryEvent::Done { frame, .. } | RecoveryEvent::Failed { frame, .. } => {
                        if let Some(since) = resync_since.take() {
                            summary.resync_holds.push((frame, since.elapsed()));
                        }
                    }
                    _ => {}
                }
                if let RecoveryEvent::Done { .. } = event {
                    // The logic is the host's at the barrier, on every peer:
                    // the desync is over and CRCs are compared again. A CRC
                    // computed before the restore and not sent yet goes
                    // (every peer drops its own, so none is missing).
                    summary.desync = None;
                    network.clear_saw_crc_mismatch();
                    net_crc.saw_crc_mismatch = false;
                    if stream.iter().any(|m| m.message_type == MSG_LOGIC_CRC) {
                        stream.retain(|m| m.message_type != MSG_LOGIC_CRC);
                        stream_crc_frame = None;
                    }
                }
                summary.recovery_events.push(event);
                events.push(LanGameEvent::Recovery(event));
            }
            if held {
                let new = network.take_events();
                note_disconnects(&mut recorder, &mut summary.record_error, &new);
                events.extend(new.into_iter().map(LanGameEvent::Net));
                let interval = if events.is_empty() {
                    IDLE_CALLBACK_INTERVAL
                } else {
                    IDLE_EVENT_INTERVAL
                };
                if last_callback.elapsed() >= interval {
                    last_callback = Instant::now();
                    let go = {
                        let mut live = LiveFrame {
                            list: started.list,
                            ctx: started.ctx,
                            height_map: started.height_map,
                            map_name: started.map_name.as_bytes(),
                            map_file: started.map_file,
                            triggers: started.triggers,
                            waypoints: started.waypoints,
                            kaiju: Some(started.kaiju),
                            commands: &mut commands,
                            human,
                            computer,
                        };
                        let mut frame = LanFrame {
                            idle: true,
                            hold: false,
                            live: &mut live,
                            events: std::mem::take(&mut events),
                            desync: summary.desync.as_ref(),
                            recovery: recovery.status(),
                            network: &mut network,
                        };
                        on_frame(&mut frame)?
                    };
                    commands.reset();
                    if !go {
                        quit = true;
                        break;
                    }
                }
                std::thread::sleep(options.idle_sleep);
                continue;
            }
            if let Some(server) = rejoin_server.as_mut() {
                let seed = start.seed;
                let mut capture = |frame: u32| {
                    let mut state = crate::lan_recovery::snapshot_of(started, false);
                    let bytes = state.logic.capture(frame);
                    (bytes, state.logic.crc())
                };
                serve_rejoin(
                    server,
                    &mut network,
                    &mut service,
                    RejoinState {
                        next_frame: logic_frame,
                        seed,
                        game: &game_info,
                        options,
                        executed: &summary.executed,
                        crc_sends: &crc_sends,
                        crc_history: &summary.crc_history,
                        ai_last_frames: &ai_last_frames,
                        logic_ms: (logic_secs * 1000.0).min(f64::from(u32::MAX)) as u32,
                    },
                    &mut capture,
                    &mut summary.rejoins_served,
                    &mut events,
                );
            }
            let relayed = if let Some(c) = catch_up.as_mut() {
                // Re-simulating from the survivor's log, without the network.
                let mut relayed = Vec::new();
                while let Some((frame, message)) = c.accept.log.get(c.cursor) {
                    if *frame != logic_frame {
                        break;
                    }
                    relayed.push(message.clone());
                    c.cursor += 1;
                }
                relayed
            } else {
                let fps = options
                    .display_fps
                    .unwrap_or_else(|| (1.0 / busy_secs.max(1e-4)).min(1000.0) as f32);
                network.set_display_fps(fps);
                // `TheCommandList` as `GameEngine::update` hands it over:
                // the logic's messages from the last `GameLogic::update`
                // (the CRC), then `GameClient::update`'s `MSG_FRAME_TICK`,
                // then the input the client translated this frame
                // (`GameEngine.cpp`'s client update, `propagateMessages`,
                // then the network).
                local.append(&mut stream);
                local.push(NetMessage::new(MSG_FRAME_TICK));
                local.append(&mut orders);
                network.update(logic_frame, &mut local, now());
                // What stays is outside the network range; see the module
                // docs.
                local.clear();
                for (frame, message) in network.take_sent_log() {
                    if message.message_type == MSG_LOGIC_CRC {
                        if let Some(crc_frame) = stream_crc_frame.take() {
                            crc_sends.push((crc_frame, frame));
                        }
                    } else {
                        in_flight.push((frame, now(), logic_frame));
                    }
                }
                let new = network.take_events();
                note_disconnects(&mut recorder, &mut summary.record_error, &new);
                events.extend(new.into_iter().map(LanGameEvent::Net));
                if network
                    .take_stream_messages()
                    .iter()
                    .any(|m| m.message_type == MSG_CLEAR_GAME_DATA)
                    || network.local_status() == NetLocalStatus::Postgame
                {
                    break;
                }
                if !network.is_frame_data_ready() {
                    let interval = if events.is_empty() {
                        IDLE_CALLBACK_INTERVAL
                    } else {
                        IDLE_EVENT_INTERVAL
                    };
                    if last_callback.elapsed() >= interval {
                        last_callback = Instant::now();
                        let go = {
                            let mut live = LiveFrame {
                                list: started.list,
                                ctx: started.ctx,
                                height_map: started.height_map,
                                map_name: started.map_name.as_bytes(),
                                map_file: started.map_file,
                                triggers: started.triggers,
                                waypoints: started.waypoints,
                                kaiju: Some(started.kaiju),
                                commands: &mut commands,
                                human,
                                computer,
                            };
                            let mut frame = LanFrame {
                                idle: true,
                                hold: false,
                                live: &mut live,
                                events: std::mem::take(&mut events),
                                desync: summary.desync.as_ref(),
                                recovery: recovery.status(),
                                network: &mut network,
                            };
                            on_frame(&mut frame)?
                        };
                        // An idle call cannot order: nothing it appended
                        // reaches the network.
                        commands.reset();
                        if !go {
                            quit = true;
                            break;
                        }
                    }
                    if wait_start.is_none() {
                        wait_start = Some(now());
                    }
                    let at = now();
                    if let Some((since, cause)) = last_poll {
                        summary.net.wait(cause, at.saturating_sub(since));
                    }
                    last_poll = Some((at, network.wait_cause()));
                    summary.net.screen(screen_on(&network), at);
                    std::thread::sleep(options.idle_sleep);
                    continue;
                }
                let at = now();
                if let Some((since, cause)) = last_poll.take() {
                    summary.net.wait(cause, at.saturating_sub(since));
                }
                summary.net.screen(screen_on(&network), at);
                if let Some(since) = wait_start.take() {
                    let waited = at.saturating_sub(since);
                    summary.waited += waited;
                    if waited >= STALL_THRESHOLD {
                        summary.stalls.push((logic_frame, waited));
                    }
                }
                summary
                    .net
                    .sample(network.run_ahead(), network.frame_rate());
                let run_ahead = network.run_ahead();
                if summary
                    .net
                    .run_ahead_changes
                    .last()
                    .is_none_or(|&(_, last, _)| last != run_ahead)
                {
                    let latencies = if network.is_packet_router() {
                        network
                            .stats()
                            .peers
                            .iter()
                            .map(|p| (p.slot, (p.reported_latency_s * 1000.0) as u32))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    summary
                        .net
                        .run_ahead_changes
                        .push((logic_frame, run_ahead, latencies));
                }
                if let Some(last) = last_run.replace(at) {
                    let gap = at.saturating_sub(last);
                    summary.net.run_span += gap;
                    if gap >= Duration::from_millis(200) {
                        summary.net.gaps.push((logic_frame, gap));
                    }
                }
                in_flight.retain(|&(frame, sent, ordered)| {
                    if frame > logic_frame {
                        return true;
                    }
                    let ms = at.saturating_sub(sent).as_millis() as u32;
                    summary
                        .net
                        .command_latency
                        .push(crate::lan_soak::CommandLatency {
                            ordered,
                            frames: frame.saturating_sub(ordered),
                            ms,
                        });
                    false
                });
                network.take_frame_commands()
            };

            let started_at = Instant::now();
            for message in &relayed {
                commands.append(logic_message(message));
                summary.executed.push((logic_frame, message.clone()));
            }
            // `RecorderClass::updateRecord`: what the logic runs this frame.
            if !relayed.is_empty() {
                with_recorder(&mut recorder, &mut summary.record_error, |r| {
                    for message in &relayed {
                        r.record(logic_frame, message)?;
                    }
                    r.flush()
                });
            }
            for slot in 0..MAX_SLOTS {
                net_crc.slot_names[slot] = network.player_name(slot as u32);
                net_crc.slot_connected[slot] = network.is_player_connected(slot as u32);
            }
            // Enhanced: a quitter's missing CRC on its last frame.
            net_crc.slot_crc_excused = network.crc_excused_slots(logic_frame);
            if catch_up.is_some() {
                // Re-simulating: the network is not in game yet, but we
                // were, as the survivor saw us.
                net_crc.slot_names[local_slot] = game_info.slots[local_slot].name.clone();
                net_crc.slot_connected[local_slot] = true;
            }
            // NET-M: no CRC comparison inside a resync's quiet window (the
            // CRCs executing there describe the states before it).
            let quiet = !recovery.crc_check_armed(logic_frame);
            net_crc.saw_crc_mismatch = network.saw_crc_mismatch() || quiet;
            let had_check = net_crc.last_check.clone();
            if catch_up.is_none() && first_frame_at.is_none() {
                first_frame_at = Some(now());
            }
            let end_timer_before = started.list.scripts.as_ref().map(|s| s.end_game_timer);
            // The secret unit's content, before the frame whose commands
            // first summon it (`oxide_hour_logic::kaiju`).
            oxide_hour_logic::kaiju::before_frame(
                started.kaiju,
                started.list,
                started.ctx,
                &commands,
                None,
            );
            let mut crc = LogicCrc::new(interval);
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: Some(&mut crc),
                ai_overrides: started.ai_overrides,
                ai_base: Some(started.ai_base),
            };
            // A CRC frame's dump, kept for a desync report.
            let dump = options.replay_dir.is_some()
                && logic_frame != 0
                && logic_frame.is_multiple_of(interval);
            if dump {
                let mut debug = CrcDebug::new(logic_frame);
                debug.object_headers = crate::replay::crc_object_headers(started.list, started.ctx);
                debug.partition_cells = true;
                set_crc_debug(Some(debug));
            }
            let logic_at = Instant::now();
            let result = update_network_frame(started.list, started.ctx, &mut hooks, &mut net_crc);
            logic_secs += logic_at.elapsed().as_secs_f64();
            if quiet {
                net_crc.saw_crc_mismatch = network.saw_crc_mismatch();
            }
            if dump {
                if let Some(debug) = take_crc_debug() {
                    dumps.push_back(debug);
                    while dumps.len() > KEPT_CRC_DUMPS {
                        dumps.pop_front();
                    }
                }
            }
            commands.reset();
            summary.frames_run += 1;
            if let Err(error) = result {
                summary.stop = Some((logic_frame, error));
                break;
            }
            // The end of the game (see the module docs): the timer starts
            // with `doVictory`/`doDefeat`, and `ScriptEngine::update`
            // appends `MSG_CLEAR_GAME_DATA` when it runs out, earlier in
            // the frame than the CRC.
            if let (Some(before), Some(scripts)) = (end_timer_before, started.list.scripts.as_ref())
            {
                let after = scripts.end_game_timer;
                if before < 0 && after > 0 && summary.outcome.is_none() {
                    summary.outcome = Some((logic_frame, scripts.victorious == Some(true)));
                }
                if before > 0 && after == 0 && summary.game_over.is_none() {
                    summary.game_over = Some(logic_frame);
                    if catch_up.is_none() {
                        stream.push(NetMessage::new(MSG_CLEAR_GAME_DATA));
                    }
                }
            }
            for (player, &now_defeated) in started.ctx.players.is_defeated.iter().enumerate() {
                if now_defeated && !player_defeated[player] {
                    summary.defeats.push((logic_frame, player as i32));
                }
            }
            player_defeated = started.ctx.players.is_defeated;
            if started.ctx.players.single_alliance_remaining && summary.alliance_end.is_none() {
                summary.alliance_end = Some(logic_frame);
            }
            if let Some(value) = net_crc.outgoing.take() {
                summary.crc_history.push((logic_frame, value));
                // `TheMessageStream` hands it to the next client frame
                // ahead of that frame's input.
                let message = logic_crc_message(human as i32, value);
                match catch_up.as_mut() {
                    // Re-simulating: the dead process sent this CRC. Send it
                    // again where the survivor says it executes, or (the
                    // frame just before the rejoin point, not yet sent by
                    // anyone) as the live game would; else it already ran.
                    Some(c) => {
                        let listed = c
                            .accept
                            .crc_sends
                            .iter()
                            .find(|&&(crc_frame, _)| crc_frame == logic_frame)
                            .map(|&(_, exec)| exec);
                        if let Some(exec) = listed {
                            c.pending_crcs.push((exec, message));
                            crc_sends.push((logic_frame, exec));
                        } else if logic_frame + 1 == c.accept.point.frame {
                            stream.push(message);
                            stream_crc_frame = Some(logic_frame);
                        }
                    }
                    None => {
                        stream.push(message);
                        stream_crc_frame = Some(logic_frame);
                    }
                }
            }
            // `VictoryConditions::update` marks a defeated AI slot's last
            // frame (`VictoryConditions.cpp:204-216`).
            for slot in 0..MAX_SLOTS {
                if defeated[slot] || !game_info.slots[slot].is_ai() {
                    continue;
                }
                if let Some(player) = slot_players[slot] {
                    if started.ctx.players.is_defeated.get(player) == Some(&true) {
                        defeated[slot] = true;
                        network.set_slot_last_frame_in_game(slot, logic_frame);
                        ai_last_frames.push((slot as u8, logic_frame));
                    }
                }
            }
            if net_crc.last_check != had_check {
                if let Some(check) = &net_crc.last_check {
                    summary.crc_checks.push(check.clone());
                }
            }
            if net_crc.saw_crc_mismatch && summary.desync.is_none() {
                network.set_saw_crc_mismatch();
                if let Some(check) = &net_crc.mismatch {
                    let local_crc = check
                        .crcs
                        .iter()
                        .find(|&&(p, _)| p == human as i32)
                        .map(|&(_, c)| c);
                    let crc_frame = local_crc.and_then(|value| {
                        summary
                            .crc_history
                            .iter()
                            .rev()
                            .find(|&&(f, c)| f < check.frame && c == value)
                            .map(|&(f, _)| f)
                    });
                    let info = DesyncInfo {
                        frame: check.frame,
                        crc_frame,
                        crcs: check
                            .crcs
                            .iter()
                            .map(|&(player, crc)| PlayerCrc {
                                player,
                                slot: slot_of(player),
                                crc,
                            })
                            .collect(),
                        num_players: check.num_players,
                        local_player: human as i32,
                    };
                    events.push(LanGameEvent::CrcMismatch(info.clone()));
                    // `Network::setSawCRCMismatch`'s `logCRCMismatch`, and
                    // (not in retail) the desync report.
                    with_recorder(&mut recorder, &mut summary.record_error, |r| {
                        r.log_crc_mismatch()
                    });
                    if let Some(dir) = &options.replay_dir {
                        let stem = recorder.as_ref().map_or_else(
                            || format!("Desync_frame{}", info.frame),
                            |r| r.timestamped_stem(),
                        );
                        let path = dir.join(format!("{stem}_desync_slot{local_slot}.txt"));
                        let report = desync_report(&info, local_crc, &dumps);
                        match std::fs::create_dir_all(dir)
                            .and_then(|()| std::fs::write(&path, report.to_text()))
                        {
                            Ok(()) => summary.desync_report = Some(path),
                            Err(error) => {
                                summary.record_error = Some(format!("{}: {error}", path.display()))
                            }
                        }
                    }
                    // NET-M recovery hook 3: hold every peer at the next
                    // frame and copy the host's logic over.
                    let _ = recovery.on_desync(
                        &network,
                        started.ctx.frame,
                        now(),
                        Some(&mut crate::lan_recovery::snapshot_of(
                            started,
                            options.fail_restore,
                        )),
                    );
                    summary.desyncs.push(info.clone());
                    summary.desync = Some(info);
                }
            }
            if catch_up.is_none() {
                let frame_secs = client_secs + started_at.elapsed().as_secs_f64();
                busy_secs = busy_secs * 0.9 + frame_secs * 0.1;
            }
            client_secs = 0.0;
            need_client_frame = true;
        }

        if quit {
            network.quit_game();
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline && !network.are_all_queues_empty() {
                network.liteupdate(started.ctx.frame, now());
                std::thread::sleep(options.idle_sleep);
            }
            network.liteupdate(started.ctx.frame, now());
        }
        // `MSG_CLEAR_GAME_DATA` reaches the command list and stops the
        // recording (`updateRecord`), unless the logic failed.
        if let Some(r) = recorder.as_mut() {
            let frame = started.ctx.frame;
            if summary.stop.is_none() {
                let mut clear = NetMessage::new(MSG_CLEAR_GAME_DATA);
                clear.player_index = human as i32;
                if let Err(error) = r.record(frame, &clear) {
                    summary.record_error = Some(error.to_string());
                }
            }
            match r.finish(frame) {
                Ok(path) => summary.replay = Some(path),
                Err(error) => summary.record_error = Some(error.to_string()),
            }
        }
        summary.local_status = network.local_status();
        let (resends, traffic) = network.totals();
        summary.net.resends = resends;
        summary.net.frame_resends = network.frame_resends_served();
        summary.net.traffic = traffic;
        summary.net.pacing = network.pacing();
        if let Some(first) = first_frame_at {
            summary.game_time = now().saturating_sub(first);
        }
        Ok(summary)
    })
}

/// How many CRC frames' dumps the loop keeps: the mismatch shows when the
/// CRC messages execute, up to the run-ahead (at most `MAX_FRAMES_AHEAD`,
/// above one CRC interval) after their CRC frame.
const KEPT_CRC_DUMPS: usize = 3;

/// Runs `f` on the recorder; an error is kept in `error` and ends the
/// recording.
fn with_recorder(
    recorder: &mut Option<crate::lan_replay::LanRecorder>,
    error: &mut Option<String>,
    f: impl FnOnce(&mut crate::lan_replay::LanRecorder) -> io::Result<()>,
) {
    if let Some(r) = recorder.as_mut() {
        if let Err(e) = f(r) {
            *error = Some(format!("{}: {e}", r.path().display()));
            *recorder = None;
        }
    }
}

/// `DisconnectManager`'s `TheRecorder->logPlayerDisconnect` for each slot
/// the network marked disconnected.
fn note_disconnects(
    recorder: &mut Option<crate::lan_replay::LanRecorder>,
    error: &mut Option<String>,
    events: &[NetEvent],
) {
    for event in events {
        if let NetEvent::SlotDisconnected { slot } = event {
            with_recorder(recorder, error, |r| r.log_player_disconnect(*slot as usize));
        }
    }
}

/// The desync report for `info`: our compared CRC, and the dump of the CRC
/// frame it was computed on (else the latest dump kept).
fn desync_report(
    info: &DesyncInfo,
    local_crc: Option<u32>,
    dumps: &std::collections::VecDeque<CrcDebug>,
) -> crate::desync_report::DesyncReport {
    let dump = dumps
        .iter()
        .find(|d| Some(d.frame) == info.crc_frame)
        .or_else(|| dumps.back());
    crate::desync_report::DesyncReport {
        frame: info.frame,
        crc_frame: info.crc_frame,
        local_player: info.local_player,
        num_players: info.num_players,
        local_crc,
        crcs: info
            .crcs
            .iter()
            .map(|c| crate::desync_report::ReportCrc {
                player: c.player,
                slot: c.slot,
                crc: c.crc,
            })
            .collect(),
        dump_frame: dump.map(|d| d.frame),
        dump: dump.map_or_else(Vec::new, |d| {
            d.lines
                .iter()
                .map(|line| line.replace(['\r', '\n'], " "))
                .collect()
        }),
    }
}

/// What a survivor needs to answer a rejoin request.
struct RejoinState<'a> {
    /// The logic frame we run next (not yet made ready).
    next_frame: u32,
    seed: i32,
    game: &'a GameInfo,
    options: &'a LanGameOptions,
    executed: &'a [(u32, NetMessage)],
    crc_sends: &'a [(u32, u32)],
    /// Our logic CRCs by the frame that computed them.
    crc_history: &'a [(u32, u32)],
    /// `(slot, frame)` of each defeated AI slot's last frame in game.
    ai_last_frames: &'a [(u8, u32)],
    /// Our logic's time so far ([`RejoinAccept::logic_ms`]).
    logic_ms: u32,
}

/// Polls the rejoin service: answers a request with the command log (and,
/// when asked, a snapshot of the logic from `capture`, with its CRC) and
/// holds the game at the next frame (`Network::begin_rejoin`), and lets
/// the rejoiner back in when it is ready (`Network::finish_rejoin`).
fn serve_rejoin(
    server: &mut RejoinServer,
    network: &mut Network,
    service: &mut RejoinService,
    state: RejoinState<'_>,
    capture: &mut dyn FnMut(u32) -> (Vec<u8>, u32),
    served: &mut Vec<(u32, u32, u32, u32, Duration)>,
    events: &mut Vec<LanGameEvent>,
) {
    let RejoinService { serving, held } = service;
    let mut events_in = server.poll();
    // A held request goes first, until its point settles.
    if let Some(h) = held.take() {
        events_in.insert(
            0,
            RejoinServerEvent::Request {
                session: h.session,
                request: h.request,
            },
        );
        *held = Some(h);
    }
    for event in events_in {
        match event {
            RejoinServerEvent::Request { session, request } => {
                let slot = usize::from(request.slot);
                let deny = if request.game_id != state.seed {
                    Some(RejoinDeny::WrongGame)
                } else if (request.exe_crc, request.ini_crc) != state.options.build_checksums {
                    Some(RejoinDeny::CrcMismatch)
                } else if serving.is_some()
                    || held.as_ref().is_some_and(|h| h.session != session)
                    || slot >= MAX_SLOTS
                    || !state.game.slots[slot].is_human()
                    || !network.can_begin_rejoin(slot as u32)
                {
                    Some(RejoinDeny::BadSlot)
                } else {
                    None
                };
                if let Some(reason) = deny {
                    if held.as_ref().is_some_and(|h| h.session == session) {
                        *held = None;
                        network.cancel_rejoin_request();
                    }
                    let _ = server.deny(session, reason);
                    continue;
                }
                // Not in retail: hold the request until no survivor can
                // have run the frame with the dead process's commands.
                if network.rejoin_pending(slot as u32, state.next_frame) {
                    let since = held
                        .as_ref()
                        .filter(|h| h.session == session)
                        .map_or_else(Instant::now, |h| h.since);
                    if since.elapsed() >= REJOIN_SETTLE_LIMIT {
                        *held = None;
                        network.cancel_rejoin_request();
                        let _ = server.deny(session, RejoinDeny::BadSlot);
                    } else {
                        *held = Some(HeldRequest {
                            session,
                            request,
                            since,
                        });
                    }
                    continue;
                }
                *held = None;
                let Some(point) = network.begin_rejoin(slot as u32, state.next_frame) else {
                    let _ = server.deny(session, RejoinDeny::BadSlot);
                    continue;
                };
                let crc_sends: Vec<(u32, u32)> = state
                    .crc_sends
                    .iter()
                    .copied()
                    .filter(|&(_, exec)| exec >= point.frame)
                    .collect();
                let crcs = state
                    .crc_history
                    .iter()
                    .copied()
                    .filter(|&(frame, _)| {
                        frame + 1 == point.frame || crc_sends.iter().any(|&(f, _)| f == frame)
                    })
                    .collect();
                // The logic between frames: the state the rejoiner runs
                // `point.frame` from.
                let captured_at = Instant::now();
                // Not in retail: the state goes compressed.
                let snapshot = request
                    .snapshot
                    .then(|| capture(point.frame))
                    .filter(|(bytes, _)| !bytes.is_empty())
                    .map(|(bytes, crc)| SnapshotOffer::pack(&bytes, crc));
                let offer = snapshot.as_ref().map(|(offer, _)| *offer);
                served.push((
                    slot as u32,
                    point.frame,
                    offer.map_or(0, |o| o.len),
                    offer.map_or(0, |o| o.raw_len),
                    captured_at.elapsed(),
                ));
                let accept = RejoinAccept {
                    point,
                    log: state
                        .executed
                        .iter()
                        .filter(|(frame, _)| *frame < point.frame)
                        .cloned()
                        .collect(),
                    crc_sends,
                    crcs,
                    ai_last_frames: state.ai_last_frames.to_vec(),
                    logic_ms: state.logic_ms,
                    snapshot: offer,
                };
                if server
                    .accept(session, accept, snapshot.map(|(_, bytes)| bytes))
                    .is_ok()
                {
                    *serving = Some(Serving {
                        session,
                        slot: slot as u32,
                    });
                    events.push(LanGameEvent::Net(NetEvent::RejoinStarted {
                        slot: slot as u32,
                        frame: point.frame,
                    }));
                } else {
                    network.cancel_rejoin();
                }
            }
            RejoinServerEvent::SnapshotSent { .. } => {}
            RejoinServerEvent::Ready { session } => {
                if let Some(s) = serving.take_if(|s| s.session == session) {
                    network.finish_rejoin();
                    events.push(LanGameEvent::Net(NetEvent::PlayerRejoined { slot: s.slot }));
                }
            }
            RejoinServerEvent::Closed { session } => {
                if held.as_ref().is_some_and(|h| h.session == session) {
                    *held = None;
                    network.cancel_rejoin_request();
                }
                if let Some(s) = serving.take_if(|s| s.session == session) {
                    network.cancel_rejoin();
                    events.push(LanGameEvent::Net(NetEvent::RejoinFailed { slot: s.slot }));
                }
            }
        }
    }
}

/// `GameLogic::startNewGame`'s end (`GameLogic.cpp:2166-2178`): tell the
/// others we have loaded, then wait for every human slot's
/// `LoadComplete`, a `TimeOutGameStart`, or every missing player's
/// `PROGRESS_COMPLETE_TIMEOUT` (`testTimeOut`). Other events are kept for
/// the first frame's callback.
fn wait_for_load_complete(
    network: &mut Network,
    game: &GameInfo,
    events: &mut Vec<LanGameEvent>,
    now: &dyn Fn() -> Duration,
    options: &LanGameOptions,
) {
    let mut complete = [false; MAX_SLOTS];
    let mut heard_from = [now(); MAX_SLOTS];
    for (slot, done) in complete.iter_mut().enumerate() {
        if !game.slots[slot].is_human() {
            *done = true;
        }
    }
    network.load_progress_complete();
    network.liteupdate(0, now());
    let mut forced = false;
    loop {
        for event in network.take_events() {
            match event {
                NetEvent::LoadComplete { slot } if (slot as usize) < MAX_SLOTS => {
                    complete[slot as usize] = true;
                    heard_from[slot as usize] = now();
                }
                NetEvent::LoadProgress { slot, .. } if (slot as usize) < MAX_SLOTS => {
                    heard_from[slot as usize] = now();
                }
                NetEvent::TimeOutGameStart => forced = true,
                other => events.push(LanGameEvent::Net(other)),
            }
        }
        if forced || complete.iter().all(|&c| c) {
            return;
        }
        let current = now();
        let all_timed_out = (0..MAX_SLOTS).filter(|&slot| !complete[slot]).all(|slot| {
            heard_from[slot] + PROGRESS_COMPLETE_TIMEOUT * options.clock_scale.max(1) <= current
        });
        if all_timed_out {
            return;
        }
        std::thread::sleep(options.idle_sleep.max(Duration::from_millis(1)) * 10);
        network.liteupdate(0, now());
    }
}

/// A logic command as the network carries it.
fn net_message(message: &LogicMessage) -> NetMessage {
    let command = crate::replay::replay_command(&ScheduledCommand::new(0, message.clone()));
    NetMessage::from(&command)
}

/// A relayed command as the logic dispatches it (`constructGameMessage`
/// has already stamped the sender's player index).
fn logic_message(message: &NetMessage) -> LogicMessage {
    let mut out = LogicMessage::new(message.message_type, message.player_index);
    out.arguments = message
        .wire_arguments()
        .iter()
        .map(|argument| match *argument {
            ReplayArgument::Integer(value) => MessageArgument::Integer(value),
            ReplayArgument::Real(value) => MessageArgument::Real(value),
            ReplayArgument::Boolean(value) => MessageArgument::Boolean(value),
            ReplayArgument::ObjectId(value) => MessageArgument::ObjectId(value as u32),
            ReplayArgument::DrawableId(value) => MessageArgument::DrawableId(value as u32),
            ReplayArgument::TeamId(value) => MessageArgument::TeamId(value),
            ReplayArgument::Location { x, y, z } => MessageArgument::Location([x, y, z]),
            ReplayArgument::Pixel { x, y } => MessageArgument::Pixel([x, y]),
            ReplayArgument::PixelRegion {
                lo_x,
                lo_y,
                hi_x,
                hi_y,
            } => MessageArgument::PixelRegion([lo_x, lo_y, hi_x, hi_y]),
            ReplayArgument::Timestamp(value) => MessageArgument::Timestamp(value),
            ReplayArgument::WideChar(value) => MessageArgument::WideChar(value),
        })
        .collect();
    out
}

/// A two-slot 1v1 LAN `GameInfo` as `LANGameInfo::startGame` leaves it:
/// both slots human, at `ips[i]:port`, random factions, colours and
/// starts, every other slot closed.
pub fn two_player_lan_game(map: &[u8], seed: i32, ips: [u32; 2], port: u16) -> GameInfo {
    let mut info = GameInfo {
        map: map.to_vec(),
        seed,
        crc_interval: NET_CRC_INTERVAL,
        starting_cash: 10000,
        ..GameInfo::default()
    };
    for (slot, &ip) in ips.iter().enumerate() {
        info.slots[slot] = GameSlot {
            state: SlotState::Player,
            is_accepted: true,
            name: format!("Peer{}", slot + 1).encode_utf16().collect(),
            ip,
            port,
            ..GameSlot::default()
        };
    }
    info
}

/// [`SelfTestOptions`]' network clock speed-up.
const SELFTEST_CLOCK_SCALE: u32 = 8;

/// The self test's network timing: retail's, with the timeouts scaled by
/// the clock speed-up so they stay in real time.
pub fn selftest_timing(clock_scale: u32) -> NetworkTiming {
    let scale = clock_scale.max(1) as i32;
    NetworkTiming {
        disconnect_time: NetworkTiming::RETAIL.disconnect_time * scale,
        player_timeout_time: NetworkTiming::RETAIL.player_timeout_time * scale,
        disconnect_screen_notify_time: NetworkTiming::RETAIL.disconnect_screen_notify_time * scale,
        ..NetworkTiming::RETAIL
    }
}

/// The bot-driven self test's setup: human peers in threads over loopback,
/// plus computers every peer's logic runs.
#[derive(Debug, Clone)]
pub struct SelfTestOptions {
    pub map: Vec<u8>,
    pub seed: i32,
    /// Logic frames each peer runs at most (the game may end sooner).
    pub frames: u32,
    /// The first two peers' addresses (all peers use `port`).
    pub ips: [Ipv4Addr; 2],
    /// Further human peers, in slots 2 on.
    pub more_ips: Vec<Ipv4Addr>,
    pub port: u16,
    /// Draw one extra logic random number on this peer before this frame:
    /// a deliberate desync.
    pub perturb: Option<(usize, u32)>,
    /// Further `(peer, frame)` draws like [`SelfTestOptions::perturb`].
    pub perturbs: Vec<(usize, u32)>,
    /// A computer (`SLOT_EASY_AI` to `SLOT_BRUTAL_AI`) in the first slot
    /// after the humans (slot 2 with two peers); the map must seat it.
    pub ai: Option<SlotState>,
    /// Further computers, in the slots after it.
    pub computers: Vec<SlotState>,
    /// `(slot, team)`: `GameSlot::team_number` for these slots (the rest
    /// stay without a team, -1).
    pub teams: Vec<(usize, i32)>,
    /// This peer surrenders (the quit menu's Surrender, [`surrender`]) on
    /// this frame and stops ordering.
    pub surrender: Option<(usize, u32)>,
    /// This peer leaves the game on this frame while the others play on.
    pub leave: Option<(usize, u32, LeaveMode)>,
    /// Add one to the experience of the live object with the lowest ID on
    /// this peer before this frame: a deliberate desync in one object's
    /// CRC (`m_experienceTracker`).
    pub perturb_object: Option<(usize, u32)>,
    /// The capabilities every peer's lobby negotiated
    /// (`CAP_RECOVERY` turns desync recovery on under `Enhanced`).
    pub capabilities: Capabilities,
    /// This peer's desync-recovery restores fail
    /// ([`LanGameOptions::fail_restore`]).
    pub fail_restore: Option<usize>,
    /// The network profile every peer plays (as if negotiated).
    pub profile: NetProfile,
    /// The peers' options; a `replay_dir` is shared, each peer recording
    /// into its own `peer<slot>` directory below it.
    pub options: LanGameOptions,
}

/// How [`SelfTestOptions::leave`]'s peer leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaveMode {
    /// The disconnect screen's quit: `on_frame` returns `false`
    /// (`Network::quit_game`).
    Quit,
    /// The quit menu's exit ([`exit_game`]), then no more orders.
    Exit,
}

impl Default for SelfTestOptions {
    fn default() -> Self {
        Self {
            map: b"maps\\alpine assault\\alpine assault.map".to_vec(),
            seed: 0x1d0e_5eed,
            frames: 10_000,
            ips: [Ipv4Addr::new(127, 0, 0, 1), Ipv4Addr::new(127, 0, 0, 2)],
            more_ips: Vec::new(),
            port: 8088,
            perturb: None,
            perturbs: Vec::new(),
            ai: None,
            computers: Vec::new(),
            teams: Vec::new(),
            surrender: None,
            leave: None,
            perturb_object: None,
            capabilities: Capabilities::default(),
            fail_restore: None,
            profile: NetProfile::Retail,
            options: LanGameOptions {
                // Retail's 30 frames a second on a clock eight times
                // faster, with the timeouts kept in real time.
                timing: selftest_timing(SELFTEST_CLOCK_SCALE),
                display_fps: Some(60.0),
                idle_sleep: Duration::from_micros(250),
                clock_scale: SELFTEST_CLOCK_SCALE,
                link: None,
                link_seed: 0,
                slow_peer: None,
                build_checksums: (0, 0),
                replay_dir: None,
                fail_restore: false,
                mesh: false,
                force_mesh: false,
                block: None,
                rejoin_snapshot: true,
                rejoin_bad_snapshot: false,
                rejoin_hold: Duration::ZERO,
                rejoin_tcp_stall: None,
            },
        }
    }
}

impl SelfTestOptions {
    /// Every human peer's address, by slot.
    pub fn peer_ips(&self) -> Vec<Ipv4Addr> {
        self.ips.iter().chain(&self.more_ips).copied().collect()
    }

    /// Every computer, in slot order after the humans.
    pub fn all_computers(&self) -> Vec<SlotState> {
        self.ai.iter().chain(&self.computers).copied().collect()
    }

    /// The `GameInfo` every peer starts from.
    pub fn game(&self) -> io::Result<GameInfo> {
        let ips = self.peer_ips();
        let computers = self.all_computers();
        if ips.len() + computers.len() > MAX_SLOTS {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "more players than slots",
            ));
        }
        let mut game = two_player_lan_game(
            &self.map,
            self.seed,
            [u32::from(ips[0]), u32::from(ips[1])],
            self.port,
        );
        for (slot, &ip) in ips.iter().enumerate().skip(2) {
            game.slots[slot] = GameSlot {
                ip: u32::from(ip),
                name: format!("Peer{}", slot + 1).encode_utf16().collect(),
                ..game.slots[0].clone()
            };
        }
        for (index, &state) in computers.iter().enumerate() {
            // `GameSlot::setState` for a computer: accepted, with the map.
            game.slots[ips.len() + index] = GameSlot {
                state,
                is_accepted: true,
                has_map: true,
                name: "Computer".encode_utf16().collect(),
                ..GameSlot::default()
            };
        }
        for &(slot, team) in &self.teams {
            if let Some(entry) = game.slots.get_mut(slot) {
                entry.team_number = team;
            }
        }
        Ok(game)
    }
}

/// Two peers in two threads (the logic keeps thread-local state) over
/// loopback, each driving its own player with the [`crate::bot::Bot`]
/// against the other, for `frames` frames. Returns each peer's summary.
pub fn run_two_peer_selftest(
    paths: &InstallPaths,
    test: &SelfTestOptions,
) -> io::Result<[LanGameSummary; 2]> {
    let test = SelfTestOptions {
        more_ips: Vec::new(),
        ..test.clone()
    };
    let mut results = run_selftest(paths, &test)?;
    let b = results.pop().expect("two peers");
    let a = results.pop().expect("two peers");
    Ok([a, b])
}

/// Every human peer of `test` in its own thread (the logic keeps
/// thread-local state) over loopback, each driving its player with the
/// [`crate::bot::Bot`], until `frames` or the end of the game. Returns the
/// summaries in slot order.
///
/// Each peer stops after running frames `0..frames` by quitting
/// (`Network::quit_game`). Under `NetProfile::Enhanced` that quit lets the
/// others finish its frames, so peers stopping at slightly different
/// moments still all run the same frames on the same commands. Under
/// `Retail` it is retail's abrupt quit, whose survivors drop the quitter's
/// commands for the frames they have not run yet (the hole the Enhanced
/// quit closes; see `crates/net/tests/leave.rs`): a peer one frame behind
/// would run its last frames without them. So with `Retail` each peer,
/// having run exactly `frames` frames, holds (servicing the network, so
/// the others still get its resends) until every peer has got there or
/// finished, and only then quits: nobody runs another frame, so the stop
/// cannot change what anyone executed, and a real desync before it still
/// shows.
pub fn run_selftest(
    paths: &InstallPaths,
    test: &SelfTestOptions,
) -> io::Result<Vec<LanGameSummary>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    let game = test.game()?;
    let ips = test.peer_ips();
    let peers = ips.len();
    // Peers at the stop frame or finished, for the Retail stop.
    let arrived = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..ips.len())
        .map(|slot| {
            let paths = paths.clone();
            let test = test.clone();
            let mut options = test.options.clone();
            options.replay_dir = options
                .replay_dir
                .map(|dir| dir.join(format!("peer{slot}")));
            options.fail_restore = test.fail_restore == Some(slot);
            let arrived = Arc::clone(&arrived);
            let start = LanGameStart {
                game: game.clone(),
                options: Vec::new(),
                local_slot: slot as i32,
                local_ip: u32::from(ips[slot]),
                local_port: test.port,
                seed: test.seed,
                capabilities: test.capabilities,
                net_profile: test.profile,
            };
            std::thread::Builder::new()
                .name(format!("lan-peer-{slot}"))
                .stack_size(64 << 20)
                .spawn(move || {
                    let mut bot = crate::bot::Bot::new(crate::bot::BotConfig::default());
                    let mut quiet = false;
                    let mut held_since: Option<Instant> = None;
                    let result = run_lan_game_with(&paths, &start, &options, |frame| {
                        if frame.idle {
                            return Ok(true);
                        }
                        let now = frame.live.ctx.frame;
                        if now >= test.frames {
                            if test.profile.is_enhanced() {
                                return Ok(false);
                            }
                            let since = *held_since.get_or_insert_with(|| {
                                arrived.fetch_add(1, Ordering::SeqCst);
                                Instant::now()
                            });
                            // A peer that never gets here (stopped by an
                            // error) must not hold the others for ever.
                            let all = arrived.load(Ordering::SeqCst) >= peers;
                            frame.hold = !all && since.elapsed() < Duration::from_secs(60);
                            return Ok(frame.hold);
                        }
                        if let Some((leaver, at, mode)) = test.leave {
                            if leaver == slot && now >= at {
                                match mode {
                                    LeaveMode::Quit => return Ok(false),
                                    LeaveMode::Exit if !quiet => {
                                        exit_game(frame.live);
                                        quiet = true;
                                        return Ok(true);
                                    }
                                    LeaveMode::Exit => {}
                                }
                            }
                        }
                        if test.perturb == Some((slot, now)) || test.perturbs.contains(&(slot, now))
                        {
                            frame.live.ctx.random.next_u32();
                        }
                        if test.perturb_object == Some((slot, now)) {
                            let list = &mut *frame.live.list;
                            let lowest = list.iter_list().map(|o| o.id).min();
                            if let Some(index) = lowest.and_then(|id| list.find(id)) {
                                list.objects[index].experience += 1;
                            }
                        }
                        if test.surrender == Some((slot, now)) && surrender(frame.live) {
                            quiet = true;
                            return Ok(true);
                        }
                        if !quiet {
                            bot.think(frame.live)?;
                        }
                        Ok(true)
                    });
                    if held_since.is_none() {
                        arrived.fetch_add(1, Ordering::SeqCst);
                    }
                    result
                })
        })
        .collect::<io::Result<_>>()?;
    let mut results = Vec::new();
    for handle in handles {
        results.push(
            handle
                .join()
                .map_err(|_| io::Error::other("a LAN peer panicked"))??,
        );
    }
    Ok(results)
}

/// [`selftest_report`]'s verdict and text.
#[derive(Debug, Clone)]
pub struct SelfTestReport {
    /// Every peer ran without a logic error or desync, every CRC check
    /// matched and the peers agree on every CRC and executed command.
    pub ok: bool,
    pub text: String,
}

/// A report of a [`run_selftest`] run that took `wall`: sync (CRC
/// agreement over every interval, executed commands), stalls (count,
/// total, longest, network clock), effective frame rate and the game's
/// end, per peer.
pub fn selftest_report(
    test: &SelfTestOptions,
    peers: &[LanGameSummary],
    wall: Duration,
) -> SelfTestReport {
    use std::fmt::Write;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "profile {:?}  humans {}  computers {:?}  map {}  seed {:#x}  frames {}  clock x{}",
        test.profile,
        peers.len(),
        test.all_computers(),
        String::from_utf8_lossy(&test.map),
        test.seed,
        test.frames,
        test.options.clock_scale
    );
    let _ = writeln!(text, "link {:?}", test.options.link);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    for (slot, peer) in peers.iter().enumerate() {
        let (longest_at, longest) = peer
            .stalls
            .iter()
            .copied()
            .max_by_key(|&(_, d)| d)
            .unwrap_or_default();
        let stalled: Duration = peer.stalls.iter().map(|&(_, d)| d).sum();
        let _ = writeln!(
            text,
            "peer {slot}: frames {}  crc frames {}  checks {}  commands {}  stalls {} \
             (total {:.0} ms, longest {:.0} ms at frame {longest_at})  waited {:.1} s  \
             game time {:.1} s  \
             fps {:.2}  outcome {:?}  alliance end {:?}  game over {:?}  defeats {:?}  \
             status {:?}  desync {:?}  stop {:?}",
            peer.frames_run,
            peer.crc_history.len(),
            peer.crc_checks.len(),
            peer.executed.len(),
            peer.stalls.len(),
            ms(stalled),
            ms(longest),
            peer.waited.as_secs_f64(),
            peer.game_time.as_secs_f64(),
            peer.effective_fps(),
            peer.outcome,
            peer.alliance_end,
            peer.game_over,
            peer.defeats,
            peer.local_status,
            peer.desync,
            peer.stop.as_ref().map(|(f, e)| format!("{f}: {e}"))
        );
    }
    let Some(first) = peers.first() else {
        return SelfTestReport { ok: false, text };
    };
    let common = peers.iter().map(|p| p.frames_run).min().unwrap_or(0);
    let upto = |s: &LanGameSummary| -> Vec<(u32, NetMessage)> {
        s.executed
            .iter()
            .filter(|(f, _)| *f < common)
            .cloned()
            .collect()
    };
    let same_crcs = peers.iter().all(|p| p.crc_history == first.crc_history);
    let same_commands = peers.iter().all(|p| upto(p) == upto(first));
    let checks_match = peers
        .iter()
        .all(|p| p.crc_checks.iter().all(|c| !c.mismatch));
    let clean = peers.iter().all(|p| p.stop.is_none() && p.desync.is_none());
    let _ = writeln!(
        text,
        "sync: crcs agree {same_crcs} over {} crc frames; every check matched {checks_match}; \
         commands agree {same_commands} over {common} frames",
        first.crc_history.len()
    );
    if !same_commands {
        let reference = upto(first);
        for (slot, peer) in peers.iter().enumerate() {
            let mine = upto(peer);
            let at = reference
                .iter()
                .zip(&mine)
                .position(|(a, b)| a != b)
                .unwrap_or(reference.len().min(mine.len()));
            if at < reference.len().max(mine.len()) {
                let _ = writeln!(
                    text,
                    "peer {slot} commands differ from peer 0 at index {at}: \
                     peer 0 {:?} / peer {slot} {:?}",
                    reference.get(at),
                    mine.get(at)
                );
            }
        }
    }
    let wall_secs = wall.as_secs_f64();
    let _ = writeln!(
        text,
        "wall {wall_secs:.1} s  wall fps {:.1}",
        if wall_secs > 0.0 {
            f64::from(common) / wall_secs
        } else {
            0.0
        }
    );
    SelfTestReport {
        ok: same_crcs && same_commands && checks_match && clean,
        text,
    }
}

/// The soak's simulated link (network-clock milliseconds): `lag.rs`'s
/// lossy, jittery link with a half-second outage every 20 s.
pub const SOAK_LINK: LinkSpec = LinkSpec {
    delay_ms: 20,
    jitter_ms: 20,
    loss_permille: 30,
    outage: Some((20_000, 500)),
    bursts: None,
    ..LinkSpec::clean(0)
};

/// A home WiFi link (network-clock milliseconds): 2 ms, plus 0 to 3 ms of
/// jitter, 0.5 % loss, and a 300 ms dropout every 30 to 90 s at seeded
/// random times (a microwave, a neighbour's network, a roaming scan).
pub const HOME_WIFI_LINK: LinkSpec = LinkSpec {
    delay_ms: 2,
    jitter_ms: 3,
    loss_permille: 5,
    outage: None,
    bursts: Some(oxide_hour_net::link_sim::Bursts {
        min_gap_ms: 30_000,
        max_gap_ms: 90_000,
        length_ms: 300,
    }),
    ..LinkSpec::clean(0)
};

/// The soak's links by `lan-soak --link` name.
pub fn soak_link(name: &str) -> Option<LinkSpec> {
    match name {
        "lossy" => Some(SOAK_LINK),
        "home-wifi" => Some(HOME_WIFI_LINK),
        _ => None,
    }
}

/// [`soak_options`] with every knob: `computers` brutal computers after the
/// humans (the map seats four players in all), over `link`, and `seed`
/// for both the game and the link's random stream (0 keeps the defaults).
pub fn soak_options_with(
    profile: NetProfile,
    humans: usize,
    computers: usize,
    frames: u32,
    link: LinkSpec,
    seed: u64,
) -> SelfTestOptions {
    let humans = humans.clamp(2, 4);
    let mut test = soak_options(profile, humans, frames);
    test.computers = vec![SlotState::BrutalAi; computers.min(4 - humans)];
    test.options.link = Some(link);
    if seed != 0 {
        test.seed = seed as i32;
        test.options.link_seed = seed;
    }
    test
}

/// The LAN soak's setup for `profile`: two human peers and two brutal
/// computers on a four-player map over [`SOAK_LINK`]; `humans` above two
/// (at most four) seats more peers in place of computers.
pub fn soak_options(profile: NetProfile, humans: usize, frames: u32) -> SelfTestOptions {
    let humans = humans.clamp(2, 4);
    let base = match profile {
        NetProfile::Retail => 40,
        _ => 50,
    };
    let ip = |n: u8| Ipv4Addr::new(127, 0, 0, base + n);
    let mut test = SelfTestOptions {
        map: b"maps\\tournament island\\tournament island.map".to_vec(),
        frames,
        ips: [ip(0), ip(1)],
        more_ips: (2..humans as u8).map(ip).collect(),
        computers: vec![SlotState::BrutalAi; 4 - humans],
        profile,
        ..SelfTestOptions::default()
    };
    test.options.link = Some(SOAK_LINK);
    test
}

/// Runs `test` and reports it ([`selftest_report`]).
pub fn run_soak(paths: &InstallPaths, test: &SelfTestOptions) -> io::Result<SelfTestReport> {
    let started = Instant::now();
    let peers = run_selftest(paths, test)?;
    Ok(selftest_report(test, &peers, started.elapsed()))
}

/// Whether `network`'s disconnect screen is up, for soak measurements.
fn screen_on(network: &oxide_hour_net::network::Network) -> bool {
    network.connection_manager().disconnect_manager().state()
        != oxide_hour_net::connection_manager::DisconnectState::ScreenOff
}
