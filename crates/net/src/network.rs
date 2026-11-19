//! A port of `Network.cpp`: the facade a game loop drives once per client
//! frame.
//!
//! Retail's `GameEngine::update` runs `TheNetwork->update()` after the
//! message stream has filled `TheCommandList`, then runs
//! `TheGameLogic->update()` only if `TheNetwork->isFrameDataReady()`. The
//! port's loop is the same with the globals made explicit:
//!
//! ```text
//! net.update(logic.frame(), &mut local_messages, clock.elapsed());
//! if net.is_frame_data_ready() {
//!     let commands = net.take_frame_commands();
//!     logic.run_frame(local_messages_left_over, commands);
//! }
//! ```
//!
//! - `logic_frame` is `TheGameLogic->getFrame()`: the frame the logic will
//!   run next (commands relayed for frame F execute while the logic's
//!   frame counter is F).
//! - `local` is `TheCommandList`: the local player's messages for this
//!   client frame. Network-range messages (`MSG_BEGIN_NETWORK_MESSAGES` <
//!   type < `MSG_END_NETWORK_MESSAGES`, so 1001..=1998) are taken out and
//!   sent for execution `run_ahead` frames on; everything else stays in
//!   `local` for the logic, as it stays on `TheCommandList` in retail.
//!   `MSG_CLEAR_GAME_DATA` in `local` while in game starts the local
//!   player's leave, and is eaten.
//! - `now` is a monotonic clock. It stands in for both `timeGetTime()`
//!   (whole milliseconds, wrapping at 2^32) and `QueryPerformanceCounter`
//!   (nanoseconds, so the performance frequency is 10^9; retail's frame
//!   delay is `frequency / frameRate` in counter ticks, and the truncation
//!   of that division is the only place the unit shows). Retail's clock is
//!   never 0 in practice and some timers treat 0 as "not started", so the
//!   clock should not start at exactly zero.
//! - The per-logic-frame work (sending our command counts for the frames
//!   up to the execution frame) runs at the first non-network message in
//!   `local`, as in retail's `GetCommandsFromCommandList`; network messages
//!   ahead of it are sent first. Retail's `GameClient::update` appends a
//!   `MSG_FRAME_TICK` ([`MSG_FRAME_TICK`], type 1) every client frame, so
//!   the caller must append one to `local` where `GameClient` would.
//!   Without any non-network message the step does not run, as in retail.
//!
//! `MSG_LOGIC_CRC` (1095) is an ordinary network-range message: the game
//! loop puts the local logic CRC message into `local` on the CRC frames,
//! it travels like any command, and each peer's logic compares the CRCs it
//! receives in [`Network::take_frame_commands`]; the logic reports a
//! mismatch back with [`Network::set_saw_crc_mismatch`].

use std::io;
use std::time::Duration;

use iron_dunes_formats::game_info::{GameInfo, NET_CRC_INTERVAL};
use iron_dunes_formats::replay::ReplayArgument;

use crate::command::{
    GameMessage, NetCommandBody, NetCommandMsg, NetLocalStatus, PlayerLeaveCode, MAX_SLOTS,
};
use crate::command_list::NetCommandRef;
use crate::connection_manager::{ConnectionManager, IncomingFilter, NetEvent};
use crate::frame_data::{MAX_FRAMES_AHEAD, MIN_RUNAHEAD};
use crate::frame_metrics::{NetMillis, NetworkTiming};
use crate::profile::{EnhancedPacer, NetProfile, ENHANCED_START_RUN_AHEAD};
use crate::transport::Transport;

/// `GameMessage::MSG_CLEAR_GAME_DATA`.
pub const MSG_CLEAR_GAME_DATA: i32 = 27;
/// `GameMessage::MSG_FRAME_TICK`: `GameClient::update` appends one every
/// client frame.
pub const MSG_FRAME_TICK: i32 = 1;
/// `GameMessage::MSG_BEGIN_NETWORK_MESSAGES`.
pub const MSG_BEGIN_NETWORK_MESSAGES: i32 = 1000;
/// `GameMessage::MSG_SELF_DESTRUCT`.
pub const MSG_SELF_DESTRUCT: i32 = 1093;
/// `GameMessage::MSG_LOGIC_CRC`.
pub const MSG_LOGIC_CRC: i32 = 1095;
/// `GameMessage::MSG_END_NETWORK_MESSAGES`.
pub const MSG_END_NETWORK_MESSAGES: i32 = 1999;

/// The `QueryPerformanceFrequency` of the port's clock: nanoseconds.
const PERF_COUNT_FREQ: i64 = 1_000_000_000;

/// `Network::isTransferCommand`.
pub fn is_transfer_command(message_type: i32) -> bool {
    message_type > MSG_BEGIN_NETWORK_MESSAGES && message_type < MSG_END_NETWORK_MESSAGES
}

/// Not in retail: why [`Network::update`] made no frame ready.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WaitCause {
    /// The frame was made ready.
    #[default]
    Ready,
    /// Every player's commands are in; `timeForNewFrame` holds the frame
    /// to the frame rate (self-slugging included).
    Pacing,
    /// This slot's command count or commands for the frame are missing;
    /// `resend` when it sent more than it announced and was asked again.
    Commands { slot: u32, resend: bool },
    /// The commands are in, but the disconnect manager does not let the
    /// game continue.
    Disconnect,
}

/// Not in retail: what `timeForNewFrame` did, for soak measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PacingStats {
    /// Frames released.
    pub frames: u64,
    /// Of those, frames released on a slowed clock (self-slugging).
    pub slowed_frames: u64,
    /// The delay added to them beyond the frame rate's, nanoseconds.
    pub slowed_ns: u64,
    /// Times the clock was more than two frames late and restarted from
    /// now, giving up the lost time.
    pub resets: u64,
}

/// `Network`.
pub struct Network {
    timing: NetworkTiming,
    conn_mgr: ConnectionManager,
    last_frame: u32,
    local_status: NetLocalStatus,
    frame_rate: i32,
    last_frame_completed: i32,
    did_self_slug: bool,
    /// Not in retail: the enhanced profile's frame-clock pacer.
    pacer: EnhancedPacer,
    next_frame_time: i64,
    frame_data_ready: bool,
    /// Not in retail, a diagnostic: why the last `update` did not make a
    /// frame ready ([`Network::wait_cause`]).
    wait_cause: WaitCause,
    /// Not in retail, a diagnostic ([`Network::pacing`]).
    pacing: PacingStats,
    saw_crc_mismatch: bool,
    players_to_disconnect: Vec<i32>,
    logic_frame: u32,
    now_ms: NetMillis,
    now_counts: i64,
    /// The commands `RelayCommandsToCommandList` put on the list for the
    /// frame just made ready.
    frame_commands: Vec<GameMessage>,
    /// What retail appends to `TheMessageStream`.
    stream_messages: Vec<GameMessage>,
    /// `ThePlayerList` index of `"player%d"` for each slot.
    slot_player_index: [Option<i32>; MAX_SLOTS],
    /// Port addition: the sending and pacing profile, kept across `init`.
    profile: NetProfile,
    /// Port addition: record the local network commands sent, with their
    /// execution frames ([`Network::take_sent_log`]).
    record_sent: bool,
    sent_log: Vec<(u32, GameMessage)>,
    /// Port addition: a rejoin being served: (slot, first frame).
    rejoin: Option<(u32, u32)>,
    /// Port addition: the game's CRC interval (`GameInfo::getCRCInterval`),
    /// the logic frames whose CRCs travel as `MSG_LOGIC_CRC`.
    crc_interval: u32,
    /// Port addition, Enhanced only: the logic frame whose first update
    /// starts a local leave held back past a CRC frame
    /// ([`Network::enhanced_leave_waits_for`]).
    deferred_leave: Option<u32>,
    /// Port addition: plays the Enhanced mesh ([`Network::set_mesh`]).
    mesh: bool,
}

