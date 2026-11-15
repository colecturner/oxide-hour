// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A LAN game: the lobby's [`LanGameStart`] started as retail's `GAME_LAN`
//! and run in lockstep through `iron_dunes_net`'s `Network`.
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
//!   two seconds so the peers get our last packets, and ends.

use std::io;
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

use iron_dunes_formats::game_info::{GameInfo, GameSlot, SlotState, MAX_SLOTS, NET_CRC_INTERVAL};
use iron_dunes_formats::ini::engine_ini_crc;
use iron_dunes_formats::replay::ReplayArgument;
use iron_dunes_logic::command_list::{
    CommandList, GameMessage as LogicMessage, MessageArgument, ScheduledCommand,
};
use iron_dunes_logic::dispatch::misc::{NetworkCrc, NetworkCrcCheck};
use iron_dunes_logic::frame::{update_network_frame, FrameHooks, LogicCrc};
use iron_dunes_logic::player::GameMode;
use iron_dunes_net::command::{GameMessage as NetMessage, NetLocalStatus};
use iron_dunes_net::connection_manager::NetEvent;
use iron_dunes_net::frame_metrics::NetworkTiming;
use iron_dunes_net::lan::api::LanGameStart;
use iron_dunes_net::network::{
    is_transfer_command, Network, MSG_CLEAR_GAME_DATA, MSG_FRAME_TICK, MSG_LOGIC_CRC,
};

use crate::headless::{start_game, InstallPaths, LiveFrame};

/// The build identity in [`lan_checksums`]' `exe_crc`. Bump it whenever a
/// change makes this build's simulation or network protocol incompatible
/// with the previous one.
pub const SIM_PROTOCOL_VERSION: u32 = 1;

/// `PROGRESS_COMPLETE_TIMEOUT` (`GameLogic.h:363`): how long a peer may
/// stay silent while loading before the game starts without it.
const PROGRESS_COMPLETE_TIMEOUT: Duration = Duration::from_millis(60_000);

/// Knobs for [`run_lan_game_with`].
#[derive(Debug, Clone, Copy, PartialEq)]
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
}