/// Where a rejoining player re-enters lockstep ([`Network::begin_rejoin`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RejoinPoint {
    /// The first logic frame the rejoiner runs live; it re-simulates every
    /// frame before it from the survivor's command log.
    pub frame: u32,
    /// The run-ahead and frame rate in force at `frame`.
    pub run_ahead: u32,
    pub frame_rate: u32,
}

impl Default for Network {
    fn default() -> Self {
        Self::new()
    }
}

impl Network {
    /// `NetworkInterface::createNetwork` followed by `init`, with retail
    /// 1.04's timing values.
    pub fn new() -> Self {
        Self::with_timing(NetworkTiming::RETAIL)
    }

    /// A network with other `TheGlobalData` timing values.
    pub fn with_timing(timing: NetworkTiming) -> Self {
        Self::with_profile(timing, NetProfile::Retail)
    }

    /// A network with `timing` and a [`NetProfile`]; `Retail` is
    /// [`Network::with_timing`].
    pub fn with_profile(timing: NetworkTiming, profile: NetProfile) -> Self {
        let mut network = Self {
            timing,
            conn_mgr: ConnectionManager::new(timing),
            last_frame: 0,
            local_status: NetLocalStatus::Pregame,
            frame_rate: 30,
            last_frame_completed: 0,
            did_self_slug: false,
            pacer: EnhancedPacer::default(),
            next_frame_time: 0,
            frame_data_ready: false,
            wait_cause: WaitCause::Ready,
            pacing: PacingStats::default(),
            saw_crc_mismatch: false,
            players_to_disconnect: Vec::new(),
            logic_frame: 0,
            now_ms: 0,
            now_counts: 0,
            frame_commands: Vec::new(),
            stream_messages: Vec::new(),
            slot_player_index: [None; MAX_SLOTS],
            profile,
            record_sent: false,
            sent_log: Vec::new(),
            rejoin: None,
            crc_interval: NET_CRC_INTERVAL as u32,
            deferred_leave: None,
            mesh: false,
        };
        network.init();
        network
    }

    /// Port addition: plays the Enhanced mesh, when every human advertised
    /// [`crate::profile::CAP_MESH`] (synchronised commands go straight to
    /// every peer; see `ConnectionCore::send_local_command`). Ignored
    /// under the Retail profile. Kept across [`Network::init`].
    pub fn set_mesh(&mut self, mesh: bool) {
        self.mesh = mesh && self.profile.is_enhanced();
        self.conn_mgr.core_mut().set_mesh(self.mesh);
    }

    /// Whether this game plays the mesh.
    pub fn is_mesh(&self) -> bool {
        self.mesh
    }

    /// `Network::init`: a fresh connection manager and a run-ahead of 30
    /// (Enhanced: [`ENHANCED_START_RUN_AHEAD`], which every peer of an
    /// Enhanced game starts with).
    pub fn init(&mut self) {
        self.conn_mgr = ConnectionManager::new(self.timing);
        self.conn_mgr.core_mut().set_profile(self.profile);
        self.conn_mgr.core_mut().set_mesh(self.mesh);
        self.last_frame = 0;
        let run_ahead = if self.profile.is_enhanced() {
            ENHANCED_START_RUN_AHEAD
        } else {
            30i32
                .max(MIN_RUNAHEAD as i32)
                .min((MAX_FRAMES_AHEAD / 2) as i32)
        };
        self.conn_mgr.set_run_ahead(run_ahead);
        self.pacer = EnhancedPacer::default();
        self.pacer.note_run_ahead(0, run_ahead as u32);
        self.frame_rate = 30;
        self.conn_mgr.set_last_execution_frame(run_ahead - 1);
        self.last_frame_completed = run_ahead - 1;
        self.frame_data_ready = false;
        self.did_self_slug = false;
        self.local_status = NetLocalStatus::Pregame;
        self.next_frame_time = 0;
        self.saw_crc_mismatch = false;
        self.players_to_disconnect.clear();
        self.frame_commands.clear();
        self.stream_messages.clear();
        self.deferred_leave = None;
    }

    /// `Network::reset`.
    pub fn reset(&mut self) {
        self.init();
    }

    /// `setLocalAddress`: the address and port the game socket binds to.
    pub fn set_local_address(&mut self, ip: u32, port: u16) {
        self.conn_mgr.set_local_address(ip, port);
    }

    /// `initTransport`.
    pub fn init_transport(&mut self) -> io::Result<()> {
        self.conn_mgr.init_transport()
    }

    /// `attachTransport`.
    pub fn attach_transport(&mut self, transport: Transport) {
        self.conn_mgr.attach_transport(transport);
    }

    /// `Network::parseUserList`: connections for the game's human slots,
    /// then frames 1 to `run_ahead - 1` marked as having no commands.
    pub fn parse_user_list(&mut self, game: &GameInfo, local_slot: usize) {
        self.conn_mgr.core_mut().parse_user_list(game, local_slot);
        // As the logic reads it (a game without one uses the default).
        self.crc_interval = if game.crc_interval > 0 {
            game.crc_interval as u32
        } else {
            NET_CRC_INTERVAL as u32
        };
        let run_ahead = self.conn_mgr.run_ahead();
        let core = self.conn_mgr.core_mut();
        core.destroy_game_messages();
        core.zero_frames(1, (run_ahead - 1) as u32);
    }

    /// The `ThePlayerList` index of slot `slot`'s player (`"player%d"`),
    /// which `constructGameMessage` stamps on relayed commands and
    /// `processDestroyPlayerCommand` needs. Without one, relayed commands
    /// keep the index they were sent with and a destroy order is dropped,
    /// as retail drops it when the player is not found.
    pub fn set_slot_player_index(&mut self, slot: usize, player_index: Option<i32>) {
        if slot < MAX_SLOTS {
            self.slot_player_index[slot] = player_index;
        }
    }

    /// Mirrors a change to the slot's `GameSlot::lastFrameInGame` (for
    /// example a defeat recorded by `VictoryConditions`).
    pub fn set_slot_last_frame_in_game(&mut self, slot: usize, frame: u32) {
        self.conn_mgr
            .core_mut()
            .set_slot_last_frame_in_game(slot, frame);
    }

    /// What `TheDisplay->getAverageFPS()` reports; the fps history samples
    /// it once a second.
    pub fn set_display_fps(&mut self, fps: f32) {
        self.conn_mgr.set_display_fps(fps);
    }

    /// Installs a hook on received packets (for impairment tests).
    pub fn set_incoming_filter(&mut self, filter: Option<IncomingFilter>) {
        self.conn_mgr.set_incoming_filter(filter);
    }

    /// Removes and returns the hook on received packets, to wrap it.
    pub fn take_incoming_filter(&mut self) -> Option<IncomingFilter> {
        self.conn_mgr.take_incoming_filter()
    }

    fn set_clock(&mut self, logic_frame: u32, now: Duration) {
        self.logic_frame = logic_frame;
        self.now_ms = now.as_millis() as u32;
        self.now_counts = now.as_nanos() as i64;
        self.conn_mgr.set_clock(logic_frame, self.now_ms);
    }

    /// `Network::update`: sends the local commands, updates the run-ahead,
    /// services the connections, and when every player's commands for
    /// `logic_frame` are in and the frame pacing allows, makes them
    /// available through [`Network::take_frame_commands`].
    pub fn update(&mut self, logic_frame: u32, local: &mut Vec<GameMessage>, now: Duration) {
        self.set_clock(logic_frame, now);
        self.frame_data_ready = false;
        self.get_commands_from_command_list(local);
        if self.local_status == NetLocalStatus::Ingame {
            let run_ahead = self.conn_mgr.run_ahead();
            let execution_frame = self.get_execution_frame();
            self.conn_mgr.core_mut().update_run_ahead(
                run_ahead,
                self.frame_rate,
                self.did_self_slug,
                execution_frame,
            );
            self.did_self_slug = false;
        }
        self.do_liteupdate();
        if self.local_status == NetLocalStatus::Left {
            self.end_of_game_check();
        }
        if self.all_commands_ready(logic_frame) {
            self.conn_mgr.handle_all_commands_ready();
            if self.time_for_new_frame() {
                self.relay_commands_to_command_list(logic_frame);
                self.frame_data_ready = true;
                self.wait_cause = WaitCause::Ready;
            } else {
                self.wait_cause = WaitCause::Pacing;
            }
        } else {
            self.wait_cause = match self.conn_mgr.core().waiting_for() {
                Some((slot, resend)) => WaitCause::Commands { slot, resend },
                // Every frame data is in; the disconnect manager holds us.
                None => WaitCause::Disconnect,
            };
        }
    }

    /// Not in retail: why the last [`Network::update`] made no frame
    /// ready, for soak measurements.
    pub fn wait_cause(&self) -> WaitCause {
        self.wait_cause
    }

    /// Not in retail: every resend since the game started, and the
    /// transport's packet and byte totals.
    pub fn totals(&self) -> (u64, crate::transport::TransportTotals) {
        self.conn_mgr.core().totals()
    }

    /// Not in retail: frame resend requests this player served.
    pub fn frame_resends_served(&self) -> u64 {
        self.conn_mgr.core().frame_resends_served()
    }

    /// `Network::liteupdate`: services the connections only (retail calls
    /// it from the loading screen).
    pub fn liteupdate(&mut self, logic_frame: u32, now: Duration) {
        self.set_clock(logic_frame, now);
        self.do_liteupdate();
    }

    fn do_liteupdate(&mut self) {
        let in_game = self.local_status != NetLocalStatus::Pregame;
        self.conn_mgr.update(in_game);
    }

    /// `GetCommandsFromCommandList`.
    fn get_commands_from_command_list(&mut self, local: &mut Vec<GameMessage>) {
        let messages = std::mem::take(local);
        for message in messages {
            if is_transfer_command(message.message_type) {
                // A held-back leave sends only the CRCs it waits for, as
                // retail sends nothing once leaving.
                let leaving =
                    self.deferred_leave.is_some() && message.message_type != MSG_LOGIC_CRC;
                if self.local_status == NetLocalStatus::Ingame && !leaving {
                    let frame = self.get_execution_frame() as u32;
                    self.conn_mgr
                        .core_mut()
                        .send_local_game_message(&message, frame);
                    if self.record_sent {
                        self.sent_log.push((frame, message));
                    }
                }
            } else if !self.process_command(message.message_type) {
                local.push(message);
            }
        }
    }

    /// `Network::getExecutionFrame`.
    pub fn get_execution_frame(&mut self) -> i32 {
        self.conn_mgr.core_mut().get_execution_frame()
    }

    /// `Network::processCommand` for a non-network message (normally the
    /// `MSG_FRAME_TICK`). On the first message of a new logic frame it sends our
    /// command counts for every frame up to the execution frame. Returns
    /// true when the message is eaten.
    fn process_command(&mut self, message_type: i32) -> bool {
        if self.last_frame != self.logic_frame || self.local_status == NetLocalStatus::Pregame {
            if self.local_status == NetLocalStatus::Pregame {
                // Frame 0 runs before the game starts; skip its commands.
                if self.logic_frame == 1 {
                    self.local_status = NetLocalStatus::Ingame;
                    let _ = self.conn_mgr.core_mut().get_frame_command_list(0);
                } else {
                    return false;
                }
            }
            if self.local_status == NetLocalStatus::Ingame {
                let execution_frame = self.get_execution_frame();
                let mut frame = self.last_frame_completed + 1;
                while frame < execution_frame {
                    self.conn_mgr.core_mut().process_frame_tick(frame as u32);
                    self.last_frame_completed = frame;
                    frame += 1;
                }
                // A leave held back past a CRC frame: that CRC went out
                // ahead of this message, so leave now.
                if self.deferred_leave.is_some_and(|at| self.logic_frame >= at) {
                    self.deferred_leave = None;
                    self.leave_local_player();
                }
            }
            self.last_frame = self.logic_frame;
        }

        if message_type == MSG_CLEAR_GAME_DATA && self.local_status == NetLocalStatus::Ingame {
            if self.deferred_leave.is_none() {
                let execution_frame = self.get_execution_frame();
                match self.enhanced_leave_waits_for(execution_frame) {
                    Some(crc_frame) => self.deferred_leave = Some(crc_frame + 1),
                    None => self.leave_local_player(),
                }
            }
            return true;
        }
        false
    }

    /// The `MSG_CLEAR_GAME_DATA` case of `Network::processCommand`: we
    /// leave on the frame after the execution frame, and send no more
    /// commands.
    fn leave_local_player(&mut self) {
        let execution_frame = self.get_execution_frame();
        let core = self.conn_mgr.core_mut();
        core.handle_local_player_leaving((execution_frame + 1) as u32);
        // Our last commands are for the execution frame; count it and the
        // leave frame.
        core.process_frame_tick(execution_frame as u32);
        core.process_frame_tick((execution_frame + 1) as u32);
        self.last_frame_completed = execution_frame;
        self.local_status = NetLocalStatus::Leaving;
    }