impl Default for LanGameOptions {
    fn default() -> Self {
        Self {
            timing: NetworkTiming::RETAIL,
            display_fps: None,
            idle_sleep: Duration::from_millis(1),
            clock_scale: 1,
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
}

/// What [`run_lan_game_with`]'s callback sees before each logic frame.
pub struct LanFrame<'a, 'f, 'c> {
    /// The live game. `commands` are this client's commands; only the
    /// network-range ones are sent, and they execute `run_ahead` frames on.
    pub live: &'a mut LiveFrame<'f, 'c>,
    /// The events since the previous callback, oldest first.
    pub events: Vec<LanGameEvent>,
    /// The desync, from the frame it was detected on; the game keeps
    /// running as retail's does.
    pub desync: Option<&'a DesyncInfo>,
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
}

/// `(exe_crc, ini_crc)` for the lobby's `LanConfig`.
///
/// - `exe_crc` names the build, not its bytes, so Linux and Windows builds
///   of the same source agree: the CRC of `"iron-dunes <version>
///   <commit> sim<SIM_PROTOCOL_VERSION>"`, where `<commit>` is
///   `IRON_DUNES_BUILD_COMMIT` at build time (or `unknown`).
/// - `ini_crc` is retail's `GlobalData::m_iniCRC`: the CRC of every INI
///   file `GameEngine::init` loads, in its order, which is the startup data
///   [`crate::headless::load_game_data`] loads. The command button, command
///   set, challenge and audio files it loads afterwards, `MapCache.ini` and
///   a map's `map.ini` are outside it, as they are outside retail's.
pub fn lan_checksums(paths: &InstallPaths) -> io::Result<(u32, u32)> {
    let identity = build_identity();
    let exe_crc = iron_dunes_net::crc::crc_of(identity.as_bytes());
    let mut fs = paths.open_file_system()?;
    let ini_crc = engine_ini_crc(&mut fs)?.total;
    Ok((exe_crc, ini_crc))
}

/// The string [`lan_checksums`]' `exe_crc` covers.
pub fn build_identity() -> String {
    format!(
        "iron-dunes {} {} sim{}",
        env!("CARGO_PKG_VERSION"),
        option_env!("IRON_DUNES_BUILD_COMMIT").unwrap_or("unknown"),
        SIM_PROTOCOL_VERSION
    )
}

/// [`run_lan_game_with`] with the default options and a callback that sees
/// only the live game.
pub fn run_lan_game<F: FnMut(&mut LiveFrame) -> io::Result<bool>>(
    paths: &InstallPaths,
    start: &LanGameStart,
    mut on_frame: F,
) -> io::Result<LanGameSummary> {
    run_lan_game_with(paths, start, &LanGameOptions::default(), |frame| {
        on_frame(frame.live)
    })
}

/// The LAN game from the lobby's `start`: the network bound to
/// `start.local_ip:local_port`, the game started as `GAME_LAN` with the
/// local slot's player as the local player, the load handshake, then
/// lockstep frames until `on_frame` returns `false` or the network ends the
/// game. `on_frame` runs once before each logic frame; it also receives the
/// network events and the desync as they happen ([`LanFrame`]).
pub fn run_lan_game_with<F>(
    paths: &InstallPaths,
    start: &LanGameStart,
    options: &LanGameOptions,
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
    let mut network = Network::with_timing(options.timing);
    network.set_local_address(start.local_ip, start.local_port);
    network.init_transport()?;
    network.parse_user_list(game, local_slot);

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
                    != iron_dunes_formats::game_info::PLAYERTEMPLATE_OBSERVER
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

        let mut events = Vec::new();
        wait_for_load_complete(&mut network, &game_info, &mut events, &now, options);

        let mut net_crc = NetworkCrc::default();
        let mut commands = CommandList::default();
        // What the logic appended to `TheMessageStream` (the CRC), and the
        // client's orders from `on_frame`.
        let mut stream: Vec<NetMessage> = Vec::new();
        let mut orders: Vec<NetMessage> = Vec::new();
        let mut local: Vec<NetMessage> = Vec::new();
        let mut defeated = [false; MAX_SLOTS];
        let mut need_client_frame = true;
        let mut quit = false;
        // The smoothed busy time of a client frame plus logic frame.
        let mut busy_secs = 1.0f64 / 30.0;
        loop {
            if need_client_frame {
                need_client_frame = false;
                let started_at = Instant::now();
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
                    };
                    let mut frame = LanFrame {
                        live: &mut live,
                        events: std::mem::take(&mut events),
                        desync: summary.desync.as_ref(),
                        network: &mut network,
                    };
                    on_frame(&mut frame)?
                };
                for message in commands.iter() {
                    if is_transfer_command(message.kind) {
                        orders.push(net_message(message));
                    }
                }
                commands.reset();
                busy_secs = busy_secs * 0.9 + started_at.elapsed().as_secs_f64() * 0.1;
                if !go {
                    quit = true;
                    break;
                }
            }

            let fps = options
                .display_fps
                .unwrap_or_else(|| (1.0 / busy_secs.max(1e-4)).min(1000.0) as f32);
            network.set_display_fps(fps);
            let logic_frame = started.ctx.frame;
            // `TheCommandList` as `GameEngine::update` hands it over: the
            // logic's messages from the last `GameLogic::update` (the CRC),
            // then `GameClient::update`'s `MSG_FRAME_TICK`, then the input
            // the client translated this frame (`GameEngine.cpp`'s client
            // update, `propagateMessages`, then the network).
            local.append(&mut stream);
            local.push(NetMessage::new(MSG_FRAME_TICK));
            local.append(&mut orders);
            network.update(logic_frame, &mut local, now());
            // What stays is outside the network range; see the module docs.
            local.clear();
            events.extend(network.take_events().into_iter().map(LanGameEvent::Net));
            if network
                .take_stream_messages()
                .iter()
                .any(|m| m.message_type == MSG_CLEAR_GAME_DATA)
                || network.local_status() == NetLocalStatus::Postgame
            {
                break;
            }
            if !network.is_frame_data_ready() {
                std::thread::sleep(options.idle_sleep);
                continue;
            }