    /// Not in retail: the CRC frame an Enhanced local leave must wait out,
    /// if any.
    ///
    /// Retail starts the leave at once: we stay connected up to our
    /// execution frame `E` and leave on `E + 1`, but send nothing more, so
    /// the CRCs our logic computes on its way to `E` never go out
    /// (`GetCommandsFromCommandList` sends only `INGAME`). Each other peer
    /// sends its CRC of a frame `C` on the update of `C + 1`, to execute on
    /// `max(C + 1 + runAhead, m_lastExecutionFrame)`. If the run-ahead drops
    /// on the way, that can be `E` or earlier, where we still count as
    /// connected and our CRC is missing: every survivor's
    /// `processCommandList` then sees "Not enough CRCs!" and reports a CRC
    /// mismatch nobody has. With an exit on a CRC frame's own update (the
    /// logic has not run it yet) a drop of one frame is enough. The Retail
    /// profile keeps that.
    ///
    /// Enhanced waits instead for the update after the next CRC frame `C`
    /// when the others' CRC of `C` could execute by `E` (the run-ahead is
    /// at least [`MIN_RUNAHEAD`]). Meanwhile it sends only its CRCs (and
    /// its command counts), no orders, as retail sends nothing once leaving.
    /// The CRC of `C` is then on the command list ahead of the frame tick,
    /// so it goes out (to the same frame as theirs, the run-ahead being
    /// frame-synchronised) before the leave starts. One wait is enough
    /// whenever the interval exceeds the run-ahead less [`MIN_RUNAHEAD`], as
    /// LAN's interval of 100 always does (the run-ahead is at most
    /// `MAX_FRAMES_AHEAD / 2`): the next CRC frame is then out of reach. A
    /// shorter interval keeps a smaller version of retail's window.
    fn enhanced_leave_waits_for(&self, execution_frame: i32) -> Option<u32> {
        if !self.profile.is_enhanced() {
            return None;
        }
        let interval = self.crc_interval.max(1);
        let crc_frame = self.logic_frame.div_ceil(interval) * interval;
        let earliest = i64::from(crc_frame) + 1 + i64::from(MIN_RUNAHEAD);
        (earliest <= i64::from(execution_frame)).then_some(crc_frame)
    }

    /// `Network::AllCommandsReady`.
    fn all_commands_ready(&mut self, frame: u32) -> bool {
        if matches!(
            self.local_status,
            NetLocalStatus::Pregame | NetLocalStatus::Postgame
        ) {
            return true;
        }
        self.conn_mgr.all_commands_ready(frame, false)
    }

    /// `RelayCommandsToCommandList`: the frame's game commands in list
    /// order; frame-synchronised net commands are applied here.
    fn relay_commands_to_command_list(&mut self, frame: u32) {
        if self.local_status == NetLocalStatus::Pregame {
            return;
        }
        let mut list = self.conn_mgr.core_mut().get_frame_command_list(frame);
        for node in list.take_all() {
            if let NetCommandBody::GameCommand(message) = &node.command.body {
                let mut message = message.clone();
                if let Some(Some(index)) =
                    self.slot_player_index.get(node.command.player_id as usize)
                {
                    message.player_index = *index;
                }
                self.frame_commands.push(message);
            } else {
                self.process_frame_synchronized_net_command(&node);
            }
        }
        // Retail's self-destruct of players in this list is commented out.
        self.players_to_disconnect.clear();
    }

    /// `processFrameSynchronizedNetCommand`.
    fn process_frame_synchronized_net_command(&mut self, node: &NetCommandRef) {
        let msg: &NetCommandMsg = &node.command;
        match msg.body {
            NetCommandBody::PlayerLeave { .. } => {
                let code = self.conn_mgr.core_mut().process_player_leave(msg);
                if code == PlayerLeaveCode::Local {
                    self.local_status = NetLocalStatus::Left;
                }
            }
            NetCommandBody::RunAhead {
                run_ahead,
                frame_rate,
            } => self.process_run_ahead_command(i32::from(run_ahead), i32::from(frame_rate)),
            NetCommandBody::DestroyPlayer { player_index } => {
                self.process_destroy_player_command(player_index)
            }
            _ => {}
        }
    }

    /// `processRunAheadCommand`: the new run-ahead and frame rate, and a
    /// packet send interval of half the run-ahead's duration (1..500 ms).
    fn process_run_ahead_command(&mut self, run_ahead: i32, frame_rate: i32) {
        self.conn_mgr.set_run_ahead(run_ahead);
        self.pacer
            .note_run_ahead(self.logic_frame, run_ahead.max(0) as u32);
        self.frame_rate = frame_rate;
        // Retail divides by zero on a zero frame rate.
        let mut frame_grouping = (1000 * run_ahead) / frame_rate.max(1);
        frame_grouping /= 2;
        frame_grouping = frame_grouping.clamp(1, 500);
        self.conn_mgr.core_mut().set_frame_grouping(frame_grouping);
    }

    /// `processDestroyPlayerCommand`: a `MSG_SELF_DESTRUCT(FALSE)` for the
    /// slot's player on this frame.
    fn process_destroy_player_command(&mut self, player_index: u32) {
        if player_index as usize >= MAX_SLOTS {
            return;
        }
        if let Some(index) = self.slot_player_index[player_index as usize] {
            let mut message = GameMessage::new(MSG_SELF_DESTRUCT);
            message.arguments.push(ReplayArgument::Boolean(false));
            message.player_index = index;
            self.frame_commands.push(message);
        }
    }

    /// `endOfGameCheck`: once our queues drain after leaving, clear the
    /// game.
    fn end_of_game_check(&mut self) {
        if self.conn_mgr.core().are_all_queues_empty() {
            self.conn_mgr.core_mut().disconnect_local_player();
            self.stream_messages
                .push(GameMessage::new(MSG_CLEAR_GAME_DATA));
            self.local_status = NetLocalStatus::Postgame;
        }
    }

    /// `timeForNewFrame`: holds frames to the frame rate, ten percent
    /// slower while the arrival cushion is under `NetworkRunAheadSlack`
    /// percent of the run-ahead.
    fn time_for_new_frame(&mut self) -> bool {
        let cur_time = self.now_counts;
        let mut frame_delay = PERF_COUNT_FREQ / i64::from(self.frame_rate.max(1));
        let nominal = frame_delay;

        if self.profile.is_enhanced() {
            let cushion = self.conn_mgr.core().get_minimum_cushion();
            let run_ahead = self.conn_mgr.run_ahead().max(0) as u32;
            let (delay, slugged) =
                self.pacer
                    .frame_delay(frame_delay, self.logic_frame, cushion, run_ahead);
            frame_delay = delay;
            self.did_self_slug |= slugged;
        } else {
            let cushion = self.conn_mgr.core().get_minimum_cushion() as f32;
            let run_ahead_percentage =
                self.conn_mgr.run_ahead() as f32 * (self.timing.run_ahead_slack as f32 / 100.0);
            if cushion < run_ahead_percentage {
                frame_delay += frame_delay / 10;
                self.did_self_slug = true;
            }
        }

        if cur_time >= self.next_frame_time {
            if self.next_frame_time + 2 * frame_delay < cur_time {
                self.next_frame_time = cur_time;
                self.pacing.resets += 1;
            } else {
                self.next_frame_time += frame_delay;
            }
            self.pacing.frames += 1;
            if frame_delay > nominal {
                self.pacing.slowed_frames += 1;
                self.pacing.slowed_ns += (frame_delay - nominal) as u64;
            }
            return true;
        }
        false
    }

    /// Not in retail: how the frame clock released frames so far.
    pub fn pacing(&self) -> PacingStats {
        self.pacing
    }

    /// `isFrameDataReady`: the logic may run `logic_frame`.
    pub fn is_frame_data_ready(&self) -> bool {
        self.frame_data_ready || self.local_status == NetLocalStatus::Left
    }

    /// The game commands for the frame just made ready, in the order every
    /// peer executes them. Frame-synchronised net commands have already
    /// been applied; a DESTROYPLAYER appears as `MSG_SELF_DESTRUCT`.
    pub fn take_frame_commands(&mut self) -> Vec<GameMessage> {
        std::mem::take(&mut self.frame_commands)
    }

    /// Messages retail appends to `TheMessageStream` (`MSG_CLEAR_GAME_DATA`
    /// when the game ends, and `quitGame`'s `MSG_SELF_DESTRUCT`); the
    /// caller feeds them through its message stream.
    pub fn take_stream_messages(&mut self) -> Vec<GameMessage> {
        std::mem::take(&mut self.stream_messages)
    }

    /// UI, sound and game-logic notifications ([`NetEvent`]).
    pub fn take_events(&mut self) -> Vec<NetEvent> {
        self.conn_mgr.take_events()
    }

    /// The sending and pacing profile.
    pub fn profile(&self) -> NetProfile {
        self.profile
    }

    /// Starts or stops recording the local network commands sent.
    pub fn set_record_sent(&mut self, record: bool) {
        self.record_sent = record;
        if !record {
            self.sent_log.clear();
        }
    }

    /// The local network commands sent since the last call, each with the
    /// execution frame it went out for.
    pub fn take_sent_log(&mut self) -> Vec<(u32, GameMessage)> {
        std::mem::take(&mut self.sent_log)
    }

    /// Rejoin, survivor side ([`crate::rejoin`]): `slot`'s process died and
    /// a new one wants back in. `next_frame` is the logic frame we run
    /// next, which must not have been made ready yet. Everything the dead
    /// process sent for `next_frame` onwards is forgotten, so we cannot
    /// pass that frame until the rejoiner supplies it; the rejoiner
    /// re-simulates every frame before it. `None` unless we are in game
    /// and `slot` is a connected remote player, and not yet while
    /// [`Network::rejoin_pending`] (ask again on a later update).
    pub fn begin_rejoin(&mut self, slot: u32, next_frame: u32) -> Option<RejoinPoint> {
        if !self.can_begin_rejoin(slot) || self.rejoin_pending(slot, next_frame) {
            return None;
        }
        self.conn_mgr.core_mut().begin_rejoin(slot, next_frame);
        self.rejoin = Some((slot, next_frame));
        Some(RejoinPoint {
            frame: next_frame,
            run_ahead: self.run_ahead(),
            frame_rate: self.frame_rate(),
        })
    }

    /// Rejoin, survivor side: whether [`Network::begin_rejoin`] can serve
    /// `slot` at all (in game, `slot` a connected remote player, no rejoin
    /// in progress).
    pub fn can_begin_rejoin(&self, slot: u32) -> bool {
        self.local_status == NetLocalStatus::Ingame
            && slot != self.local_player_id()
            && self.conn_mgr.core().is_player_connected(slot)
            && self.rejoin.is_none()
    }

    /// Rejoin, survivor side: `next_frame` cannot be the rejoin point yet
    /// ([`crate::connection_manager::ConnectionManager::rejoin_point_settled`]):
    /// we route the dead process's commands and still hold its count for
    /// that frame, so the others may run it with what it sent; or the
    /// other survivors have not agreed `next_frame` as the point yet
    /// ([`crate::rejoin_cut`]: the first call holds the game and asks them,
    /// so call this on every update while the request waits).
    pub fn rejoin_pending(&mut self, slot: u32, next_frame: u32) -> bool {
        if !self.conn_mgr.rejoin_point_settled(slot, next_frame) {
            return true;
        }
        !self
            .conn_mgr
            .core_mut()
            .rejoin_cut_settled(slot, next_frame)
    }

    /// Rejoin, survivor side: gives up a request that never reached its
    /// point ([`Network::rejoin_pending`]), so the other survivors play on.
    pub fn cancel_rejoin_request(&mut self) {
        if self.rejoin.is_none() {
            self.conn_mgr.core_mut().cancel_rejoin_cut();
        }
    }

    /// Rejoin, survivor side: the rejoiner has caught up and listens; send
    /// it what it missed from the rejoin frame on.
    pub fn finish_rejoin(&mut self) {
        let Some((slot, from)) = self.rejoin.take() else {
            return;
        };
        let local_counted = self.last_frame_completed.max(0) as u32;
        let upto = self.get_execution_frame() as u32;
        self.conn_mgr
            .core_mut()
            .finish_rejoin(slot, from, local_counted, upto.max(local_counted));
    }

    /// Rejoin, survivor side: gives up a rejoin that never completed.
    pub fn cancel_rejoin(&mut self) {
        if let Some((slot, from)) = self.rejoin.take() {
            let local_counted = self.last_frame_completed.max(0) as u32;
            self.conn_mgr
                .core_mut()
                .finish_rejoin(slot, from, local_counted, local_counted);
        }
    }

    /// Rejoin, rejoiner side: after `parse_user_list` and re-simulating
    /// every frame before `point.frame`, enter lockstep at that frame with
    /// the survivor's run-ahead and frame rate. Our command counts for the
    /// frames up to the execution frame go out on the next update, as they
    /// would have from the live game; [`Network::send_at_frame`] adds the
    /// commands the dead process had sent for those frames first.
    pub fn resume_at(&mut self, point: RejoinPoint) {
        self.conn_mgr.core_mut().reinit_frame_data();
        self.conn_mgr.core_mut().set_rejoined_from(point.frame);
        self.process_run_ahead_command(point.run_ahead as i32, point.frame_rate as i32);
        self.conn_mgr
            .set_last_execution_frame(point.frame as i32 + point.run_ahead as i32 - 1);
        self.last_frame_completed = point.frame as i32 - 1;
        self.last_frame = u32::MAX;
        self.logic_frame = point.frame;
        self.conn_mgr.set_clock(point.frame, self.now_ms);
        self.local_status = NetLocalStatus::Ingame;
        self.next_frame_time = 0;
        // Enhanced: a rejoined router tells the others it routes again, so
        // they resend what died with the old process.
        self.conn_mgr.core_mut().announce_rejoined_router();
    }

    /// Rejoin, rejoiner side: sends a local network command for a given
    /// execution frame (the logic CRC the dead process had sent for a frame
    /// nobody has executed yet).
    pub fn send_at_frame(&mut self, message: &GameMessage, frame: u32) {
        self.conn_mgr
            .core_mut()
            .send_local_game_message(message, frame);
    }