            let started_at = Instant::now();
            let relayed = network.take_frame_commands();
            for message in &relayed {
                commands.append(logic_message(message));
                summary.executed.push((logic_frame, message.clone()));
            }
            for slot in 0..MAX_SLOTS {
                net_crc.slot_names[slot] = network.player_name(slot as u32);
                net_crc.slot_connected[slot] = network.is_player_connected(slot as u32);
            }
            net_crc.saw_crc_mismatch = network.saw_crc_mismatch();
            let had_check = net_crc.last_check.clone();
            let mut crc = LogicCrc::new(interval);
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: Some(&mut crc),
                ai_overrides: started.ai_overrides,
            };
            let result = update_network_frame(started.list, started.ctx, &mut hooks, &mut net_crc);
            commands.reset();
            summary.frames_run += 1;
            if let Err(error) = result {
                summary.stop = Some((logic_frame, error));
                break;
            }
            if let Some(value) = net_crc.outgoing.take() {
                summary.crc_history.push((logic_frame, value));
                // `TheMessageStream` hands it to the next client frame
                // ahead of that frame's input.
                let mut message = NetMessage::new(MSG_LOGIC_CRC);
                message.player_index = human as i32;
                message
                    .arguments
                    .push(ReplayArgument::Integer(value as i32));
                message.arguments.push(ReplayArgument::Boolean(false));
                stream.push(message);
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
                    summary.desync = Some(info);
                }
            }
            busy_secs = busy_secs * 0.9 + started_at.elapsed().as_secs_f64() * 0.1;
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
        summary.local_status = network.local_status();
        Ok(summary)
    })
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
const SELFTEST_CLOCK_SCALE: i32 = 8;

/// The two-peer self test's setup.
#[derive(Debug, Clone)]
pub struct SelfTestOptions {
    pub map: Vec<u8>,
    pub seed: i32,
    /// Logic frames each peer runs.
    pub frames: u32,
    /// The two peers' addresses (both on `port`).
    pub ips: [Ipv4Addr; 2],
    pub port: u16,
    /// Draw one extra logic random number on this peer (0 or 1) before
    /// this frame: a deliberate desync.
    pub perturb: Option<(usize, u32)>,
    pub options: LanGameOptions,
}

impl Default for SelfTestOptions {
    fn default() -> Self {
        Self {
            map: b"maps\\alpine assault\\alpine assault.map".to_vec(),
            seed: 0x1d0e_5eed,
            frames: 10_000,
            ips: [Ipv4Addr::new(127, 0, 0, 1), Ipv4Addr::new(127, 0, 0, 2)],
            port: 8088,
            perturb: None,
            options: LanGameOptions {
                // Retail's 30 frames a second on a clock eight times
                // faster, with the timeouts kept in real time.
                timing: NetworkTiming {
                    disconnect_time: NetworkTiming::RETAIL.disconnect_time * SELFTEST_CLOCK_SCALE,
                    player_timeout_time: NetworkTiming::RETAIL.player_timeout_time
                        * SELFTEST_CLOCK_SCALE,
                    disconnect_screen_notify_time: NetworkTiming::RETAIL
                        .disconnect_screen_notify_time
                        * SELFTEST_CLOCK_SCALE,
                    ..NetworkTiming::RETAIL
                },
                display_fps: Some(60.0),
                idle_sleep: Duration::from_micros(250),
                clock_scale: SELFTEST_CLOCK_SCALE as u32,
            },
        }
    }
}

/// Two peers in two threads (the logic keeps thread-local state) over
/// loopback, each driving its own player with the [`crate::bot::Bot`]
/// against the other, for `frames` frames. Returns each peer's summary.
pub fn run_two_peer_selftest(
    paths: &InstallPaths,
    test: &SelfTestOptions,
) -> io::Result<[LanGameSummary; 2]> {
    let ips = test.ips.map(u32::from);
    let game = two_player_lan_game(&test.map, test.seed, ips, test.port);
    let handles: Vec<_> = (0..2)
        .map(|slot| {
            let paths = paths.clone();
            let test = test.clone();
            let start = LanGameStart {
                game: game.clone(),
                options: Vec::new(),
                local_slot: slot as i32,
                local_ip: ips[slot],
                local_port: test.port,
                seed: test.seed,
            };
            std::thread::Builder::new()
                .name(format!("lan-peer-{slot}"))
                .stack_size(64 << 20)
                .spawn(move || {
                    let mut bot = crate::bot::Bot::new(crate::bot::BotConfig::default());
                    run_lan_game_with(&paths, &start, &test.options, |frame| {
                        let now = frame.live.ctx.frame;
                        if now >= test.frames {
                            return Ok(false);
                        }
                        if test.perturb == Some((slot, now)) {
                            frame.live.ctx.random.next_u32();
                        }
                        bot.think(frame.live)?;
                        Ok(true)
                    })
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
    let b = results.pop().expect("two peers");
    let a = results.pop().expect("two peers");
    Ok([a, b])
}