    /// Desync recovery ([`crate::recovery`]): queues a recovery packet to
    /// `slot` on the game socket; it goes out with the next update.
    pub fn send_side_packet(&mut self, slot: u32, data: &[u8]) -> bool {
        self.conn_mgr.core_mut().queue_side_packet(slot, data)
    }

    /// Desync recovery: the recovery packets received, with their senders'
    /// slots.
    pub fn take_side_packets(&mut self) -> Vec<(u32, Vec<u8>)> {
        self.conn_mgr.core_mut().take_side_packets()
    }

    /// The latest execution frame handed out to a local command
    /// (`m_lastExecutionFrame`), without advancing it.
    pub fn last_execution_frame(&self) -> u32 {
        self.conn_mgr.core().last_execution_frame().max(0) as u32
    }

    /// `getPacketRouterSlot`.
    pub fn packet_router_slot(&self) -> u32 {
        self.conn_mgr.core().packet_router_slot()
    }

    /// Not in retail: forgets a CRC mismatch once desync recovery has made
    /// the peers agree again, so CRCs are compared once more.
    pub fn clear_saw_crc_mismatch(&mut self) {
        self.saw_crc_mismatch = false;
    }

    /// `getRunAhead`.
    pub fn run_ahead(&self) -> u32 {
        self.conn_mgr.run_ahead() as u32
    }

    /// `getFrameRate`.
    pub fn frame_rate(&self) -> u32 {
        self.frame_rate as u32
    }

    /// `getPacketArrivalCushion`.
    pub fn packet_arrival_cushion(&mut self) -> u32 {
        self.conn_mgr.core_mut().get_packet_arrival_cushion()
    }

    /// `getLocalPlayerID`.
    pub fn local_player_id(&self) -> u32 {
        self.conn_mgr.core().local_player_id()
    }

    /// The local `NetLocalStatus`.
    pub fn local_status(&self) -> NetLocalStatus {
        self.local_status
    }

    /// `getPlayerName`: empty for ourselves once we are leaving.
    pub fn player_name(&self, player_num: u32) -> Vec<u16> {
        if player_num == self.local_player_id() && self.local_status != NetLocalStatus::Ingame {
            return Vec::new();
        }
        self.conn_mgr.core().get_player_name(player_num)
    }

    /// `getNumPlayers`.
    pub fn num_players(&self) -> i32 {
        self.conn_mgr.core().get_num_players()
    }

    /// Not in retail ([`NetProfile::Enhanced`] only): the slots whose
    /// missing CRC on logic frame `frame` is no mismatch, for the logic's
    /// check (`NetworkCrc::slot_crc_excused`). Those are players quitting
    /// from the disconnect screen whose last counted frame (named in their
    /// `DisconnectPlayer`) is at or before `frame`: they still count as
    /// connected through it, but never sent the CRC of a frame their logic
    /// had not run, and after a run-ahead drop the others' CRC of it
    /// executes on that last frame ([`Network::quit_game`]). Every other
    /// missing CRC stays a mismatch. Retail: none.
    pub fn crc_excused_slots(&self, frame: u32) -> [bool; MAX_SLOTS] {
        let mut excused = [false; MAX_SLOTS];
        if self.profile.is_enhanced() {
            let core = self.conn_mgr.core();
            for (slot, excused) in excused.iter_mut().enumerate() {
                *excused = core
                    .deferred_leave_frame(slot as u32)
                    .is_some_and(|last| last <= frame);
            }
        }
        excused
    }

    /// `isPlayerConnected`.
    pub fn is_player_connected(&self, player_id: u32) -> bool {
        if player_id == self.local_player_id() {
            return matches!(
                self.local_status,
                NetLocalStatus::Ingame | NetLocalStatus::Leaving
            );
        }
        self.conn_mgr.core().is_player_connected(player_id)
    }

    /// `isPacketRouter`.
    pub fn is_packet_router(&self) -> bool {
        self.conn_mgr.core().is_packet_router()
    }

    /// `getAverageFPS`.
    pub fn average_fps(&self) -> i32 {
        self.conn_mgr.core().get_average_fps()
    }

    /// `getSlotAverageFPS`.
    pub fn slot_average_fps(&self, slot: i32) -> i32 {
        self.conn_mgr.core().get_slot_average_fps(slot)
    }

    /// `sawCRCMismatch`.
    pub fn saw_crc_mismatch(&self) -> bool {
        self.saw_crc_mismatch
    }

    /// `setSawCRCMismatch`. Retail also opens the mismatch window, starts
    /// the end-game timer and logs the mismatch to the replay; that is the
    /// caller's job.
    pub fn set_saw_crc_mismatch(&mut self) {
        self.saw_crc_mismatch = true;
    }

    /// `quitGame`: leave right now (from the disconnect screen).
    ///
    /// Port deviation under [`NetProfile::Enhanced`]: retail's survivors
    /// drop us as soon as our `DisconnectPlayer` arrives, so one that is
    /// behind skips commands of ours that the others ahead have already
    /// executed, and they desync. Enhanced first sends our command counts
    /// for every frame we have commands for (up to the execution frame,
    /// as `MSG_CLEAR_GAME_DATA`'s leave does) and names the last of them in
    /// the `DisconnectPlayer`; every survivor then executes our commands
    /// up to that frame and drops us after it
    /// (`ConnectionManager::quit_game_after`). Packets are unchanged in
    /// format; a retail survivor ignores the frame.
    pub fn quit_game(&mut self) {
        let in_game = matches!(
            self.local_status,
            NetLocalStatus::Ingame | NetLocalStatus::Leaving
        );
        if self.profile.is_enhanced() && in_game {
            if self.local_status == NetLocalStatus::Ingame {
                let execution_frame = self.get_execution_frame();
                let core = self.conn_mgr.core_mut();
                let mut frame = self.last_frame_completed + 1;
                while frame <= execution_frame {
                    core.process_frame_tick(frame as u32);
                    frame += 1;
                }
                self.last_frame_completed = execution_frame;
            }
            let last_frame = self.conn_mgr.core().last_frame_ticked();
            self.conn_mgr.quit_game_after(last_frame);
        } else {
            self.conn_mgr.quit_game();
        }
        let mut destruct = GameMessage::new(MSG_SELF_DESTRUCT);
        destruct.arguments.push(ReplayArgument::Boolean(true));
        self.stream_messages.push(destruct);
        self.stream_messages
            .push(GameMessage::new(MSG_CLEAR_GAME_DATA));
        self.local_status = NetLocalStatus::Postgame;
    }

    /// `selfDestructPlayer` (its effect is commented out in retail).
    pub fn self_destruct_player(&mut self, index: i32) {
        self.players_to_disconnect.push(index);
    }

    /// `voteForPlayerDisconnect`, by disconnect menu position.
    pub fn vote_for_player_disconnect(&mut self, slot: i32) {
        self.conn_mgr.vote_for_player_disconnect(slot);
    }

    /// `sendChat`.
    pub fn send_chat(&mut self, text: Vec<u16>, player_mask: i32) {
        let execution_frame = self.get_execution_frame() as u32;
        self.conn_mgr
            .core_mut()
            .send_chat(text, player_mask, execution_frame);
    }

    /// `sendDisconnectChat`.
    pub fn send_disconnect_chat(&mut self, text: Vec<u16>) {
        self.conn_mgr.core_mut().send_disconnect_chat(text);
    }

    /// `sendFileAnnounce`.
    pub fn send_file_announce(&mut self, portable_filename: Vec<u8>, player_mask: u8) -> u16 {
        self.conn_mgr
            .core_mut()
            .send_file_announce(portable_filename, player_mask)
    }

    /// `sendFile`.
    pub fn send_file(
        &mut self,
        portable_filename: Vec<u8>,
        data: Vec<u8>,
        player_mask: u8,
        command_id: u16,
    ) {
        self.conn_mgr
            .core_mut()
            .send_file(portable_filename, data, player_mask, command_id);
    }

    /// `getFileTransferProgress`.
    pub fn file_transfer_progress(&self, player_id: u32, portable_filename: &[u8]) -> i32 {
        self.conn_mgr
            .core()
            .get_file_transfer_progress(player_id, portable_filename)
    }

    /// `areAllQueuesEmpty`.
    pub fn are_all_queues_empty(&self) -> bool {
        self.conn_mgr.core().are_all_queues_empty()
    }

    /// `updateLoadProgress`.
    pub fn update_load_progress(&mut self, percent: u8) {
        self.conn_mgr.core_mut().update_load_progress(percent);
    }

    /// `loadProgressComplete`.
    pub fn load_progress_complete(&mut self) {
        self.conn_mgr.core_mut().load_progress_complete();
    }

    /// `sendTimeOutGameStart`.
    pub fn send_time_out_game_start(&mut self) {
        self.conn_mgr.core_mut().send_time_out_game_start();
    }

    /// `notifyOthersOfCurrentFrame`.
    pub fn notify_others_of_current_frame(&mut self) {
        let frame = self.logic_frame;
        self.conn_mgr.notify_others_of_current_frame(frame);
    }

    /// `notifyOthersOfNewFrame`.
    pub fn notify_others_of_new_frame(&mut self, frame: u32) {
        self.conn_mgr.notify_others_of_new_frame(frame);
    }

    /// `getPingFrame`.
    pub fn ping_frame(&self) -> u32 {
        self.conn_mgr.disconnect_manager().ping_frame()
    }

    /// `getPingsSent`.
    pub fn pings_sent(&self) -> i32 {
        self.conn_mgr.disconnect_manager().pings_sent()
    }

    /// `getPingsRecieved`.
    pub fn pings_received(&self) -> i32 {
        self.conn_mgr.disconnect_manager().pings_received()
    }

    fn transport_stat(&self, stat: fn(&Transport) -> f32) -> f32 {
        self.conn_mgr.transport().map(stat).unwrap_or(0.0)
    }

    /// `getIncomingBytesPerSecond`.
    pub fn incoming_bytes_per_second(&self) -> f32 {
        self.transport_stat(Transport::incoming_bytes_per_second)
    }

    /// `getIncomingPacketsPerSecond`.
    pub fn incoming_packets_per_second(&self) -> f32 {
        self.transport_stat(Transport::incoming_packets_per_second)
    }

    /// `getOutgoingBytesPerSecond`.
    pub fn outgoing_bytes_per_second(&self) -> f32 {
        self.transport_stat(Transport::outgoing_bytes_per_second)
    }

    /// `getOutgoingPacketsPerSecond`.
    pub fn outgoing_packets_per_second(&self) -> f32 {
        self.transport_stat(Transport::outgoing_packets_per_second)
    }

    /// `getUnknownBytesPerSecond`.
    pub fn unknown_bytes_per_second(&self) -> f32 {
        self.transport_stat(Transport::unknown_bytes_per_second)
    }

    /// `getUnknownPacketsPerSecond`.
    pub fn unknown_packets_per_second(&self) -> f32 {
        self.transport_stat(Transport::unknown_packets_per_second)
    }

    /// The connection manager, for inspection.
    pub fn connection_manager(&self) -> &ConnectionManager {
        &self.conn_mgr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A peer of a two-player game (slot 1, a client) in game, about to
    /// run logic frame 900 (a CRC frame) at a run-ahead of 44, recording
    /// what it sends.
    fn in_game_before_crc_frame(profile: NetProfile) -> Network {
        use iron_dunes_formats::game_info::SlotState;
        let mut info = GameInfo::default();
        for slot in 0..2 {
            let s = &mut info.slots[slot];
            s.state = SlotState::Player;
            s.name = format!("Player{slot}").encode_utf16().collect();
            s.ip = 0x7f00_0001;
            s.port = 9000 + slot as u16;
        }
        let mut net = Network::with_profile(NetworkTiming::RETAIL, profile);
        net.parse_user_list(&info, 1);
        net.set_record_sent(true);
        net.local_status = NetLocalStatus::Ingame;
        net.conn_mgr.set_run_ahead(44);
        net.conn_mgr.set_last_execution_frame(943);
        net.last_frame_completed = 943;
        net.last_frame = 899;
        net
    }

    /// The local player exits on frame 900's update, before the logic has
    /// run it; the logic's CRC of 900 is on the next update's list, after
    /// the run-ahead dropped to 43 on frame 901. The others' CRCs of 900
    /// execute on `max(901 + 43, 944) = 944`.
    fn exit_on_a_crc_frame(net: &mut Network) -> Vec<(u32, GameMessage)> {
        net.set_clock(900, Duration::from_secs(10));
        let mut local = vec![
            GameMessage::new(MSG_FRAME_TICK),
            GameMessage::new(MSG_CLEAR_GAME_DATA),
        ];
        net.get_commands_from_command_list(&mut local);
        // The exit is eaten; the tick stays for the logic.
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].message_type, MSG_FRAME_TICK);
        net.conn_mgr.set_run_ahead(43);
        net.set_clock(901, Duration::from_millis(10_033));
        let mut crc = GameMessage::new(MSG_LOGIC_CRC);
        crc.arguments.push(ReplayArgument::Integer(0x1234));
        crc.arguments.push(ReplayArgument::Boolean(false));
        // An order issued after the exit (a network-range message).
        let order = GameMessage::new(1001);
        let mut local = vec![crc, GameMessage::new(MSG_FRAME_TICK), order];
        net.get_commands_from_command_list(&mut local);
        net.take_sent_log()
    }

    #[test]
    fn an_enhanced_exit_on_a_crc_frame_sends_that_crc_first() {
        let mut net = in_game_before_crc_frame(NetProfile::Enhanced);
        let sent = exit_on_a_crc_frame(&mut net);
        // The CRC of 900 went out for frame 944, where the others' CRCs
        // execute and we still count as connected; then we left on 945.
        // Nothing else: the order after the exit stays unsent.
        let sent: Vec<(u32, i32)> = sent
            .iter()
            .map(|(frame, m)| (*frame, m.message_type))
            .collect();
        assert_eq!(sent, [(944, MSG_LOGIC_CRC)]);
        assert_eq!(net.local_status(), NetLocalStatus::Leaving);
        assert_eq!(net.last_frame_completed, 944);
        assert_eq!(net.deferred_leave, None);
    }

    #[test]
    fn an_enhanced_exit_with_no_crc_frame_in_reach_leaves_at_once() {
        let mut net = in_game_before_crc_frame(NetProfile::Enhanced);
        // Frame 950: the next CRC frame, 1000, is past any execution
        // frame of this update (994).
        net.last_frame = 949;
        net.conn_mgr.set_last_execution_frame(993);
        net.last_frame_completed = 993;
        net.set_clock(950, Duration::from_secs(10));
        let mut local = vec![
            GameMessage::new(MSG_FRAME_TICK),
            GameMessage::new(MSG_CLEAR_GAME_DATA),
        ];
        net.get_commands_from_command_list(&mut local);
        assert_eq!(net.local_status(), NetLocalStatus::Leaving);
        assert_eq!(net.last_frame_completed, 994);
    }

    /// Retail starts the leave at once and never sends the CRC of 900, so
    /// the others find it missing on 944 ("Not enough CRCs!"): retail's
    /// own false mismatch, which the Retail profile keeps.
    #[test]
    fn a_retail_exit_on_a_crc_frame_never_sends_that_crc() {
        let mut net = in_game_before_crc_frame(NetProfile::Retail);
        let sent = exit_on_a_crc_frame(&mut net);
        assert!(sent.is_empty());
        assert_eq!(net.local_status(), NetLocalStatus::Leaving);
        assert_eq!(net.last_frame_completed, 944);
    }

    /// An Enhanced quit from the disconnect screen while held on CRC frame
    /// 900 (its update ran, its logic did not): the quitter counts as
    /// connected through its execution frame 944, the last it names, and
    /// never sends the CRC of 900. A peer that plays on sends its CRC of
    /// 900 on 901's update; after a run-ahead drop to 43 that executes on
    /// `max(901 + 43, 944) = 944` too. So frame 944 has a connected
    /// player's CRC missing, which retail's "Not enough CRCs!" takes for a
    /// mismatch; under Enhanced the survivors excuse the quitter's on 944
    /// ([`Network::crc_excused_slots`]). The quit cannot be held until
    /// that CRC is out, as a graceful exit's leave is: the disconnect
    /// screen's quit comes while the game waits on the frame, so its logic
    /// may never run it.
    #[test]
    fn an_enhanced_quit_held_on_a_crc_frame_counts_past_its_last_crc() {
        let update = |net: &mut Network, frame: u32, mut local: Vec<GameMessage>| {
            net.set_clock(
                frame,
                Duration::from_millis(10_000 + 33 * u64::from(frame - 900)),
            );
            local.push(GameMessage::new(MSG_FRAME_TICK));
            net.get_commands_from_command_list(&mut local);
        };
        let mut quitter = in_game_before_crc_frame(NetProfile::Enhanced);
        update(&mut quitter, 900, Vec::new());
        quitter.quit_game();
        assert!(quitter.take_sent_log().is_empty());
        assert_eq!(quitter.conn_mgr.core().last_frame_ticked(), 944);

        let mut peer = in_game_before_crc_frame(NetProfile::Enhanced);
        update(&mut peer, 900, Vec::new());
        peer.conn_mgr.set_run_ahead(43);
        let mut crc = GameMessage::new(MSG_LOGIC_CRC);
        crc.arguments.push(ReplayArgument::Integer(0x1234));
        crc.arguments.push(ReplayArgument::Boolean(false));
        update(&mut peer, 901, vec![crc]);
        let sent: Vec<(u32, i32)> = peer
            .take_sent_log()
            .iter()
            .map(|(frame, m)| (*frame, m.message_type))
            .collect();
        assert_eq!(sent, [(944, MSG_LOGIC_CRC)]);
    }

    /// A survivor whose quitter (slot 0) named 944 as its last frame
    /// excuses its missing CRC on 944 (and on, while still pending), not
    /// before; nobody else's. Retail never excuses one.
    #[test]
    fn a_quitters_missing_crc_is_excused_from_its_last_frame() {
        for profile in [NetProfile::Enhanced, NetProfile::Retail] {
            let mut survivor = in_game_before_crc_frame(profile);
            survivor.conn_mgr.core_mut().defer_leave(0, 944);
            assert!(!survivor.crc_excused_slots(943)[0]);
            let excused = survivor.crc_excused_slots(944);
            assert_eq!(excused[0], profile.is_enhanced(), "{profile:?}");
            assert!(excused[1..].iter().all(|&e| !e));
        }
        // No quit pending: nothing is excused.
        let survivor = in_game_before_crc_frame(NetProfile::Enhanced);
        assert!(survivor.crc_excused_slots(944).iter().all(|&e| !e));
    }

    #[test]
    fn an_enhanced_game_starts_at_its_own_run_ahead() {
        let retail = Network::with_profile(NetworkTiming::RETAIL, NetProfile::Retail);
        assert_eq!(retail.run_ahead(), 30);
        let mut enhanced = Network::with_profile(NetworkTiming::RETAIL, NetProfile::Enhanced);
        assert_eq!(enhanced.run_ahead(), ENHANCED_START_RUN_AHEAD as u32);
        enhanced.reset();
        assert_eq!(enhanced.run_ahead(), ENHANCED_START_RUN_AHEAD as u32);
    }

    #[test]
    fn network_range_is_exclusive() {
        assert!(!is_transfer_command(1000));
        assert!(is_transfer_command(1001));
        assert!(is_transfer_command(MSG_LOGIC_CRC));
        assert!(!is_transfer_command(1999));
        assert!(!is_transfer_command(MSG_CLEAR_GAME_DATA));
    }

    #[test]
    fn starts_at_run_ahead_thirty() {
        let network = Network::new();
        assert_eq!(network.run_ahead(), 30);
        assert_eq!(network.frame_rate(), 30);
        assert_eq!(network.local_status(), NetLocalStatus::Pregame);
    }

    #[test]
    fn frame_pacing_follows_the_frame_rate() {
        let mut network = Network::new();
        network.set_clock(0, Duration::from_millis(1000));
        // No cushion yet (u32::MAX), so no slug. The first frame resets
        // the schedule to now, which lets one more frame through at once.
        assert!(network.time_for_new_frame());
        assert_eq!(network.next_frame_time, 1_000_000_000);
        assert!(network.time_for_new_frame());
        assert!(!network.time_for_new_frame());
        network.set_clock(0, Duration::from_nanos(1_000_000_000 + 33_333_332));
        assert!(!network.time_for_new_frame());
        network.set_clock(0, Duration::from_nanos(1_000_000_000 + 33_333_333));
        assert!(network.time_for_new_frame());
        assert!(!network.did_self_slug);
        // Far behind: the schedule restarts from now instead of bursting.
        network.set_clock(0, Duration::from_millis(5000));
        assert!(network.time_for_new_frame());
        assert_eq!(network.next_frame_time, 5_000_000_000);
    }
}
