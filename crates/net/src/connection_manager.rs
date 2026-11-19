//! A port of `ConnectionManager.cpp` and `DisconnectManager.cpp`: the
//! per-peer lockstep engine. It turns local game messages into net
//! commands for an execution frame, routes every command through the
//! packet router (slot 0 unless it leaves), acks and relays what arrives,
//! counts each player's commands per frame, and says when a frame has
//! every player's commands.
//!
//! Port addition, the Enhanced mesh ([`crate::profile::CAP_MESH`]): a
//! synchronised command goes straight to every peer instead, and through
//! the router only when a direct copy stays unacked (a hedge) or that
//! peer's direct path has been failing. Frame completion counts each
//! sender's commands against its own `FrameInfo` and drops a second copy by
//! `(player, id)`, so the path a command took never reaches lockstep.
//!
//! What retail reads from globals is explicit state here:
//! - `TheGameLogic->getFrame()` and `timeGetTime()` are the
//!   [`ConnectionManager::set_clock`] values the facade sets before each
//!   call;
//! - `TheDisplay->getAverageFPS()` is [`ConnectionManager::set_display_fps`];
//! - `TheGlobalData`'s network values are a [`NetworkTiming`];
//! - `GenerateNextCommandID`'s static counter is one
//!   [`CommandIdGenerator`] per peer;
//! - deviation: the function-local statics of `updateRunAhead`
//!   (`lasttimesent`) and `doKeepAlive` (`nextIndex`, `startTime`) are
//!   per-instance fields, reset with each new connection manager (each
//!   `Network::init`, so each game). Retail keeps them for the life of the
//!   process, so a second game in one session starts with the previous
//!   game's timers; here several peers can live in one process and every
//!   game starts as retail's first game does;
//! - `GameSlot::lastFrameInGame` is mirrored from the game info at
//!   `parseUserList` and kept live through
//!   [`ConnectionCore::set_slot_last_frame_in_game`];
//! - the network's `m_runAhead` and `m_lastExecutionFrame` live here,
//!   because the disconnect manager's `sendPlayerDestruct` asks
//!   `TheNetwork->getExecutionFrame()`;
//! - everything retail shows in the UI, plays as sound, writes to disk or
//!   hands to `TheGameLogic` outside the frame's command list is a
//!   [`NetEvent`] for the caller to drain with
//!   [`ConnectionManager::take_events`].
//!
//! The disconnect manager is ported in full except for the GameSpy ping
//! servers (`ThePinger`), which only feed disconnect blame statistics; the
//! disconnect menu's calls become [`NetEvent`]s. Its state is a separate
//! [`DisconnectManager`] so that phase 2 (lag tolerance, reconnect, desync
//! recovery) can build on it.

use std::collections::BTreeMap;

use iron_dunes_formats::game_info::GameInfo;

use crate::command::{
    command_requires_ack, command_requires_direct_send, CommandIdGenerator, GameMessage,
    NetCommandBody, NetCommandMsg, NetCommandType, PlayerLeaveCode, SharedCommand, MAX_SLOTS,
};
use crate::command_list::{NetCommandList, NetCommandRef, NetCommandWrapperList};
use crate::connection::{Connection, User};
use crate::frame_data::{
    FrameDataManager, FrameDataReturnType, FRAMES_TO_KEEP, MAX_FRAMES_AHEAD, MIN_RUNAHEAD,
};
use crate::frame_metrics::{FrameMetrics, NetMillis, NetworkTiming};
use crate::packet::NetPacket;
use crate::profile::{
    enhanced_run_ahead, NetProfile, RunAheadHold, ENHANCED_DISCONNECT_NOTIFY_PERCENT,
    ENHANCED_DISCONNECT_TIME_PERCENT, ENHANCED_MIN_RUN_AHEAD, ENHANCED_RUN_AHEAD_ROUNDS,
};
use crate::rejoin_cut::{CutGate, CutPacket, CutServe, CUT_RESEND_MS, GATE_LIMIT_MS};
use crate::transport::{Transport, TransportMessage};

/// A slot value retail stores as `UnsignedInt` -1 ("no slot").
pub const NO_SLOT: u32 = u32::MAX;

/// Port addition: how long a rejoined packet router keeps announcing
/// itself ([`ConnectionCore::announce_rejoined_router`]), in ms.
pub const ROUTER_ANNOUNCE_MS: NetMillis = 2000;
/// Port addition (the Enhanced mesh): the longest wait, in milliseconds,
/// before a direct copy still unacked is hedged through the router again.
pub const MESH_HEDGE_RETRY_MS: i32 = 1000;
/// Port addition (the Enhanced mesh): the shortest a peer's direct path
/// goes without an ack before it counts as dead and new commands to it go
/// through the router ([`ConnectionCore::mesh_dead_after`]).
pub const MESH_DEAD_MIN_MS: i32 = 500;
/// Port addition (the Enhanced mesh): frames of run-ahead added while the
/// mesh is on.
pub const MESH_RUN_AHEAD_MARGIN: i32 = 1;
/// Port addition (the Enhanced mesh): milliseconds between direct probes
/// to a peer whose commands go through the router.
pub const MESH_PROBE_MS: i32 = 1000;

/// Port addition: the interval between those announcements, in ms.
pub const ROUTER_ANNOUNCE_INTERVAL_MS: NetMillis = 250;

/// `1 << slot` as an x86 `shl` computes it (the count is masked to five
/// bits), truncated to the `UnsignedByte` relay mask.
fn bit(slot: u32) -> u8 {
    1u32.wrapping_shl(slot) as u8
}

/// Something retail shows, logs, plays or hands to another subsystem.
#[derive(Debug, Clone, PartialEq)]
pub enum NetEvent {
    /// `processChat`: a chat line. Retail shows it when `player_mask`
    /// contains the local slot and observer/mute rules allow.
    Chat {
        from_slot: u32,
        name: Vec<u16>,
        text: Vec<u16>,
        player_mask: i32,
    },
    /// `processDisconnectChat`: a line for the disconnect screen.
    DisconnectChat {
        from_slot: u32,
        name: Vec<u16>,
        text: Vec<u16>,
    },
    /// `disconnectPlayer`: "Network:PlayerLeftGame" and its sound.
    PlayerLeftGame { slot: u32, name: Vec<u16> },
    /// `GameSlot::setLastFrameInGame`.
    SlotLastFrameInGame { slot: u32, frame: u32 },
    /// `GameSlot::markAsDisconnected` (and `TheRecorder->logPlayerDisconnect`).
    SlotDisconnected { slot: u32 },
    /// `TheGameLogic->processProgress`.
    LoadProgress { slot: u32, percentage: u8 },
    /// `TheGameLogic->processProgressComplete`.
    LoadComplete { slot: u32 },
    /// `TheGameLogic->timeOutGameStart`.
    TimeOutGameStart,
    /// `processFile`: retail writes the data to the real path of
    /// `portable_filename`.
    FileReceived {
        from_slot: u32,
        portable_filename: Vec<u8>,
        data: Vec<u8>,
    },
    /// `TheDisconnectMenu->showScreen`.
    DisconnectScreenOn,
    /// `TheDisconnectMenu->hideScreen`.
    DisconnectScreenOff,
    /// `TheDisconnectMenu->setPlayerName` (menu position, not slot).
    DisconnectPlayerName { position: i32, name: Vec<u16> },
    /// `TheDisconnectMenu->setPlayerTimeoutTime`, milliseconds left.
    DisconnectPlayerTimeout { position: i32, time_left: i32 },
    /// `TheDisconnectMenu->updateVotes`.
    DisconnectVotes { position: i32, votes: i32 },
    /// `TheDisconnectMenu->removePlayer`.
    DisconnectPlayerRemoved {
        position: i32,
        slot: u32,
        name: Vec<u16>,
    },
    /// Not in retail ([`crate::rejoin`]): `slot`'s new process asked to
    /// rejoin and is re-simulating up to `frame`; the game stays frozen on
    /// `frame` (the disconnect screen can say "reconnecting").
    RejoinStarted { slot: u32, frame: u32 },
    /// Not in retail: `slot` caught up and is back in lockstep.
    PlayerRejoined { slot: u32 },
    /// Not in retail: `slot`'s rejoin broke off; it times out as retail's
    /// would unless it tries again.
    RejoinFailed { slot: u32 },
    /// Not in retail: we rejoined a running game and are in lockstep from
    /// `frame` on.
    RejoinedGame { frame: u32 },
}

/// A hook on the packets [`Transport::take_incoming`] returns, before
/// `doRelay` parses them. Tests use it to drop, delay and reorder packets.
pub type IncomingFilter = Box<dyn FnMut(Vec<TransportMessage>) -> Vec<TransportMessage> + Send>;

/// The `ConnectionManager` fields and every method that does not need the
/// disconnect manager.
pub struct ConnectionCore {
    connections: [Option<Connection>; MAX_SLOTS],
    transport: Option<Transport>,
    local_slot: u32,
    packet_router_slot: u32,
    packet_router_fallback: [u32; MAX_SLOTS],
    local_addr: u32,
    local_port: u16,
    local_user: User,
    frame_data: [Option<FrameDataManager>; MAX_SLOTS],
    pending_commands: NetCommandList,
    relayed_commands: NetCommandList,
    /// Port addition (Enhanced, [`crate::profile::CAP_MESH`]): synchronised
    /// commands go straight to every peer, and through the router only as
    /// a hedge ([`ConnectionCore::hedge_direct_commands`]).
    mesh: bool,
    /// The mesh: peers whose direct path looks dead (a copy unacked, and
    /// no direct ack at all, for [`ConnectionCore::mesh_dead_after`]); new
    /// commands reach them through the router at once, with a direct probe
    /// each [`MESH_PROBE_MS`], until a direct ack comes back.
    mesh_routed: u8,
    /// The mesh: when each peer last acked one of our copies directly.
    mesh_direct_ack_at: [i32; MAX_SLOTS],
    /// The slot the command being processed arrived from, when known (an
    /// ack the router passes on names the player who acked, not the hop).
    ack_hop: Option<u32>,
    /// Not in retail: frame resend requests served, for soak measurements.
    frame_resends_served: u64,
    /// The mesh: when each routed peer was last sent a direct probe.
    mesh_probe_at: [i32; MAX_SLOTS],
    /// The mesh: frames (by `frame % MAX_FRAMES_AHEAD`) whose frame info
    /// went through the router when it was sent, which alone time the
    /// router's path at stage 2 (a later hedge's figure would count the
    /// wait before it).
    mesh_routed_frames: Vec<u32>,
    frame_metrics: FrameMetrics,
    net_command_wrapper_list: NetCommandWrapperList,
    latency_averages: [f32; MAX_SLOTS],
    fps_averages: [i32; MAX_SLOTS],
    smallest_packet_arrival_cushion: u32,
    file_command_map: BTreeMap<u16, Vec<u8>>,
    file_recipient_mask_map: BTreeMap<u16, u8>,
    file_progress_map: [BTreeMap<u16, i32>; MAX_SLOTS],
    /// `GameSlot::lastFrameInGame` for each slot, from the game info.
    last_frame_in_game: [u32; MAX_SLOTS],

    ids: CommandIdGenerator,
    timing: NetworkTiming,
    logic_frame: u32,
    now: NetMillis,
    display_fps: f32,
    /// `Network::m_runAhead`.
    run_ahead: i32,
    /// `Network::m_lastExecutionFrame`.
    last_execution_frame: i32,
    /// `updateRunAhead`'s `static time_t lasttimesent`.
    run_ahead_last_time_sent: i32,
    /// Enhanced: the run-ahead this router last sent.
    enhanced_run_ahead_sent: Option<i32>,
    /// Enhanced: the hysteresis on its changes.
    enhanced_hold: RunAheadHold,
    /// Enhanced: the logic frame of the last run-ahead round.
    enhanced_round_frame: Option<u32>,
    /// Enhanced: the router's last `RunAhead` decision (run-ahead, frame
    /// rate, slowest player).
    enhanced_last_decision: Option<(i32, i32, i32)>,
    /// `doKeepAlive`'s `static Int nextIndex`.
    keep_alive_next_index: usize,
    /// `doKeepAlive`'s `static time_t startTime`.
    keep_alive_start_time: i32,
    events: Vec<NetEvent>,
    incoming_filter: Option<IncomingFilter>,
    /// Not in retail, a diagnostic: the slot whose frame data the last
    /// `allCommandsReady` stopped at, and whether it asked for a resend
    /// (more commands than announced).
    waiting_for: Option<(u32, bool)>,
    /// Port addition: the sending and pacing profile.
    profile: NetProfile,
    /// Port addition: slots whose rejoin is in progress
    /// ([`crate::rejoin`]); the disconnect manager keeps them from timing
    /// out while they catch up.
    rejoining: u8,
    /// Port addition: a rejoined process's first frame
    /// ([`ConnectionCore::set_rejoined_from`]); 0 otherwise.
    rejoined_from: u32,
    /// Port addition ([`ConnectionCore::announce_rejoined_router`]): a
    /// rejoined packet router's next announcement time and the time it
    /// stops announcing.
    router_announce: Option<(NetMillis, NetMillis)>,
    /// Port addition: received desync-recovery packets ([`crate::recovery`]),
    /// with the slot that sent them, held for [`ConnectionCore::take_side_packets`].
    side_incoming: Vec<(u32, Vec<u8>)>,
    /// Port addition ([`NetProfile::Enhanced`]): players who quit abruptly
    /// (`quitGame`), with the last frame they sent command counts for. Their
    /// frame data stays required up to that frame and is dropped after it
    /// ([`ConnectionCore::defer_leave`]).
    deferred_leave: [Option<u32>; MAX_SLOTS],
    /// Port addition: the latest frame [`ConnectionCore::process_frame_tick`]
    /// sent our command count for.
    last_frame_ticked: u32,
    /// Port addition ([`crate::rejoin_cut`]): the cut we serve, from the
    /// first probe until every survivor acked it.
    cut_serve: Option<CutServe>,
    /// Port addition ([`crate::rejoin_cut`]): our game is held for a cut.
    cut_gate: Option<CutGate>,
    /// Port addition: the epoch of the last cut we applied (we ack it again
    /// when the server resends it).
    cut_applied: Option<u32>,
    /// Port addition: the next cut epoch's counter.
    cut_epochs: u32,
}

/// `DisconnectStateType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectState {
    ScreenOn,
    ScreenOff,
}

/// `DisconnectVoteStruct`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisconnectVote {
    pub vote: bool,
    pub frame: u32,
}

/// `DisconnectManager`.
#[derive(Debug, Clone)]
pub struct DisconnectManager {
    last_frame: u32,
    last_frame_time: i32,
    disconnect_state: DisconnectState,
    current_packet_router_index: u32,
    last_keep_alive_send_time: i32,
    player_timeouts: [i32; MAX_SLOTS - 1],
    packet_router_timeout: i32,
    player_votes: [[DisconnectVote; MAX_SLOTS]; MAX_SLOTS],
    disconnect_frames: [u32; MAX_SLOTS],
    disconnect_frames_received: [bool; MAX_SLOTS],
    have_notified_other_players_of_current_frame: bool,
    time_of_disconnect_screen_on: i32,
    pings_sent: i32,
    pings_received: i32,
    ping_frame: u32,
}

/// `ConnectionManager`.
pub struct ConnectionManager {
    core: ConnectionCore,
    disconnect: DisconnectManager,
}

impl ConnectionCore {
    fn new(timing: NetworkTiming) -> Self {
        Self {
            connections: Default::default(),
            transport: None,
            local_slot: NO_SLOT,
            packet_router_slot: 0,
            packet_router_fallback: [NO_SLOT; MAX_SLOTS],
            local_addr: 0,
            local_port: 0,
            local_user: User::default(),
            frame_data: Default::default(),
            pending_commands: NetCommandList::new(),
            relayed_commands: NetCommandList::new(),
            mesh: false,
            mesh_routed: 0,
            mesh_direct_ack_at: [0; MAX_SLOTS],
            ack_hop: None,
            frame_resends_served: 0,
            mesh_probe_at: [0; MAX_SLOTS],
            mesh_routed_frames: vec![u32::MAX; MAX_FRAMES_AHEAD as usize],
            frame_metrics: FrameMetrics::new(timing),
            net_command_wrapper_list: NetCommandWrapperList::new(),
            latency_averages: [0.0; MAX_SLOTS],
            fps_averages: [-1; MAX_SLOTS],
            smallest_packet_arrival_cushion: u32::MAX,
            file_command_map: BTreeMap::new(),
            file_recipient_mask_map: BTreeMap::new(),
            file_progress_map: Default::default(),
            last_frame_in_game: [0; MAX_SLOTS],
            ids: CommandIdGenerator::new(),
            timing,
            logic_frame: 0,
            now: 0,
            display_fps: 30.0,
            run_ahead: 0,
            last_execution_frame: 0,
            run_ahead_last_time_sent: 0,
            enhanced_run_ahead_sent: None,
            enhanced_hold: RunAheadHold::default(),
            enhanced_round_frame: None,
            enhanced_last_decision: None,
            keep_alive_next_index: 0,
            keep_alive_start_time: 0,
            events: Vec::new(),
            incoming_filter: None,
            waiting_for: None,
            profile: NetProfile::Retail,
            rejoining: 0,
            rejoined_from: 0,
            router_announce: None,
            side_incoming: Vec::new(),
            cut_serve: None,
            cut_gate: None,
            cut_applied: None,
            cut_epochs: 0,
            deferred_leave: [None; MAX_SLOTS],
            last_frame_ticked: 0,
        }
    }

    /// Port addition: queues a desync-recovery packet ([`crate::recovery`])
    /// to `slot` on the game socket, outside retail's command stream.
    /// False when `slot` has no live connection or the transport's out
    /// table is full; the caller resends later.
    pub fn queue_side_packet(&mut self, slot: u32, data: &[u8]) -> bool {
        let Some((addr, port)) = self
            .connection(slot)
            .filter(|c| !c.is_quitting())
            .and_then(Connection::user)
            .map(|user| (user.ip_addr, user.port))
        else {
            return false;
        };
        match self.transport.as_mut() {
            Some(transport) => transport.queue_send(addr, port, data),
            None => false,
        }
    }

    /// Port addition: the desync-recovery packets received since the last
    /// call, oldest first, each with its sender's slot.
    pub fn take_side_packets(&mut self) -> Vec<(u32, Vec<u8>)> {
        std::mem::take(&mut self.side_incoming)
    }

    /// `Network::m_lastExecutionFrame`, without advancing it (as
    /// [`ConnectionCore::get_execution_frame`] would).
    pub fn last_execution_frame(&self) -> i32 {
        self.last_execution_frame
    }

    /// The slot whose connection has this address, if any.
    fn slot_of_address(&self, addr: u32, port: u16) -> Option<u32> {
        (0..MAX_SLOTS as u32).find(|&slot| {
            self.connection(slot)
                .and_then(Connection::user)
                .is_some_and(|user| user.ip_addr == addr && user.port == port)
        })
    }

    /// Rejoin, survivor side: forgets everything `slot` sent for frames
    /// `from` onwards (the dead process's commands for frames nobody has
    /// executed; the rejoining process supplies them afresh), drops our
    /// queue to it, and holds its disconnect timeout while it catches up.
    pub fn begin_rejoin(&mut self, slot: u32, from: u32) {
        if slot as usize >= MAX_SLOTS || slot == self.local_slot {
            return;
        }
        self.forget_frames_from(slot, from);
        if let Some(connection) = self.connection_mut(slot) {
            connection.clear_queue();
        }
        self.rejoining |= bit(slot);
        // The cut is in force: our own hold is no longer needed; the
        // survivors' acks are still collected.
        if self.cut_gate.is_some_and(|g| g.slot == slot) {
            self.cut_gate = None;
        }
        if let Some(serve) = self.cut_serve.as_mut().filter(|c| c.slot == slot) {
            serve.served = true;
        }
    }

    /// Port addition: forgets everything `slot` sent for frames `from`
    /// onwards.
    fn forget_frames_from(&mut self, slot: u32, from: u32) {
        if let Some(data) = self.frame_data_mut(slot) {
            for frame in from..from + MAX_FRAMES_AHEAD {
                data.reset_frame(frame, false);
            }
        }
    }

    /// Port addition ([`crate::rejoin_cut`]), serving survivor: the other
    /// survivors a cut of `slot` must hear from.
    fn cut_survivors(&self, slot: u32) -> u8 {
        (0..MAX_SLOTS as u32)
            .filter(|&s| s != slot && s != self.local_slot && self.live_connection(s))
            .fold(0, |mask, s| mask | bit(s))
    }

    /// Port addition ([`crate::rejoin_cut`]), serving survivor: whether
    /// `next_frame` is the agreed rejoin point of `slot`. The first call
    /// holds our game and probes the other survivors; later calls see
    /// their answers, send the cut, and say yes once we reach it. With no
    /// other survivor the point is `next_frame` at once.
    pub fn rejoin_cut_settled(&mut self, slot: u32, next_frame: u32) -> bool {
        let survivors = self.cut_survivors(slot);
        let live = self
            .cut_serve
            .as_ref()
            .is_some_and(|c| c.slot == slot && !c.served);
        if !live {
            if survivors == 0 {
                return true;
            }
            self.cut_epochs = self.cut_epochs.wrapping_add(1);
            let epoch = (self.local_slot << 28) ^ (self.now << 8) ^ self.cut_epochs;
            self.cut_serve = Some(CutServe::new(epoch, slot, next_frame, survivors));
            self.cut_gate = Some(CutGate {
                epoch,
                slot,
                server: self.local_slot,
                frame: next_frame,
                since: self.now,
            });
            self.send_cut_packets();
            return false;
        }
        let local = self.local_slot;
        let now = self.now;
        let Some(serve) = self.cut_serve.as_mut() else {
            return true;
        };
        // A survivor that left has no say.
        serve.waiting &= survivors;
        serve.unacked &= survivors;
        if serve.cut.is_none() {
            let Some(point) = serve.point() else {
                return false;
            };
            serve.cut = Some(point);
            serve.unacked = survivors;
            serve.last_send = None;
            let epoch = serve.epoch;
            self.forget_frames_from(slot, point);
            self.cut_gate = Some(CutGate {
                epoch,
                slot,
                server: local,
                frame: point,
                since: now,
            });
            self.send_cut_packets();
        }
        self.cut_serve.as_ref().and_then(|c| c.cut) == Some(next_frame)
    }

    /// Port addition ([`crate::rejoin_cut`]): the agreed point of the cut
    /// being served, once there is one.
    pub fn rejoin_cut_point(&self, slot: u32) -> Option<u32> {
        self.cut_serve
            .as_ref()
            .filter(|c| c.slot == slot && !c.served)
            .and_then(|c| c.cut)
    }

    /// Port addition ([`crate::rejoin_cut`]), serving survivor: gives up the
    /// cut of a rejoin that will not happen and lets everyone play on.
    pub fn cancel_rejoin_cut(&mut self) {
        if let Some(serve) = self.cut_serve.take() {
            if !serve.served {
                let release = CutPacket::Release {
                    epoch: serve.epoch,
                    slot: serve.slot as u8,
                }
                .encode();
                for s in 0..MAX_SLOTS as u32 {
                    if s != serve.slot && s != self.local_slot {
                        self.queue_side_packet(s, &release);
                    }
                }
            }
        }
        self.cut_gate = None;
    }

    /// Port addition ([`crate::rejoin_cut`]): our game is held at `frame`.
    pub fn rejoin_gate_blocks(&self, frame: u32) -> bool {
        self.cut_gate.is_some_and(|g| frame >= g.frame)
    }

    /// Port addition ([`crate::rejoin_cut`]): resends the probes and cuts
    /// nobody answered, and gives up a hold whose cut never came.
    fn cut_tick(&mut self) {
        let now = self.now;
        if let Some(g) = self.cut_gate {
            if g.server != self.local_slot && now.wrapping_sub(g.since) > GATE_LIMIT_MS {
                self.cut_gate = None;
            }
        }
        let due = self.cut_serve.as_ref().is_some_and(|c| {
            (c.waiting != 0 || c.unacked != 0)
                && c.last_send
                    .is_none_or(|t| now.wrapping_sub(t) >= CUT_RESEND_MS)
        });
        if due {
            self.send_cut_packets();
        }
        if self
            .cut_serve
            .as_ref()
            .is_some_and(|c| c.served && c.unacked == 0)
        {
            self.cut_serve = None;
        }
    }

    /// Port addition: sends the served cut's probes or cuts to whoever has
    /// not answered.
    fn send_cut_packets(&mut self) {
        let now = self.now;
        let Some(serve) = self.cut_serve.as_mut() else {
            return;
        };
        serve.last_send = Some(now);
        let (mask, packet) = match serve.cut {
            None => (
                serve.waiting,
                CutPacket::Probe {
                    epoch: serve.epoch,
                    slot: serve.slot as u8,
                },
            ),
            Some(frame) => (
                serve.unacked,
                CutPacket::Cut {
                    epoch: serve.epoch,
                    slot: serve.slot as u8,
                    frame,
                },
            ),
        };
        let bytes = packet.encode();
        for s in 0..MAX_SLOTS as u32 {
            if mask & bit(s) != 0 {
                self.queue_side_packet(s, &bytes);
            }
        }
    }

    /// Port addition ([`crate::rejoin_cut`]): a cut packet from `from`.
    fn process_cut_packet(&mut self, from: u32, data: &[u8]) {
        let Some(packet) = CutPacket::decode(data) else {
            return;
        };
        let epoch = packet.epoch();
        let slot = u32::from(packet.slot());
        match packet {
            CutPacket::Probe { .. } => {
                if slot == self.local_slot || self.cut_applied == Some(epoch) {
                    return;
                }
                let frame = match self.cut_gate {
                    Some(g) if g.epoch == epoch => g.frame,
                    _ => {
                        // Hold the frame we run next: nothing from it on
                        // runs until the cut.
                        let frame = self.logic_frame;
                        self.cut_gate = Some(CutGate {
                            epoch,
                            slot,
                            server: from,
                            frame,
                            since: self.now,
                        });
                        frame
                    }
                };
                let reply = CutPacket::Reply {
                    epoch,
                    slot: slot as u8,
                    next_frame: frame,
                };
                self.queue_side_packet(from, &reply.encode());
            }
            CutPacket::Reply { next_frame, .. } => {
                if let Some(serve) = self
                    .cut_serve
                    .as_mut()
                    .filter(|c| c.epoch == epoch && c.cut.is_none())
                {
                    if (from as usize) < MAX_SLOTS && serve.waiting & bit(from) != 0 {
                        serve.replies[from as usize] = Some(next_frame);
                        serve.waiting &= !bit(from);
                    }
                }
            }
            CutPacket::Cut { frame, .. } => {
                if slot == self.local_slot {
                    return;
                }
                if self.cut_applied != Some(epoch) {
                    if !self.cut_gate.is_some_and(|g| g.epoch == epoch) {
                        // We never held for this cut (its probe never
                        // reached us), so it was not computed with us.
                        return;
                    }
                    self.forget_frames_from(slot, frame);
                    self.cut_gate = None;
                    self.cut_applied = Some(epoch);
                }
                let ack = CutPacket::CutAck {
                    epoch,
                    slot: slot as u8,
                };
                self.queue_side_packet(from, &ack.encode());
            }
            CutPacket::CutAck { .. } => {
                if let Some(serve) = self.cut_serve.as_mut().filter(|c| c.epoch == epoch) {
                    if (from as usize) < MAX_SLOTS {
                        serve.unacked &= !bit(from);
                    }
                }
            }
            CutPacket::Release { .. } => {
                if self.cut_gate.is_some_and(|g| g.epoch == epoch) {
                    self.cut_gate = None;
                }
            }
        }
    }

    /// Rejoin, survivor side: sends `slot` every other player's commands
    /// for frames `from..=upto` (what it missed while gone, since our
    /// queue to it was dropped), and the command counts that are final:
    /// ours up to `local_counted`, a remote player's once announced.
    pub fn finish_rejoin(&mut self, slot: u32, from: u32, local_counted: u32, upto: u32) {
        if slot as usize >= MAX_SLOTS {
            return;
        }
        // The rejoiner is the packet router: what we sent through the dead
        // process for the other players died with it, and `begin_rejoin`
        // dropped our queue to it. Every command no recipient has
        // confirmed is still pending; send it through the new process, as
        // `disconnectPlayer` does when the router leaves. Without this the
        // other players wait for our commands until the disconnect screen
        // copies frame data between players. First, so that these copies (for
        // everyone) and not the rejoiner's own below go in its queue.
        if slot == self.packet_router_slot && slot != self.local_slot {
            self.resend_pending_commands();
        }
        let relay = bit(slot);
        for frame in from..=upto {
            for other in 0..MAX_SLOTS as u32 {
                if other == slot {
                    continue;
                }
                let Some(data) = self.frame_data[other as usize].as_ref() else {
                    continue;
                };
                let commands: Vec<SharedCommand> = data
                    .frame_command_list(frame)
                    .map(|list| list.iter().map(|node| node.command.clone()).collect())
                    .unwrap_or_default();
                let count = data.frame_command_count(frame);
                let counted = if other == self.local_slot {
                    frame <= local_counted
                } else {
                    count != u32::MAX
                };
                for command in &commands {
                    self.send_local_command_direct(command, relay);
                }
                if counted {
                    let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo {
                        command_count: count as u16,
                    });
                    msg.execution_frame = frame;
                    msg.id = self.next_id();
                    msg.player_id = other;
                    self.send_local_command_direct(&msg.shared(), relay);
                }
            }
        }
        self.rejoining &= !relay;
    }

    /// `NetworkDisconnectTime`: how long a frame may stall before the
    /// disconnect screen comes up and keep-alives go out. The enhanced
    /// profile shows it sooner ([`ENHANCED_DISCONNECT_TIME_PERCENT`]).
    pub fn disconnect_time(&self) -> i32 {
        if self.profile.is_enhanced() {
            self.timing.disconnect_time * ENHANCED_DISCONNECT_TIME_PERCENT / 100
        } else {
            self.timing.disconnect_time
        }
    }

    /// `NetworkDisconnectScreenNotifyTime`: how long the disconnect screen
    /// is up before the players exchange their frames (whoever is ahead
    /// sends the frames in between to whoever is behind). The enhanced
    /// profile exchanges sooner ([`ENHANCED_DISCONNECT_NOTIFY_PERCENT`]).
    pub fn disconnect_screen_notify_time(&self) -> i32 {
        if self.profile.is_enhanced() {
            self.timing.disconnect_screen_notify_time * ENHANCED_DISCONNECT_NOTIFY_PERCENT / 100
        } else {
            self.timing.disconnect_screen_notify_time
        }
    }

    /// Rejoin, rejoiner side (Enhanced): we are the packet router's new
    /// process. Whatever the survivors sent through the dead process and
    /// nobody has confirmed is still in their pending lists, but only the
    /// survivor who served the rejoin resends it
    /// ([`ConnectionCore::finish_rejoin`]); the others' commands would wait
    /// for the disconnect screen's frame exchange. So tell every other
    /// player we route again with retail's `PacketRouterAck`, whose handler
    /// resends the pending commands (`processPacketRouterAck`). It is not
    /// acked, so it goes out every [`ROUTER_ANNOUNCE_INTERVAL_MS`] for
    /// [`ROUTER_ANNOUNCE_MS`]; a duplicate resend is dropped by the
    /// recipients' command lists.
    pub fn announce_rejoined_router(&mut self) {
        if self.profile.is_enhanced() && self.local_slot == self.packet_router_slot {
            self.router_announce = Some((self.now, self.now.wrapping_add(ROUTER_ANNOUNCE_MS)));
        }
    }

    /// Sends a due [`ConnectionCore::announce_rejoined_router`]
    /// announcement.
    fn do_router_announce(&mut self) {
        let Some((next, until)) = self.router_announce else {
            return;
        };
        let now = self.now;
        if now.wrapping_sub(until) as i32 >= 0 {
            self.router_announce = None;
            return;
        }
        if now.wrapping_sub(next) as i32 >= 0 {
            let msg = self.local_msg(NetCommandBody::PacketRouterAck).shared();
            let relay = 0xff ^ bit(msg.player_id);
            self.send_local_command_direct(&msg, relay);
            self.router_announce = Some((now.wrapping_add(ROUTER_ANNOUNCE_INTERVAL_MS), until));
        }
    }

    /// Rejoin, rejoiner side: our first live frame. We never had the
    /// commands of the frames before it (we re-simulated them from a log,
    /// or loaded a snapshot of their result), so a player behind who asks
    /// us for them (`FrameResendRequest`, or the disconnect screen's frame
    /// exchange, [`ConnectionCore::send_frame_data_to_player`]) must not
    /// get our empty frame data as if it were the game's: it would execute
    /// those frames without the commands and desync. The survivors, who
    /// have them, answer instead.
    pub fn set_rejoined_from(&mut self, frame: u32) {
        self.rejoined_from = frame;
    }

    /// Rejoin, rejoiner side: every slot's frame data back to its initial
    /// state (announced counts unknown), so nothing from the start-up
    /// `zeroFrames` lands on a live frame.
    pub fn reinit_frame_data(&mut self) {
        for data in self.frame_data.iter_mut().flatten() {
            data.init();
        }
    }

    /// The sending and pacing profile.
    pub fn profile(&self) -> NetProfile {
        self.profile
    }

    /// Sets the profile on the manager and every connection.
    pub fn set_profile(&mut self, profile: NetProfile) {
        self.profile = profile;
        for connection in self.connections.iter_mut().flatten() {
            connection.set_enhanced(profile.is_enhanced());
        }
    }

    /// Port addition: plays the mesh ([`crate::profile::CAP_MESH`]); only
    /// under [`NetProfile::Enhanced`].
    pub fn set_mesh(&mut self, mesh: bool) {
        self.mesh = mesh && self.profile.is_enhanced();
    }

    /// Whether this game plays the mesh.
    pub fn is_mesh(&self) -> bool {
        self.mesh
    }

    /// The connection to `slot`, for inspection.
    pub fn connection_to(&self, slot: u32) -> Option<&Connection> {
        self.connection(slot)
    }

    fn connection(&self, slot: u32) -> Option<&Connection> {
        self.connections.get(slot as usize).and_then(Option::as_ref)
    }

    fn connection_mut(&mut self, slot: u32) -> Option<&mut Connection> {
        self.connections
            .get_mut(slot as usize)
            .and_then(Option::as_mut)
    }

    fn live_connection(&self, slot: u32) -> bool {
        self.connection(slot).is_some_and(|c| !c.is_quitting())
    }

    fn frame_data_mut(&mut self, slot: u32) -> Option<&mut FrameDataManager> {
        self.frame_data
            .get_mut(slot as usize)
            .and_then(Option::as_mut)
    }

    fn next_id(&mut self) -> u16 {
        self.ids.next_id()
    }

    /// The last command ID we handed out.
    pub fn last_command_id(&self) -> u16 {
        self.ids.last_id()
    }

    /// A message from the local player with a fresh ID when its type
    /// takes one.
    fn local_msg(&mut self, body: NetCommandBody) -> NetCommandMsg {
        let mut msg = NetCommandMsg::new(body);
        msg.player_id = self.local_slot;
        if msg.command_type().requires_command_id() {
            msg.id = self.next_id();
        }
        msg
    }

    /// `isPlayerConnected`.
    pub fn is_player_connected(&self, player_id: u32) -> bool {
        player_id == self.local_slot || self.live_connection(player_id)
    }

    /// `Network::getExecutionFrame`: the frame a command issued now runs
    /// on, never earlier than one already handed out.
    pub fn get_execution_frame(&mut self) -> i32 {
        let logic_frame = (self.logic_frame as i32).wrapping_add(self.run_ahead);
        if logic_frame > self.last_execution_frame {
            self.last_execution_frame = logic_frame;
            return logic_frame;
        }
        self.last_execution_frame
    }

    /// `zeroFrames`.
    pub fn zero_frames(&mut self, starting_frame: u32, num_frames: u32) {
        for data in self.frame_data.iter_mut().flatten() {
            data.zero_frames(starting_frame, num_frames);
        }
    }

    /// `destroyGameMessages`.
    pub fn destroy_game_messages(&mut self) {
        for data in self.frame_data.iter_mut().flatten() {
            data.destroy_game_messages();
        }
    }

    /// `processFrameResendRequest`.
    fn process_frame_resend_request(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FrameResendRequest { frame_to_resend } = msg.body else {
            return;
        };
        let player_id = msg.player_id;
        if player_id as usize >= MAX_SLOTS || !self.live_connection(player_id) {
            return;
        }
        self.frame_resends_served += 1;
        self.send_frame_data_to_player(player_id, frame_to_resend);
    }

    /// Not in retail: how many frame resend requests this player served.
    pub fn frame_resends_served(&self) -> u64 {
        self.frame_resends_served
    }

    /// `processWrapper`.
    fn process_wrapper(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::Wrapper(wrapper) = &msg.body else {
            return;
        };
        let command_id = wrapper.wrapped_command_id;
        let local = self.local_slot as usize;
        let is_file = self.file_command_map.contains_key(&command_id);
        let mut orig_progress = 0;
        if is_file && local < MAX_SLOTS {
            orig_progress = *self.file_progress_map[local].entry(command_id).or_insert(0);
        }

        self.net_command_wrapper_list.process_wrapper(msg);

        if is_file && local < MAX_SLOTS {
            let new_progress = self.net_command_wrapper_list.percent_complete(command_id);
            if new_progress > orig_progress && new_progress < 100 {
                self.file_progress_map[local].insert(command_id, new_progress);
                let progress_mask = 0xff ^ bit(self.local_slot);
                let progress = self.local_msg(NetCommandBody::FileProgress {
                    file_id: command_id,
                    progress: new_progress,
                });
                let progress = progress.shared();
                self.send_local_command(&progress, progress_mask);
                self.process_file_progress(&progress);
            }
        }
    }

    /// `processRunAheadMetrics`: fps reports are capped at 100.
    fn process_run_ahead_metrics(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::RunAheadMetrics {
            average_latency,
            average_fps,
        } = msg.body
        else {
            return;
        };
        let player = msg.player_id;
        if (player as usize) < MAX_SLOTS && self.is_player_connected(player) {
            self.latency_averages[player as usize] = average_latency;
            self.fps_averages[player as usize] = average_fps.min(100);
        }
    }

    fn sender_name(&self, player_id: u32) -> Vec<u16> {
        if player_id == self.local_slot {
            self.local_user.name.clone()
        } else if self.live_connection(player_id) {
            self.connection(player_id)
                .and_then(Connection::user)
                .map(|user| user.name.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        }
    }

    /// `processDisconnectChat`.
    fn process_disconnect_chat(&mut self, msg: &NetCommandMsg) {
        if let NetCommandBody::DisconnectChat { text } = &msg.body {
            let name = self.sender_name(msg.player_id);
            self.events.push(NetEvent::DisconnectChat {
                from_slot: msg.player_id,
                name,
                text: text.clone(),
            });
        }
    }

    /// `processChat`.
    fn process_chat(&mut self, msg: &NetCommandMsg) {
        if let NetCommandBody::Chat { text, player_mask } = &msg.body {
            let name = self.sender_name(msg.player_id);
            self.events.push(NetEvent::Chat {
                from_slot: msg.player_id,
                name,
                text: text.clone(),
                player_mask: *player_mask,
            });
        }
    }

    /// `processFile`: hands the file over and reports it complete.
    fn process_file(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::File {
            portable_filename,
            data,
        } = &msg.body
        else {
            return;
        };
        self.events.push(NetEvent::FileReceived {
            from_slot: msg.player_id,
            portable_filename: portable_filename.clone(),
            data: data.clone(),
        });
        let command_id = msg.id;
        let new_progress = 100;
        if let Some(map) = self.file_progress_map.get_mut(self.local_slot as usize) {
            map.insert(command_id, new_progress);
        }
        let progress_mask = 0xff ^ bit(self.local_slot);
        let progress = self
            .local_msg(NetCommandBody::FileProgress {
                file_id: command_id,
                progress: new_progress,
            })
            .shared();
        self.send_local_command(&progress, progress_mask);
        self.process_file_progress(&progress);
    }

    /// `processFileAnnounce`.
    fn process_file_announce(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FileAnnounce {
            portable_filename,
            file_id,
            player_mask,
        } = &msg.body
        else {
            return;
        };
        self.file_command_map
            .insert(*file_id, portable_filename.clone());
        self.file_recipient_mask_map.insert(*file_id, *player_mask);
        for (slot, map) in self.file_progress_map.iter_mut().enumerate() {
            let progress = if bit(slot as u32) & player_mask != 0 {
                0
            } else {
                100
            };
            map.insert(*file_id, progress);
        }
    }

    /// `processFileProgress`.
    fn process_file_progress(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FileProgress { file_id, progress } = msg.body else {
            return;
        };
        if let Some(map) = self.file_progress_map.get_mut(msg.player_id as usize) {
            let old = *map.entry(file_id).or_insert(0);
            map.insert(file_id, old.max(progress));
        }
    }

    /// `processProgress`.
    fn process_progress(&mut self, msg: &NetCommandMsg) {
        if let NetCommandBody::Progress { percentage } = msg.body {
            self.events.push(NetEvent::LoadProgress {
                slot: msg.player_id,
                percentage,
            });
        }
    }

    /// `processFrameInfo`: another player's command count for a frame.
    fn process_frame_info(&mut self, msg: &NetCommandMsg) {
        let NetCommandBody::FrameInfo { command_count } = msg.body else {
            return;
        };
        if let Some(data) = self.frame_data_mut(msg.player_id) {
            data.set_frame_command_count(msg.execution_frame, u32::from(command_count));
        }
    }

    /// `processAckStage1`: the acking player has the command, so stop
    /// resending it to them.
    fn process_ack_stage1(&mut self, msg: &NetCommandMsg) {
        let Some(ack) = msg.body.ack() else {
            return;
        };
        let now = self.now;
        // The mesh: an ack the router passes on (it names the player who
        // acked the router's relayed copy, not the hop) clears our direct
        // copy to that player untimed, as it spans two links.
        let via_router = self.mesh
            && self.local_slot != self.packet_router_slot
            && self.ack_hop.is_some_and(|hop| hop != msg.player_id);
        if via_router {
            let slot = msg.player_id;
            let dead_after = self.connection_mut(slot).and_then(|connection| {
                connection
                    .forget(ack.command_id, u32::from(ack.original_player_id))
                    .map(|_| Self::mesh_dead_after(connection.hedge_after()))
            });
            // A peer reached only through the router, with no direct ack,
            // for as long as a dead path takes: route it (a one-way block
            // never leaves a copy unacked that long, as every hedge lands).
            if let (Some(dead_after), Some(at)) =
                (dead_after, self.mesh_direct_ack_at.get_mut(slot as usize))
            {
                let now = now as i32;
                if *at == 0 {
                    *at = now;
                } else if now.wrapping_sub(*at) > dead_after {
                    self.mesh_routed |= bit(slot);
                }
            }
            return;
        }
        let acked = self
            .connection_mut(msg.player_id)
            .and_then(|c| c.process_ack(ack.command_id, ack.original_player_id, now));
        if let Some(node) = acked {
            // The mesh: a direct copy (relay just the acker) acked, so that
            // pair's direct path works again.
            let direct = node.relay == bit(msg.player_id);
            if direct && node.command.player_id == self.local_slot {
                self.mesh_routed &= !bit(msg.player_id);
                if let Some(at) = self.mesh_direct_ack_at.get_mut(msg.player_id as usize) {
                    *at = now as i32;
                }
            }
            // The mesh router: the acker has another player's command
            // through us, so its sender may stop sending its own direct copy
            // to them. Only an ack naming the player who has the command
            // clears a copy owed to them, so a late or doubled ack is
            // harmless.
            let origin = node.command.player_id;
            if self.mesh
                && self.local_slot == self.packet_router_slot
                && origin != self.local_slot
                && origin != msg.player_id
                && node.command.command_type().is_synchronized()
            {
                if let Some(mut pass) =
                    NetCommandMsg::ack_for(NetCommandType::AckStage1, &node.command)
                {
                    pass.player_id = msg.player_id;
                    if let Some(connection) = self
                        .connections
                        .get_mut(origin as usize)
                        .and_then(Option::as_mut)
                    {
                        connection.send_net_command_msg(&pass.shared(), bit(origin), &mut self.ids);
                    }
                }
            }
            if node.command.command_type() == NetCommandType::FrameInfo {
                let frame = node.command.execution_frame;
                self.frame_metrics.process_latency_response(frame, now);
                // Enhanced: the router's own frame info reaches each player
                // straight, so each stage-1 ack times a whole delivery.
                // (Everyone else's is timed at stage 2.) The mesh: each
                // direct copy times that pair's delivery, and the frame's
                // figure is the slowest pair's. A copy resent after its
                // resend timeout, or hedged, is not timed (Karn's rule):
                // the hedge or a later copy delivered it. A copy that only
                // rode along in a packet going anyway still times one
                // crossing.
                let resent = node.rto_resent || node.hedges > 0;
                if self.profile.is_enhanced()
                    && node.command.player_id == self.local_slot
                    && (self.local_slot == self.packet_router_slot
                        || (self.mesh && direct && !resent))
                {
                    self.frame_metrics
                        .process_enhanced_latency_response(frame, now);
                }
            }
        }
    }

    /// `processAckStage2`: every recipient has the command, so the
    /// originator can forget it and the router can stop tracking it.
    fn process_ack_stage2(&mut self, msg: &NetCommandMsg) {
        let ack = match &msg.body {
            NetCommandBody::AckStage2(ack) | NetCommandBody::AckBoth(ack) => *ack,
            _ => return,
        };
        // The mesh: only the router's stage 2 says a hedge reached
        // everyone. A peer's `AckBoth` for its direct copy names the same
        // id and sender, and taken as one it would drop the hedge and the
        // direct copies still owed to the others.
        let from_router = msg.player_id == self.packet_router_slot;
        let hedge_ack = !self.mesh || self.local_slot == self.packet_router_slot || from_router;
        if let Some(index) = self
            .pending_commands
            .find_message_by_id(ack.command_id, ack.original_player_id)
            .filter(|_| hedge_ack)
        {
            // The mesh: this clears only the router's copy for the peers
            // routed when it was sent. A direct copy is owed until an ack
            // naming its player ([`ConnectionCore::process_ack_stage1`]).
            let node = self.pending_commands.remove(index);
            // Enhanced: every player now has our frame info, through the
            // router; the round trip spans the relayed path. (The mesh
            // times each direct copy at stage 1, and a frame sent through
            // the router for a pair that needs it here, so the run-ahead
            // covers that path.)
            let frame = node.command.execution_frame;
            if self.profile.is_enhanced()
                && node.command.command_type() == NetCommandType::FrameInfo
                && node.command.player_id == self.local_slot
                && (!self.mesh
                    || self.mesh_routed_frames[(frame % MAX_FRAMES_AHEAD) as usize] == frame)
            {
                let now = self.now;
                self.frame_metrics
                    .process_enhanced_latency_response(node.command.execution_frame, now);
            }
        }
        if let Some(index) = self
            .relayed_commands
            .find_message_by_id(ack.command_id, ack.original_player_id)
        {
            let node = self.relayed_commands.get_mut(index).expect("found index");
            let relay = node.relay & !bit(msg.player_id);
            if relay == 0 {
                let node = self.relayed_commands.remove(index);
                let ack_msg = NetCommandMsg::ack_for(NetCommandType::AckStage2, &node.command)
                    .expect("ack type")
                    .shared();
                let original = ack.original_player_id;
                self.send_local_command(&ack_msg, bit(u32::from(original)));
            } else {
                node.relay = relay;
            }
        }
    }

    /// `processAck`.
    fn process_ack(&mut self, msg: &NetCommandMsg) {
        let command_type = msg.command_type();
        if matches!(
            command_type,
            NetCommandType::AckStage1 | NetCommandType::AckBoth
        ) {
            self.process_ack_stage1(msg);
        }
        if matches!(
            command_type,
            NetCommandType::AckStage2 | NetCommandType::AckBoth
        ) {
            self.process_ack_stage2(msg);
        }
    }

    /// `processPlayerLeave`: a frame-synchronised leave. The leaver's
    /// frame data survives `FRAMES_TO_KEEP` more frames so it can still be
    /// resent to players who are behind.
    pub fn process_player_leave(&mut self, msg: &NetCommandMsg) -> PlayerLeaveCode {
        let NetCommandBody::PlayerLeave { leaving_player_id } = msg.body else {
            return PlayerLeaveCode::Unknown;
        };
        let player_id = u32::from(leaving_player_id);
        let now = self.now;
        let local = self.local_slot;
        if player_id != local {
            if let Some(connection) = self.connection_mut(player_id) {
                connection.set_quitting(now);
            }
        }
        let quit_frame = self.logic_frame + FRAMES_TO_KEEP + 1;
        if player_id != local {
            if let Some(data) = self.frame_data_mut(player_id) {
                if !data.is_quitting() {
                    data.set_quit_frame(quit_frame);
                }
            }
        }
        if player_id == local {
            for connection in self.connections.iter_mut().flatten() {
                connection.clear_commands_except_from(local);
                connection.set_quitting(now);
            }
        }
        let code = self.disconnect_player(player_id);
        if code == PlayerLeaveCode::PacketRouter {
            self.resend_pending_commands();
        }
        code
    }

    /// `getPacketRouterFallbackSlot`.
    pub fn get_packet_router_fallback_slot(&self, packet_router_number: i32) -> u32 {
        if (0..MAX_SLOTS as i32).contains(&packet_router_number) {
            return self.packet_router_fallback[packet_router_number as usize];
        }
        MAX_SLOTS as u32
    }

    /// `getPacketRouterSlot`.
    pub fn packet_router_slot(&self) -> u32 {
        self.packet_router_slot
    }

    /// `areAllQueuesEmpty` (and `canILeave`).
    pub fn are_all_queues_empty(&self) -> bool {
        self.connections
            .iter()
            .flatten()
            .all(Connection::is_queue_empty)
    }

    /// `handleLocalPlayerLeaving`: tells everyone (and ourselves) that we
    /// leave on `frame`.
    pub fn handle_local_player_leaving(&mut self, frame: u32) {
        let mut msg = self.local_msg(NetCommandBody::PlayerLeave {
            leaving_player_id: self.local_slot as u8,
        });
        msg.execution_frame = frame;
        self.send_local_command(&msg.shared(), 0xff);
    }

    /// `ackCommand`: a stage-1 ack while the command still has to reach
    /// other players through us, else an ack of both stages. `hop` is the
    /// slot the packet came from, when known.
    ///
    /// Retail acks to the router, or to the originator for direct-send
    /// commands (and when we are the router). A copy of another player's
    /// command that a third player sent us straight (a frame resent to
    /// whoever is behind, the frames a rejoiner missed) sits in that third
    /// player's queue, which those acks never reach, so it is resent until
    /// the game ends. The enhanced profile acks such a copy (stage 1) to
    /// the player who sent it instead.
    fn ack_command(&mut self, node: &NetCommandRef, hop: Option<u32>) {
        let msg = node.command();
        let sender = msg.player_id;
        let router = self.packet_router_slot;
        let retail_target = if command_requires_direct_send(msg) || self.local_slot == router {
            sender
        } else {
            router
        };
        if let Some(hop) = hop.filter(|&hop| self.profile.is_enhanced() && hop != retail_target) {
            let mut ack = NetCommandMsg::ack_for(NetCommandType::AckStage1, msg).expect("ack type");
            ack.player_id = self.local_slot;
            if let Some(connection) = self
                .connections
                .get_mut(hop as usize)
                .and_then(Option::as_mut)
            {
                connection.send_net_command_msg(&ack.shared(), bit(hop), &mut self.ids);
            }
            return;
        }
        let mut send_relay: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if self.live_connection(slot) {
                send_relay |= bit(slot);
            }
        }
        send_relay &= node.relay;
        // The mesh: a synchronised command for the router alone is a
        // direct copy, which has no stage 2. An `AckBoth` for it would
        // reach its sender as the stage 2 of a hedge of the same command
        // (acks name only the id and the sender) and drop that hedge's
        // pending entry and the direct copies it covers, though the router
        // never relayed it.
        let direct_copy = self.mesh
            && self.local_slot == router
            && msg.command_type().is_synchronized()
            && node.relay & !bit(self.local_slot) == 0;
        let ack_type = if send_relay == 0 && !direct_copy {
            NetCommandType::AckBoth
        } else {
            NetCommandType::AckStage1
        };
        let mut ack = NetCommandMsg::ack_for(ack_type, msg).expect("ack type");
        ack.player_id = self.local_slot;
        let ack = ack.shared();

        if command_requires_direct_send(msg) && command_requires_ack(msg) {
            if let Some(connection) = self
                .connections
                .get_mut(sender as usize)
                .and_then(Option::as_mut)
            {
                connection.send_net_command_msg(&ack, bit(sender), &mut self.ids);
            }
        } else {
            let router = self.packet_router_slot;
            if (router as usize) < MAX_SLOTS {
                if let Some(connection) = self.connections[router as usize].as_mut() {
                    connection.send_net_command_msg(&ack, bit(router), &mut self.ids);
                } else if self.local_slot == router {
                    if let Some(connection) = self
                        .connections
                        .get_mut(sender as usize)
                        .and_then(Option::as_mut)
                    {
                        connection.send_net_command_msg(&ack, bit(sender), &mut self.ids);
                    }
                }
            }
        }
    }

    /// `sendRemoteCommand`: files a command addressed to us under its
    /// sender and passes it on to everyone else in its relay. Also
    /// measures the packet arrival cushion: how many frames early a
    /// command completed its frame.
    fn send_remote_command(&mut self, node: &NetCommandRef) {
        let command = node.command.clone();
        let relay = node.relay;
        let command_type = command.command_type();
        let sender = command.player_id;
        if relay & bit(self.local_slot) != 0 && command_type.is_synchronized() {
            if let Some(data) = self.frame_data_mut(sender) {
                data.add_net_command_msg(command.clone());
            }
        }

        let mut actual_relay: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) != 0 && self.live_connection(slot) {
                if let Some(connection) = self.connections[slot as usize].as_mut() {
                    connection.send_net_command_msg(&command, bit(slot), &mut self.ids);
                }
                actual_relay |= bit(slot);
            }
        }

        if actual_relay != 0 && command_requires_ack(&command) {
            self.relayed_commands
                .add_message_with_relay(command.clone(), actual_relay);
        }

        if command_type.is_synchronized() && self.all_commands_ready(command.execution_frame, true)
        {
            let cushion = command.execution_frame.wrapping_sub(self.logic_frame);
            if cushion < self.smallest_packet_arrival_cushion
                || self.smallest_packet_arrival_cushion == u32::MAX
            {
                self.smallest_packet_arrival_cushion = cushion;
            }
            self.frame_metrics.add_cushion(cushion as i32);
        }
    }

    /// Port addition (Enhanced, [`ConnectionManager::process_net_command`]):
    /// relays a synchronised command for a frame we have already run to
    /// the other players it is for, as [`ConnectionCore::send_remote_command`]
    /// would, but neither adds it to our frame data nor counts its
    /// cushion. Only a router relays: a command sent straight to us names
    /// no one else.
    fn forward_stale_command(&mut self, node: &NetCommandRef) {
        let relay = node.relay & !bit(self.local_slot);
        let mut actual_relay: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) != 0 && self.live_connection(slot) {
                if let Some(connection) = self.connections[slot as usize].as_mut() {
                    connection.send_net_command_msg(&node.command, bit(slot), &mut self.ids);
                }
                actual_relay |= bit(slot);
            }
        }
        if actual_relay != 0 && command_requires_ack(&node.command) {
            self.relayed_commands
                .add_message_with_relay(node.command.clone(), actual_relay);
        }
    }

    /// `updateRunAhead`: every `NetworkRunAheadMetricsTime` the packet
    /// router turns the players' latencies and frame rates into a new
    /// run-ahead and frame rate (the slowest player gets ten percent
    /// more), and everyone else reports their metrics to the router.
    pub fn update_run_ahead(
        &mut self,
        old_run_ahead: i32,
        frame_rate: i32,
        _did_self_slug: bool,
        next_execution_frame: i32,
    ) {
        let cur_time = self.now as i32;
        let last = self.run_ahead_last_time_sent;
        // Enhanced: a round a second rather than every five.
        let interval = if self.profile.is_enhanced() {
            self.timing.run_ahead_metrics_time / ENHANCED_RUN_AHEAD_ROUNDS
        } else {
            self.timing.run_ahead_metrics_time
        };
        if last != 0 && cur_time.wrapping_sub(last) <= interval {
            return;
        }
        // Enhanced: no round while the game stands still (a stall, the
        // disconnect screen): nothing new was timed, and held rounds would
        // let the run-ahead fall on old figures.
        if self.profile.is_enhanced()
            && last != 0
            && self.enhanced_round_frame == Some(self.logic_frame)
        {
            return;
        }
        self.enhanced_round_frame = Some(self.logic_frame);
        if last == 0 && self.profile.is_enhanced() {
            // The game's first round: the links are timed from here on.
            for connection in self.connections.iter_mut().flatten() {
                connection.time_game_from(cur_time);
            }
        }
        if self.local_slot == self.packet_router_slot {
            let local = self.local_slot as usize;
            if local < MAX_SLOTS {
                self.latency_averages[local] = self.metrics_latency();
                self.fps_averages[local] = self.frame_metrics.average_fps();
            }
            let (mut min_fps, min_fps_player) = self.get_minimum_fps();
            if min_fps >= (frame_rate * 9) / 10 && min_fps < frame_rate {
                min_fps = frame_rate;
            }
            if min_fps < 5 {
                min_fps = 5;
            }
            if min_fps > self.timing.frames_per_second_limit {
                min_fps = self.timing.frames_per_second_limit;
            }
            // `(getMaximumLatency() / 2.0) * (Real)minFps`: the double
            // literal makes this a double expression.
            let mut new_run_ahead =
                ((f64::from(self.get_maximum_latency()) / 2.0) * f64::from(min_fps as f32)) as i32;
            new_run_ahead += (new_run_ahead * self.timing.run_ahead_slack) / 100;
            if new_run_ahead < MIN_RUNAHEAD as i32 {
                new_run_ahead = MIN_RUNAHEAD as i32;
            }
            if new_run_ahead > (MAX_FRAMES_AHEAD / 2) as i32 {
                new_run_ahead = (MAX_FRAMES_AHEAD / 2) as i32;
            }
            if self.profile.is_enhanced() {
                // Each player's latency is its recurring end-to-end round
                // trip, its stalls and rare spikes left out
                // (`FrameMetrics::enhanced_latency`).
                let current = self.enhanced_run_ahead_sent.unwrap_or(old_run_ahead);
                if self.frame_metrics.has_enhanced_sample() {
                    // The mesh times single crossings, with no router hop
                    // to absorb a late one: a frame more.
                    let margin = if self.mesh { MESH_RUN_AHEAD_MARGIN } else { 0 };
                    let computed = (enhanced_run_ahead(
                        self.get_largest_latency(),
                        min_fps,
                        ENHANCED_MIN_RUN_AHEAD,
                        (MAX_FRAMES_AHEAD / 2) as i32,
                    ) + margin)
                        .min((MAX_FRAMES_AHEAD / 2) as i32);
                    // Up at once, down a frame a round after a few clean
                    // rounds, so a quiet spell does not drop the margin a
                    // jittery link needs ([`RunAheadHold`]).
                    new_run_ahead = self.enhanced_hold.next(computed, current);
                    self.enhanced_run_ahead_sent = Some(new_run_ahead);
                } else {
                    // A router that has timed no frame yet (a game's first
                    // seconds, a rejoined or new router) only raises it,
                    // from the ack round trips of its own connections.
                    let computed = enhanced_run_ahead(
                        self.connection_latency(),
                        min_fps,
                        ENHANCED_MIN_RUN_AHEAD,
                        (MAX_FRAMES_AHEAD / 2) as i32,
                    );
                    new_run_ahead = computed.max(current);
                    self.enhanced_run_ahead_sent = Some(new_run_ahead);
                }
            }

            // Enhanced: a round that changes nothing sends nothing (retail
            // sends every round, every five seconds).
            if self.profile.is_enhanced() {
                let decision = (new_run_ahead, min_fps, min_fps_player);
                if self.enhanced_last_decision == Some(decision) {
                    self.run_ahead_last_time_sent = cur_time;
                    return;
                }
                self.enhanced_last_decision = Some(decision);
            }

            // At least the old run-ahead past now, so frames whose counts
            // already went out under the old run-ahead get no extra command.
            let floor = self.logic_frame.wrapping_add(old_run_ahead as u32);
            let execution_frame = if (next_execution_frame as u32) > floor {
                next_execution_frame as u32
            } else {
                floor
            };

            let mut msg = self.local_msg(NetCommandBody::RunAhead {
                run_ahead: new_run_ahead as u16,
                frame_rate: min_fps as u8,
            });
            msg.execution_frame = execution_frame;
            let id = msg.id;
            let min_bit = bit(min_fps_player as u32);
            self.send_local_command(&msg.shared(), 0xff ^ min_bit);

            let mut new_min_fps = (min_fps * 11) / 10;
            if new_min_fps == min_fps {
                new_min_fps = min_fps + 1;
            }
            if new_min_fps > 30 {
                new_min_fps = 30;
            }
            // Both copies share one command ID so that frame data copied
            // between players by the disconnect screen stays consistent.
            let mut msg2 = NetCommandMsg::new(NetCommandBody::RunAhead {
                run_ahead: new_run_ahead as u16,
                frame_rate: new_min_fps as u8,
            });
            msg2.player_id = self.local_slot;
            msg2.id = id;
            msg2.execution_frame = execution_frame;
            self.send_local_command(&msg2.shared(), min_bit);
        } else {
            let msg = self.local_msg(NetCommandBody::RunAheadMetrics {
                average_latency: self.metrics_latency(),
                average_fps: self.frame_metrics.average_fps(),
            });
            let router = self.packet_router_slot;
            if let Some(connection) = self
                .connections
                .get_mut(router as usize)
                .and_then(Option::as_mut)
            {
                connection.send_net_command_msg(&msg.shared(), bit(router), &mut self.ids);
            }
        }
        self.run_ahead_last_time_sent = cur_time;
    }

    /// The latency this peer reports for the run-ahead: retail's average,
    /// or under the enhanced profile the round trip plus its jitter
    /// allowance (same field, same units).
    fn metrics_latency(&self) -> f32 {
        if self.profile.is_enhanced() {
            self.frame_metrics.enhanced_latency()
        } else {
            self.frame_metrics.average_latency()
        }
    }

    /// Enhanced: twice the largest latency, in place of retail's sum of the
    /// two largest. Each player's figure times its frame info's whole
    /// delivery (through the router to every other player and the ack
    /// back), so it already spans the relayed path that retail's sum of two
    /// links stands for. Doubled as retail's sum is, so the run-ahead is
    /// one such round trip and the pacer's half of it covers the delivery.
    /// Enhanced, before any frame is timed: [`Self::get_largest_latency`]'s
    /// figure from this router's own ack round trips since the game's
    /// first round ([`Connection::game_round_trip`]). A command between two
    /// other players crosses both their links, so the longest relayed round
    /// trip is the two longest links' round trips together; each is its
    /// smoothed figure plus its deviation, up to 100 ms more. Zero when no
    /// link has been timed.
    fn connection_latency(&self) -> f32 {
        let mut trips: Vec<f32> = self
            .connections
            .iter()
            .flatten()
            .filter_map(Connection::game_round_trip)
            .map(|(srtt, rttvar)| srtt + rttvar.min(100.0))
            .collect();
        trips.sort_unstable_by(|a, b| b.total_cmp(a));
        let relayed: f32 = trips.iter().take(2).sum();
        2.0 * relayed / 1000.0
    }

    fn get_largest_latency(&self) -> f32 {
        2.0 * (0..MAX_SLOTS)
            .filter(|&slot| self.is_player_connected(slot as u32))
            .map(|slot| self.latency_averages[slot])
            .fold(0.0, f32::max)
    }

    /// `getMaximumLatency`: the sum of the two largest latencies.
    fn get_maximum_latency(&self) -> f32 {
        let mut lat1: f32 = 0.0;
        let mut lat2: f32 = 0.0;
        for slot in 0..MAX_SLOTS {
            if self.is_player_connected(slot as u32) {
                let latency = self.latency_averages[slot];
                if latency != 0.0 {
                    if latency > lat1 {
                        lat2 = lat1;
                        lat1 = latency;
                    } else if latency > lat2 {
                        lat2 = latency;
                    }
                }
            }
        }
        lat1 + lat2
    }

    /// `getMinimumFps`: (fps, slot), -1 for both when nobody reported.
    fn get_minimum_fps(&self) -> (i32, i32) {
        let mut min_fps = -1;
        let mut min_fps_player = -1;
        for slot in 0..MAX_SLOTS {
            if self.connections[slot].is_some() || slot as u32 == self.local_slot {
                let fps = self.fps_averages[slot];
                if fps != -1 && (min_fps == -1 || fps < min_fps) {
                    min_fps = fps;
                    min_fps_player = slot as i32;
                }
            }
        }
        (min_fps, min_fps_player)
    }

    /// `getMinimumCushion`, as the `UnsignedInt` retail returns (so "no
    /// cushion yet" is `u32::MAX`).
    pub fn get_minimum_cushion(&self) -> u32 {
        self.frame_metrics.minimum_cushion() as u32
    }

    /// `processFrameTick`: sends our command count for `frame`.
    pub fn process_frame_tick(&mut self, frame: u32) {
        let local = self.local_slot;
        let Some(data) = self.frame_data.get(local as usize).and_then(Option::as_ref) else {
            return;
        };
        if data.is_quitting() {
            return;
        }
        let command_count = data.command_count(frame) as u16;
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count });
        msg.execution_frame = frame;
        msg.id = self.next_id();
        msg.player_id = local;
        let (now, fps) = (self.now, self.display_fps);
        self.frame_metrics.do_per_frame_metrics(frame, now, fps);
        self.send_local_command(&msg.shared(), !bit(local));
        self.last_frame_ticked = self.last_frame_ticked.max(frame);
    }

    /// Port addition: the latest frame we sent our command count for.
    pub fn last_frame_ticked(&self) -> u32 {
        self.last_frame_ticked
    }

    /// `sendLocalGameMessage`.
    pub fn send_local_game_message(&mut self, message: &GameMessage, frame: u32) {
        let current_id = self.next_id();
        let mut msg = NetCommandMsg::game_command(message.clone());
        msg.execution_frame = frame;
        msg.player_id = self.local_slot;
        msg.id = current_id;
        self.send_local_command(&msg.shared(), 0xff);
    }

    /// `sendLocalCommand`: a local command to everyone in `relay`, via the
    /// packet router (which is us, or the connection to it). Commands we
    /// send through a remote router stay pending until it confirms every
    /// recipient has them.
    pub fn send_local_command(&mut self, msg: &SharedCommand, relay: u8) {
        let router = self.packet_router_slot;
        if command_requires_direct_send(msg)
            || router as usize >= MAX_SLOTS
            || self.connections[router as usize].is_none()
        {
            self.send_local_command_direct(msg, relay);
            return;
        }
        let local = self.local_slot;
        if relay & bit(local) != 0 {
            if let Some(data) = self.frame_data_mut(local) {
                data.add_net_command_msg(msg.clone());
            }
        }
        if local == router {
            for slot in 0..MAX_SLOTS as u32 {
                if self.live_connection(slot) && relay & bit(slot) != 0 {
                    if let Some(connection) = self.connections[slot as usize].as_mut() {
                        connection.send_net_command_msg(msg, bit(slot), &mut self.ids);
                    }
                }
            }
        } else {
            let temp_relay = relay & !bit(local);
            if self.mesh && msg.command_type().is_synchronized() {
                self.send_mesh_command(msg, temp_relay);
                return;
            }
            if let Some(connection) = self.connections[router as usize].as_mut() {
                connection.send_net_command_msg(msg, temp_relay, &mut self.ids);
            }
            if command_requires_ack(msg) {
                self.pending_commands
                    .add_message_with_relay(msg.clone(), temp_relay);
            }
        }
    }

    /// Port addition (the Enhanced mesh): a synchronised local command
    /// straight to each live player in `relay` (the router too), relay
    /// `bit(player)`, so it crosses one link. Frame completion counts each
    /// sender's commands against its own `FrameInfo`, and a copy that
    /// arrives twice is dropped by `(player, id)`, so the path never
    /// matters to lockstep. Each direct copy is owed until its player acks
    /// it, straight or through the router; one left unacked also goes
    /// through the router ([`ConnectionCore::hedge_direct_commands`]). A
    /// peer whose direct path is dead, and a leave (nobody is left to hedge
    /// it after), go through the router at once, in the router's own copy.
    fn send_mesh_command(&mut self, msg: &SharedCommand, relay: u8) {
        let router = self.packet_router_slot;
        let router_live = (router as usize) < MAX_SLOTS && self.live_connection(router);
        let now = self.now as i32;
        let mut sent: u8 = 0;
        let mut routed: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) == 0 || !self.live_connection(slot) || slot == router {
                continue;
            }
            // A peer the direct path has been dead to goes through the
            // router, with a direct probe now and then to find it healed.
            if router_live && self.mesh_routed & bit(slot) != 0 {
                routed |= bit(slot);
                if now.wrapping_sub(self.mesh_probe_at[slot as usize]) < MESH_PROBE_MS {
                    continue;
                }
                self.mesh_probe_at[slot as usize] = now;
            }
            if let Some(connection) = self.connections[slot as usize].as_mut() {
                connection.send_net_command_msg(msg, bit(slot), &mut self.ids);
                sent |= bit(slot);
            }
        }
        let leave = msg.command_type() == NetCommandType::PlayerLeave;
        if leave && router_live {
            routed |= sent;
        }
        if !router_live {
            routed = 0;
        }
        // The router's copy: for the router itself, and relayed by it to
        // the routed peers.
        let router_mask = (relay & bit(router) & if router_live { 0xff } else { 0 }) | routed;
        if router_mask != 0 {
            if let Some(connection) = self.connections[router as usize].as_mut() {
                connection.send_net_command_msg(msg, router_mask, &mut self.ids);
            }
        }
        if !command_requires_ack(msg) {
            return;
        }
        if routed != 0 {
            // As in the star: pending until the router's stage 2, and sent
            // again through a new router if this one leaves.
            self.pending_commands
                .add_message_with_relay(msg.clone(), routed);
            if msg.command_type() == NetCommandType::FrameInfo {
                let frame = msg.execution_frame;
                self.mesh_routed_frames[(frame % MAX_FRAMES_AHEAD) as usize] = frame;
            }
        }
        // Our own leave: everything still unacked goes through the router
        // too, as our last frames must reach everyone before we go.
        if leave && msg.player_id == self.local_slot {
            self.hedge_unacked(true);
        }
    }

    /// The mesh: how long a peer's direct path may go without any direct
    /// ack, with a copy unacked as long, before new commands to it go
    /// through the router.
    fn mesh_dead_after(hedge_after: i32) -> i32 {
        (4 * hedge_after).max(MESH_DEAD_MIN_MS)
    }

    /// Port addition (the Enhanced mesh), each network update: a direct
    /// copy of one of our synchronised commands unacked past its pair's
    /// [`Connection::hedge_after`] also goes through the router, once, to
    /// the players whose copies are overdue. A stateless hedge: the router
    /// relays it reliably, the direct copy stays owed until an ack naming
    /// its player, and a hedge that went missing is sent again after twice
    /// the wait, then four times, up to [`MESH_HEDGE_RETRY_MS`].
    fn hedge_direct_commands(&mut self) {
        self.hedge_unacked(false);
    }

    /// [`ConnectionCore::hedge_direct_commands`]; `all` hedges every
    /// unacked direct copy at once, overdue or not (a quit, after which
    /// nobody is left to hedge).
    fn hedge_unacked(&mut self, all: bool) {
        if !self.mesh {
            return;
        }
        let local = self.local_slot;
        let router = self.packet_router_slot;
        if local == router || router as usize >= MAX_SLOTS || !self.live_connection(router) {
            return;
        }
        let now = self.now as i32;
        // command id -> (command, overdue mask)
        let mut overdue: BTreeMap<u16, (SharedCommand, u8)> = BTreeMap::new();
        let mut dead: u8 = 0;
        for slot in 0..MAX_SLOTS as u32 {
            if slot == local || slot == router || !self.live_connection(slot) {
                continue;
            }
            let last_ack = self.mesh_direct_ack_at[slot as usize];
            let Some(connection) = self.connections[slot as usize].as_mut() else {
                continue;
            };
            let after = connection.hedge_after();
            let dead_after = Self::mesh_dead_after(after);
            for node in connection.queue_nodes_mut() {
                let msg = &node.command;
                if msg.player_id != local
                    || !msg.command_type().is_synchronized()
                    || !command_requires_ack(msg)
                    || (node.time_first_sent == -1 && !all)
                {
                    continue;
                }
                let age = now.wrapping_sub(node.time_first_sent);
                if node.time_first_sent != -1
                    && age > dead_after
                    && now.wrapping_sub(last_ack) > dead_after
                {
                    dead |= bit(slot);
                }
                let due = all
                    || (age > after
                        && (node.hedges == 0 || {
                            let wait = (after << node.hedges.min(4)).min(MESH_HEDGE_RETRY_MS);
                            now.wrapping_sub(node.hedged_at) > wait
                        }));
                if !due {
                    continue;
                }
                node.hedged_at = now;
                node.hedges = node.hedges.saturating_add(1);
                overdue.entry(msg.id).or_insert_with(|| (msg.clone(), 0)).1 |= bit(slot);
            }
        }
        if !all {
            self.mesh_routed |= dead;
        }
        if let Some(connection) = self.connections[router as usize].as_mut() {
            for (_, (msg, mask)) in overdue {
                connection.send_once(&msg, mask);
            }
        }
    }

    /// `sendLocalCommandDirect`: straight to each player in `relay`.
    pub fn send_local_command_direct(&mut self, msg: &SharedCommand, relay: u8) {
        let local = self.local_slot;
        if relay & bit(local) != 0 && msg.command_type().is_synchronized() {
            if let Some(data) = self.frame_data_mut(local) {
                data.add_net_command_msg(msg.clone());
            }
        }
        for slot in 0..MAX_SLOTS as u32 {
            if relay & bit(slot) != 0 && self.live_connection(slot) {
                if let Some(connection) = self.connections[slot as usize].as_mut() {
                    connection.send_net_command_msg(msg, bit(slot), &mut self.ids);
                }
            }
        }
    }

    /// The frame-data half of `ConnectionManager::allCommandsReady`. A
    /// player who sent more commands than they announced has the frame
    /// cleared and is asked to resend it.
    fn all_commands_ready(&mut self, frame: u32, just_testing: bool) -> bool {
        let mut retval = true;
        let mut frame_ret_val = None;
        let mut slot = 0;
        self.waiting_for = None;
        while slot < MAX_SLOTS && retval {
            if let Some(data) = self.frame_data[slot].as_mut() {
                if !data.is_quitting() {
                    let result = data.all_commands_ready(frame, !just_testing);
                    frame_ret_val = Some(result);
                    match result {
                        FrameDataReturnType::NotReady => {
                            retval = false;
                            self.waiting_for = Some((slot as u32, false));
                        }
                        FrameDataReturnType::Resend => {
                            self.request_frame_data_resend(slot as u32, frame);
                            retval = false;
                            self.waiting_for = Some((slot as u32, true));
                        }
                        FrameDataReturnType::Ready => {}
                    }
                }
            }
            slot += 1;
        }
        if frame_ret_val == Some(FrameDataReturnType::Resend) {
            let local = self.local_slot as usize;
            for (slot, data) in self.frame_data.iter_mut().enumerate() {
                if slot != local {
                    if let Some(data) = data.as_mut() {
                        data.reset_frame(frame, false);
                    }
                }
            }
        }
        retval
    }

    /// `getFrameCommandList`: every player's commands for `frame` in
    /// slot order, merged into one list sorted by command type, then
    /// player, then command ID. Also releases the frame `FRAMES_TO_KEEP`
    /// back, which was kept for resends.
    pub fn get_frame_command_list(&mut self, frame: u32) -> NetCommandList {
        let mut list = NetCommandList::new();
        for data in self.frame_data.iter_mut().flatten() {
            if let Some(frame_list) = data.frame_command_list(frame) {
                list.append_list(frame_list);
            }
            if frame > FRAMES_TO_KEEP {
                data.reset_frame(frame - FRAMES_TO_KEEP, true);
            }
        }
        list
    }

    /// `setFrameGrouping`: the router sends twice as often.
    pub fn set_frame_grouping(&mut self, mut frame_grouping: i32) {
        if self.local_slot == self.packet_router_slot {
            frame_grouping /= 2;
        }
        for connection in self.connections.iter_mut().flatten() {
            connection.set_frame_grouping(frame_grouping);
        }
    }

    /// `doKeepAlive`: one keep-alive per connection per second, slot by
    /// slot.
    fn do_keep_alive(&mut self) {
        let cur_time = self.now as i32;
        if self.keep_alive_start_time == 0 {
            self.keep_alive_start_time = cur_time;
            return;
        }
        let num_seconds = cur_time.wrapping_sub(self.keep_alive_start_time) / 1000;
        while (self.keep_alive_next_index as i32) <= num_seconds
            && self.keep_alive_next_index < MAX_SLOTS
        {
            let slot = self.keep_alive_next_index;
            if self.connections[slot].is_some() {
                let msg = self.local_msg(NetCommandBody::KeepAlive).shared();
                self.send_local_command_direct(&msg, bit(slot as u32));
            }
            self.keep_alive_next_index += 1;
        }
        if self.keep_alive_next_index == MAX_SLOTS {
            self.keep_alive_next_index = 0;
            self.keep_alive_start_time = cur_time;
        }
    }

    /// `disconnectPlayer`: drops a player's connection and frame data
    /// (unless they are still flushing a leave), moves the packet router
    /// down the fallback plan if it was them, and takes them out of the
    /// plan.
    pub fn disconnect_player(&mut self, slot: u32) -> PlayerLeaveCode {
        let mut retval = PlayerLeaveCode::Client;
        if slot as usize >= MAX_SLOTS {
            return PlayerLeaveCode::Unknown;
        }
        let index = slot as usize;
        if self.last_frame_in_game[index] == 0 {
            self.last_frame_in_game[index] = self.logic_frame;
            self.events.push(NetEvent::SlotLastFrameInGame {
                slot,
                frame: self.logic_frame,
            });
        }

        let name = self.get_player_name(slot);
        if !name.is_empty() && self.connections[index].is_some() {
            self.events.push(NetEvent::PlayerLeftGame { slot, name });
        }

        if self.frame_data[index]
            .as_ref()
            .is_some_and(|data| !data.is_quitting())
        {
            self.frame_data[index] = None;
        }
        if self.connections[index]
            .as_ref()
            .is_some_and(|c| !c.is_quitting())
        {
            self.connections[index] = None;
        }
        // Port addition: the player is gone however it went.
        self.deferred_leave[index] = None;

        if self.leave_packet_router_plan(slot) {
            retval = PlayerLeaveCode::PacketRouter;
        }
        if self.local_slot == slot {
            retval = PlayerLeaveCode::Local;
        }
        retval
    }

    /// The packet-router half of `disconnectPlayer`: if `slot` routes,
    /// the next in the fallback plan takes over; then `slot` leaves the
    /// plan. Returns whether `slot` was the router.
    fn leave_packet_router_plan(&mut self, slot: u32) -> bool {
        let mut was_router = false;
        if slot == self.packet_router_slot {
            let mut fallback = 0;
            while fallback < MAX_SLOTS - 1 && self.packet_router_fallback[fallback] != slot {
                fallback += 1;
            }
            fallback += 1;
            // Retail reads one past the array when the router was last.
            self.packet_router_slot = self
                .packet_router_fallback
                .get(fallback)
                .copied()
                .unwrap_or(NO_SLOT);
            was_router = true;
        }

        let mut fallback = 0;
        while fallback < MAX_SLOTS && self.packet_router_fallback[fallback] != slot {
            fallback += 1;
        }
        for i in fallback..MAX_SLOTS - 1 {
            self.packet_router_fallback[i] = self.packet_router_fallback[i + 1];
        }
        self.packet_router_fallback[MAX_SLOTS - 1] = NO_SLOT;
        was_router
    }

    /// Port addition ([`NetProfile::Enhanced`]): `slot` quit abruptly
    /// (`quitGame`'s `DisconnectPlayer` about itself), having sent its
    /// command counts up to `last_frame`.
    ///
    /// Retail drops the player's frame data on the spot
    /// (`DisconnectManager::processDisconnectPlayer`), so a survivor that
    /// is behind loses the commands the player sent for frames the
    /// survivors ahead have already executed with them: a desync. Here
    /// every survivor keeps requiring the player's commands up to
    /// `last_frame` (they are in flight or being resent by its quitting
    /// connections) and drops the player on the first frame after it
    /// ([`ConnectionManager::update`]), so all of them execute the same
    /// commands. The packet router hands over at once, as retail's does,
    /// so the survivors' commands keep moving.
    pub fn defer_leave(&mut self, slot: u32, last_frame: u32) {
        let index = slot as usize;
        if index >= MAX_SLOTS
            || slot == self.local_slot
            || !self.live_connection(slot)
            || self.deferred_leave[index].is_some()
        {
            return;
        }
        self.deferred_leave[index] = Some(last_frame);
        if self.leave_packet_router_plan(slot) {
            self.resend_pending_commands();
        }
    }

    /// Port addition: the last frame a quitting player's `DisconnectPlayer`
    /// named ([`ConnectionCore::defer_leave`]), while its leave is pending.
    pub fn deferred_leave_frame(&self, slot: u32) -> Option<u32> {
        self.deferred_leave.get(slot as usize).copied().flatten()
    }

    /// Port addition: the deferred leaves due on this logic frame (the
    /// frame after the player's last).
    fn due_deferred_leaves(&self) -> Vec<u32> {
        (0..MAX_SLOTS as u32)
            .filter(|&slot| {
                self.deferred_leave[slot as usize].is_some_and(|last| self.logic_frame > last)
            })
            .collect()
    }

    /// Port addition: a deferred leave falls due. As
    /// `processPlayerLeave` treats a remote leaver: the frame data is kept
    /// `FRAMES_TO_KEEP` more frames, for resends to survivors who are
    /// behind, but no longer waited for; the connection stops taking
    /// commands. Our queue to the player goes: it quit and will never ack.
    fn finish_deferred_leave(&mut self, slot: u32) {
        let now = self.now;
        let quit_frame = self.logic_frame + FRAMES_TO_KEEP + 1;
        if let Some(connection) = self.connection_mut(slot) {
            connection.clear_queue();
            connection.set_quitting(now);
        }
        if let Some(data) = self.frame_data_mut(slot) {
            if !data.is_quitting() {
                data.set_quit_frame(quit_frame);
            }
        }
    }

    /// `disconnectLocalPlayer`.
    pub fn disconnect_local_player(&mut self) {
        for slot in 0..MAX_SLOTS as u32 {
            if slot != self.local_slot {
                self.disconnect_player(slot);
            }
        }
    }

    /// `flushConnections`: sends everything queued right now.
    pub fn flush_connections(&mut self) {
        let now = self.now;
        if let Some(transport) = self.transport.as_mut() {
            for connection in self.connections.iter_mut().flatten() {
                connection.do_send(transport, now);
            }
            transport.do_send();
        }
    }

    /// `resendPendingCommands`: after the router changes.
    pub fn resend_pending_commands(&mut self) {
        let pending: Vec<NetCommandRef> = self.pending_commands.iter().cloned().collect();
        for node in pending {
            self.send_local_command(&node.command, node.relay);
        }
    }

    /// `getLocalPlayerID`.
    pub fn local_player_id(&self) -> u32 {
        self.local_slot
    }

    /// `getPlayerName`.
    pub fn get_player_name(&self, player_num: u32) -> Vec<u16> {
        self.sender_name(player_num)
    }

    /// `getNumPlayers`.
    pub fn get_num_players(&self) -> i32 {
        (0..MAX_SLOTS as u32)
            .filter(|&slot| self.is_player_connected(slot))
            .count() as i32
    }

    /// `parseUserList`: a connection and remote frame data for every other
    /// human slot, local frame data for ours, and the fallback plan in
    /// slot order.
    pub fn parse_user_list(&mut self, game: &GameInfo, local_slot: usize) {
        let mut num_users = 0;
        self.local_slot = NO_SLOT;
        for (i, slot) in game.slots.iter().enumerate() {
            self.last_frame_in_game[i] = slot.last_frame_in_game;
            if !slot.is_human() {
                continue;
            }
            if local_slot == i {
                self.local_slot = i as u32;
                self.local_user.name = slot.name.clone();
            }
            let mut data = if self.local_slot != i as u32 {
                let mut connection = Connection::new();
                connection.set_enhanced(self.profile.is_enhanced());
                connection.set_user(User::new(slot.name.clone(), slot.ip, slot.port));
                self.connections[i] = Some(connection);
                FrameDataManager::new(false)
            } else {
                FrameDataManager::new(true)
            };
            data.init();
            data.reset();
            self.frame_data[i] = Some(data);
            self.packet_router_fallback[num_users] = i as u32;
            num_users += 1;
        }
    }

    /// Keeps the live `GameSlot::lastFrameInGame` in step with the game
    /// info: `VictoryConditions` also sets it when a player is defeated,
    /// and `disconnectPlayer` only sets it while it is still 0. The game
    /// driver calls this whenever it changes the slot's value.
    pub fn set_slot_last_frame_in_game(&mut self, slot: usize, frame: u32) {
        if slot < MAX_SLOTS {
            self.last_frame_in_game[slot] = frame;
        }
    }

    /// The `GameSlot::lastFrameInGame` value the manager reads.
    pub fn slot_last_frame_in_game(&self, slot: usize) -> u32 {
        self.last_frame_in_game.get(slot).copied().unwrap_or(0)
    }

    /// `getPacketArrivalCushion`: the smallest cushion since the last call.
    pub fn get_packet_arrival_cushion(&mut self) -> u32 {
        std::mem::replace(&mut self.smallest_packet_arrival_cushion, u32::MAX)
    }

    /// `sendChat`.
    pub fn send_chat(&mut self, text: Vec<u16>, player_mask: i32, execution_frame: u32) {
        let mut msg = self.local_msg(NetCommandBody::Chat { text, player_mask });
        msg.execution_frame = execution_frame;
        let msg = msg.shared();
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
        self.process_chat(&msg);
    }

    /// `sendDisconnectChat`.
    pub fn send_disconnect_chat(&mut self, text: Vec<u16>) {
        let msg = self
            .local_msg(NetCommandBody::DisconnectChat { text })
            .shared();
        self.send_local_command_direct(&msg, 0xff ^ bit(self.local_slot));
        self.process_disconnect_chat(&msg);
    }

    /// `sendFileAnnounce`. Retail first checks that the file exists and is
    /// not empty, and announces its real path; the caller does that check
    /// here and the portable name is the file's key.
    pub fn send_file_announce(&mut self, portable_filename: Vec<u8>, player_mask: u8) -> u16 {
        let announce_mask = 0xff ^ bit(self.local_slot);
        let mut msg = NetCommandMsg::new(NetCommandBody::FileAnnounce {
            portable_filename: portable_filename.clone(),
            file_id: 0,
            player_mask,
        });
        msg.player_id = self.local_slot;
        msg.id = self.next_id();
        let file_id = self.next_id();
        msg.body = NetCommandBody::FileAnnounce {
            portable_filename,
            file_id,
            player_mask,
        };
        let msg = msg.shared();
        self.process_file_announce(&msg);
        self.send_local_command(&msg, announce_mask);
        file_id
    }

    /// `sendFile`, with the file's bytes passed in (retail reads them, and
    /// compresses Targas only when built with `COMPRESS_TARGAS`).
    pub fn send_file(
        &mut self,
        portable_filename: Vec<u8>,
        data: Vec<u8>,
        player_mask: u8,
        command_id: u16,
    ) {
        let mut msg = NetCommandMsg::new(NetCommandBody::File {
            portable_filename,
            data,
        });
        msg.player_id = self.local_slot;
        msg.id = command_id;
        self.send_local_command(&msg.shared(), player_mask);
    }

    /// `getFileTransferProgress`.
    pub fn get_file_transfer_progress(&self, player_id: u32, portable_filename: &[u8]) -> i32 {
        for (id, name) in &self.file_command_map {
            if name.as_slice() == portable_filename {
                return self
                    .file_progress_map
                    .get(player_id as usize)
                    .and_then(|map| map.get(id))
                    .copied()
                    .unwrap_or(0);
            }
        }
        0
    }

    /// `updateLoadProgress`.
    pub fn update_load_progress(&mut self, progress: u8) {
        let msg = self
            .local_msg(NetCommandBody::Progress {
                percentage: progress,
            })
            .shared();
        self.process_progress(&msg);
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
    }

    /// `loadProgressComplete`.
    ///
    /// Retail asks `DoesCommandRequireACommandID` while the plain
    /// `NetCommandMsg`'s type is still `NETCOMMANDTYPE_UNKNOWN` and sets
    /// `NETCOMMANDTYPE_LOADCOMPLETE` afterwards, so the command goes out
    /// with ID 0 and the generator does not advance. (`sendTimeOutGameStart`
    /// sets its type first and does take an ID.)
    pub fn load_progress_complete(&mut self) {
        let mut msg = NetCommandMsg::new(NetCommandBody::LoadComplete);
        msg.player_id = self.local_slot;
        let msg = msg.shared();
        self.events.push(NetEvent::LoadComplete {
            slot: self.local_slot,
        });
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
    }

    /// `sendTimeOutGameStart`.
    pub fn send_time_out_game_start(&mut self) {
        let msg = self.local_msg(NetCommandBody::TimeoutStart).shared();
        self.events.push(NetEvent::TimeOutGameStart);
        self.send_local_command(&msg, 0xff ^ bit(self.local_slot));
    }

    /// `isPacketRouter`.
    pub fn is_packet_router(&self) -> bool {
        self.local_slot == self.packet_router_slot
    }

    /// `FrameMetrics`, for inspection.
    /// Not in retail: the slot the last `allCommandsReady` was missing
    /// frame data from, and whether it was a resend.
    pub fn waiting_for(&self) -> Option<(u32, bool)> {
        self.waiting_for
    }

    /// Not in retail: every resend to every connection since the game
    /// started, and the transport's totals.
    pub fn totals(&self) -> (u64, crate::transport::TransportTotals) {
        let resends = (0..MAX_SLOTS as u32)
            .filter_map(|slot| self.connection_to(slot))
            .map(|c| c.total_retries())
            .sum();
        let transport = self
            .transport
            .as_ref()
            .map(|t| t.totals())
            .unwrap_or_default();
        (resends, transport)
    }

    pub fn frame_metrics(&self) -> &FrameMetrics {
        &self.frame_metrics
    }

    /// The clock of the last update, in [`NetMillis`].
    pub fn now(&self) -> NetMillis {
        self.now
    }

    /// The logic frame of the last update.
    pub fn logic_frame(&self) -> u32 {
        self.logic_frame
    }

    /// `m_latencyAverages[slot]`: the latency (seconds) the slot last
    /// reported in its `RunAheadMetrics` (the router's own is its own
    /// figure); 0 for a bad slot. Only the packet router collects them.
    pub fn slot_average_latency(&self, slot: u32) -> f32 {
        self.latency_averages
            .get(slot as usize)
            .copied()
            .unwrap_or(0.0)
    }

    /// `getAverageFPS`.
    pub fn get_average_fps(&self) -> i32 {
        self.frame_metrics.average_fps()
    }

    /// `getSlotAverageFPS`: only the router knows other players' rates.
    pub fn get_slot_average_fps(&self, slot: i32) -> i32 {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return -1;
        }
        if self.packet_router_slot != self.local_slot && slot as u32 == self.local_slot {
            return -1;
        }
        self.fps_averages[slot as usize]
    }

    /// `sendFrameDataToPlayer`: every frame from `starting_frame` up to the
    /// current one.
    pub fn send_frame_data_to_player(&mut self, player_id: u32, starting_frame: u32) {
        let mut frame = starting_frame;
        while frame < self.logic_frame {
            self.send_single_frame_to_player(player_id, frame);
            frame += 1;
        }
    }

    /// `sendSingleFrameToPlayer`: other players' commands and counts for
    /// one frame. The age check is unsigned, so before frame
    /// `FRAMES_TO_KEEP` it wraps and nothing is sent, as in retail.
    ///
    /// Port addition: a rejoined process sends nothing for the frames
    /// before its rejoin point ([`ConnectionCore::set_rejoined_from`]).
    pub fn send_single_frame_to_player(&mut self, player_id: u32, frame: u32) {
        if self.logic_frame.wrapping_sub(FRAMES_TO_KEEP) > frame || frame < self.rejoined_from {
            return;
        }
        let relay = bit(player_id);
        for slot in 0..MAX_SLOTS as u32 {
            if slot == player_id {
                continue;
            }
            let Some(data) = self.frame_data[slot as usize].as_ref() else {
                continue;
            };
            let commands: Vec<SharedCommand> = data
                .frame_command_list(frame)
                .map(|list| list.iter().map(|node| node.command.clone()).collect())
                .unwrap_or_default();
            let frame_command_count = data.frame_command_count(frame);
            for command in &commands {
                self.send_local_command_direct(command, relay);
            }
            let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo {
                command_count: frame_command_count as u16,
            });
            msg.execution_frame = frame;
            msg.id = self.next_id();
            msg.player_id = slot;
            self.send_local_command_direct(&msg.shared(), relay);
        }
    }

    /// `getNextPacketRouterSlot`.
    pub fn get_next_packet_router_slot(&self, player_id: u32) -> u32 {
        let mut index = 0;
        while index < MAX_SLOTS - 1 && self.packet_router_fallback[index] != player_id {
            index += 1;
        }
        index += 1;
        self.packet_router_fallback
            .get(index)
            .copied()
            .unwrap_or(NO_SLOT)
    }

    /// `requestFrameDataResend`: asks `player_id` (or the first connected
    /// player when they are gone) to resend `frame`.
    fn request_frame_data_resend(&mut self, mut player_id: u32, frame: u32) {
        let msg = self
            .local_msg(NetCommandBody::FrameResendRequest {
                frame_to_resend: frame,
            })
            .shared();
        if !self.is_player_connected(player_id) {
            player_id = 0;
            while (player_id as usize) < MAX_SLOTS && !self.is_player_connected(player_id) {
                player_id += 1;
            }
        }
        if (player_id as usize) < MAX_SLOTS {
            self.send_local_command_direct(&msg, bit(player_id));
        }
    }
}

impl Default for DisconnectManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DisconnectManager {
    /// `DisconnectManager::DisconnectManager` followed by `init`.
    pub fn new() -> Self {
        let mut manager = Self {
            last_frame: 0,
            last_frame_time: 0,
            disconnect_state: DisconnectState::ScreenOff,
            current_packet_router_index: 0,
            last_keep_alive_send_time: 0,
            player_timeouts: [0; MAX_SLOTS - 1],
            packet_router_timeout: 0,
            player_votes: [[DisconnectVote::default(); MAX_SLOTS]; MAX_SLOTS],
            disconnect_frames: [0; MAX_SLOTS],
            disconnect_frames_received: [false; MAX_SLOTS],
            have_notified_other_players_of_current_frame: false,
            time_of_disconnect_screen_on: 0,
            pings_sent: 0,
            pings_received: 0,
            ping_frame: 0,
        };
        manager.init();
        manager
    }

    /// `DisconnectManager::init`.
    pub fn init(&mut self) {
        self.last_frame = 0;
        self.last_frame_time = -1;
        self.last_keep_alive_send_time = -1;
        self.disconnect_state = DisconnectState::ScreenOff;
        self.current_packet_router_index = 0;
        self.time_of_disconnect_screen_on = 0;
        self.player_votes = [[DisconnectVote::default(); MAX_SLOTS]; MAX_SLOTS];
        self.disconnect_frames = [0; MAX_SLOTS];
        self.disconnect_frames_received = [false; MAX_SLOTS];
        self.ping_frame = 0;
        self.pings_sent = 0;
        self.pings_received = 0;
    }

    /// The disconnect screen's state.
    pub fn state(&self) -> DisconnectState {
        self.disconnect_state
    }

    /// `m_lastFrameTime`: when the logic frame last changed (-1 before the
    /// first update), in [`NetMillis`].
    pub fn last_frame_time(&self) -> i32 {
        self.last_frame_time
    }

    /// `getPingFrame`.
    pub fn ping_frame(&self) -> u32 {
        self.ping_frame
    }

    /// `getPingsSent`.
    pub fn pings_sent(&self) -> i32 {
        self.pings_sent
    }

    /// `getPingsRecieved`.
    pub fn pings_received(&self) -> i32 {
        self.pings_received
    }

    /// `DisconnectManager::update`: after `NetworkDisconnectTime` stuck on
    /// one frame the disconnect screen comes up and keep-alives go out;
    /// while it is up, timeouts and votes are checked. The GameSpy ping
    /// requests are not ported.
    fn update(&mut self, cm: &mut ConnectionCore) {
        let now = cm.now as i32;
        if self.last_frame_time == -1 {
            self.last_frame_time = now;
        }
        // Port addition: a rejoining player cannot time out.
        for slot in 0..MAX_SLOTS as i32 {
            if cm.rejoining & bit(slot as u32) != 0 {
                let position = translated_slot_position(slot, cm.local_slot as i32);
                if position != -1 {
                    self.reset_player_timeout(position, cm);
                }
                let index = slot as usize;
                self.disconnect_frames[index] = 0;
                self.disconnect_frames_received[index] = false;
            }
        }
        if cm.logic_frame == self.last_frame {
            if now.wrapping_sub(self.last_frame_time) > cm.disconnect_time() {
                if self.disconnect_state == DisconnectState::ScreenOff {
                    self.turn_on_screen(cm);
                }
                self.send_keep_alive(cm);
            }
        } else {
            self.next_frame(cm.logic_frame, cm);
        }
        if self.disconnect_state != DisconnectState::ScreenOff {
            self.update_disconnect_status(cm);
            // Retail restarts the ping round here whether or not
            // `ThePinger` exists; only the GameSpy ping requests and
            // responses are not ported, so both counters stay 0.
            if self.ping_frame < cm.logic_frame && now.wrapping_sub(self.last_frame_time) > 10000 {
                self.ping_frame = cm.logic_frame;
                self.pings_sent = 0;
                self.pings_received = 0;
            }
        }
    }

    /// `updateDisconnectStatus`.
    fn update_disconnect_status(&mut self, cm: &mut ConnectionCore) {
        let local = cm.local_slot as i32;
        for i in 0..MAX_SLOTS as i32 {
            if !cm.is_player_connected(i as u32) {
                continue;
            }
            let slot = translated_slot_position(i, local);
            if slot == -1 {
                continue;
            }
            let cur_time = cm.now as i32;
            let timeout = cm.timing.player_timeout_time;
            let mut new_time =
                timeout.wrapping_sub(cur_time.wrapping_sub(self.player_timeouts[slot as usize]));

            if !self.have_notified_other_players_of_current_frame {
                if new_time < timeout / 3 || self.is_player_voted_out(slot, cm) {
                    let frame = cm.logic_frame;
                    self.notify_others_of_current_frame(cm, frame);
                    self.have_notified_other_players_of_current_frame = true;
                }
                if self.time_of_disconnect_screen_on != 0
                    && cur_time.wrapping_sub(self.time_of_disconnect_screen_on)
                        > cm.disconnect_screen_notify_time()
                {
                    let frame = cm.logic_frame;
                    self.notify_others_of_current_frame(cm, frame);
                    self.have_notified_other_players_of_current_frame = true;
                }
            }

            if new_time < 0 || self.is_player_voted_out(slot, cm) {
                new_time = 0;
                if self.all_on_same_frame(cm) && self.is_local_player_next_packet_router(cm) {
                    self.send_disconnect_command(i, cm);
                    self.disconnect_player(i, cm);
                    self.send_player_destruct(i, cm);
                }
            }
            cm.events.push(NetEvent::DisconnectPlayerTimeout {
                position: slot,
                time_left: new_time,
            });
        }
    }

    /// `processDisconnectCommand`.
    fn process_disconnect_command(&mut self, msg: &NetCommandMsg, cm: &mut ConnectionCore) {
        match &msg.body {
            NetCommandBody::DisconnectKeepAlive => {
                let slot = translated_slot_position(msg.player_id as i32, cm.local_slot as i32);
                if slot != -1 {
                    self.reset_player_timeout(slot, cm);
                }
            }
            NetCommandBody::DisconnectPlayer {
                disconnect_slot,
                disconnect_frame,
            } => {
                // Port addition: an enhanced `quitGame` names its last
                // frame; retail sends 0 there and drops the player now.
                let slot = u32::from(*disconnect_slot);
                if cm.profile.is_enhanced() && msg.player_id == slot && *disconnect_frame != 0 {
                    // Port addition: the packet router passes a quit on,
                    // so a player the quitter cannot reach straight (who
                    // would wait on its frames, with nobody to time it out)
                    // learns of it too. A second copy changes nothing.
                    if cm.local_slot == cm.packet_router_slot {
                        let others = !(bit(cm.local_slot) | bit(slot));
                        let shared = msg.clone().shared();
                        for other in 0..MAX_SLOTS as u32 {
                            if others & bit(other) != 0 && cm.live_connection(other) {
                                if let Some(connection) = cm.connections[other as usize].as_mut() {
                                    connection.send_net_command_msg(
                                        &shared,
                                        bit(other),
                                        &mut cm.ids,
                                    );
                                }
                            }
                        }
                    }
                    cm.defer_leave(slot, *disconnect_frame);
                } else {
                    self.disconnect_player(i32::from(*disconnect_slot), cm);
                }
            }
            NetCommandBody::PacketRouterQuery => {
                if cm.packet_router_slot == cm.local_slot {
                    let ack = cm.local_msg(NetCommandBody::PacketRouterAck).shared();
                    cm.send_local_command_direct(&ack, bit(msg.player_id));
                }
            }
            NetCommandBody::PacketRouterAck => {
                if cm.packet_router_slot == msg.player_id {
                    self.packet_router_timeout = cm.now as i32;
                    let current = cm.packet_router_slot;
                    let mut index = 0;
                    while index < MAX_SLOTS as i32
                        && current != cm.get_packet_router_fallback_slot(index)
                    {
                        index += 1;
                    }
                    cm.resend_pending_commands();
                    self.current_packet_router_index = index as u32;
                    // Retail turns the state on so that the next
                    // `allCommandsReady` sets up the next frame. Port
                    // addition: under Enhanced the ack also comes
                    // unsolicited from a rejoined router
                    // (`announce_rejoined_router`), which leaves a screen
                    // that is off alone.
                    if !(cm.profile.is_enhanced()
                        && self.disconnect_state == DisconnectState::ScreenOff)
                    {
                        self.disconnect_state = DisconnectState::ScreenOn;
                    }
                }
            }
            NetCommandBody::DisconnectVote { slot, vote_frame } => {
                let trans = translated_slot_position(msg.player_id as i32, cm.local_slot as i32);
                if !self.is_player_in_game(trans, cm) {
                    return;
                }
                self.apply_disconnect_vote(i32::from(*slot), *vote_frame, msg.player_id as i32, cm);
            }
            NetCommandBody::DisconnectFrame { disconnect_frame } => {
                self.process_disconnect_frame(msg.player_id, *disconnect_frame, cm);
            }
            NetCommandBody::DisconnectScreenOff { new_frame } => {
                let player_id = msg.player_id as usize;
                if player_id >= MAX_SLOTS {
                    return;
                }
                if *new_frame >= self.disconnect_frames[player_id] {
                    self.disconnect_frames_received[player_id] = false;
                    self.disconnect_frames[player_id] = *new_frame;
                    self.reset_players_votes(player_id as i32, *new_frame, cm);
                }
            }
            _ => {}
        }
    }

    /// `processDisconnectFrame`: a player's stuck frame. Whoever is ahead
    /// sends the frames in between to whoever is behind.
    fn process_disconnect_frame(
        &mut self,
        player_id: u32,
        disconnect_frame: u32,
        cm: &mut ConnectionCore,
    ) {
        let player = player_id as usize;
        if player >= MAX_SLOTS || self.disconnect_frames[player] >= disconnect_frame {
            return;
        }
        self.reset_players_votes(player as i32, disconnect_frame.wrapping_sub(1), cm);
        self.disconnect_frames[player] = disconnect_frame;
        self.disconnect_frames_received[player] = true;

        let local = cm.local_slot;
        let local_index = local as usize;
        if player_id == local {
            for i in 0..MAX_SLOTS {
                if i == player {
                    continue;
                }
                let trans = translated_slot_position(i as i32, local as i32);
                if self.is_player_in_game(trans, cm)
                    && self.disconnect_frames[i] < self.disconnect_frames[player]
                    && self.disconnect_frames_received[i]
                {
                    let start = self.disconnect_frames[i];
                    cm.send_frame_data_to_player(i as u32, start);
                }
            }
        } else if local_index < MAX_SLOTS
            && self.disconnect_frames[player] < self.disconnect_frames[local_index]
            && self.disconnect_frames_received[player]
        {
            let start = self.disconnect_frames[player];
            cm.send_frame_data_to_player(player_id, start);
        }
    }

    /// `applyDisconnectVote`.
    fn apply_disconnect_vote(
        &mut self,
        slot: i32,
        frame: u32,
        from_slot: i32,
        cm: &mut ConnectionCore,
    ) {
        if !(0..MAX_SLOTS as i32).contains(&slot) || !(0..MAX_SLOTS as i32).contains(&from_slot) {
            return;
        }
        self.player_votes[slot as usize][from_slot as usize] = DisconnectVote { vote: true, frame };
        let votes = self.count_votes_for_player(slot, cm);
        let trans = translated_slot_position(slot, cm.local_slot as i32);
        if trans != -1 {
            cm.events.push(NetEvent::DisconnectVotes {
                position: trans,
                votes,
            });
        }
    }

    /// `nextFrame`.
    fn next_frame(&mut self, frame: u32, cm: &mut ConnectionCore) {
        self.last_frame = frame;
        self.last_frame_time = cm.now as i32;
        self.reset_player_timeouts(cm);
    }

    /// `DisconnectManager::allCommandsReady`: the frame can go ahead, so
    /// the screen comes down and everyone hears which frame we move to.
    fn all_commands_ready(&mut self, frame: u32, cm: &mut ConnectionCore, _wait: bool) {
        if self.disconnect_state != DisconnectState::ScreenOff {
            cm.events.push(NetEvent::DisconnectScreenOff);
            self.disconnect_state = DisconnectState::ScreenOff;
            self.notify_others_of_new_frame(cm, frame);
            let local = cm.local_slot as usize;
            if local < MAX_SLOTS {
                for votes in &mut self.player_votes {
                    votes[local].vote = false;
                }
            }
            self.time_of_disconnect_screen_on = 0;
        }
    }

    /// `allowedToContinue`.
    pub fn allowed_to_continue(&self) -> bool {
        self.disconnect_state == DisconnectState::ScreenOff
    }

    /// `sendKeepAlive`: at most every half second.
    fn send_keep_alive(&mut self, cm: &mut ConnectionCore) {
        let cur_time = cm.now as i32;
        if cur_time.wrapping_sub(self.last_keep_alive_send_time) > 500
            || self.last_keep_alive_send_time == -1
        {
            let msg = cm.local_msg(NetCommandBody::DisconnectKeepAlive).shared();
            let relay = 0xff ^ bit(msg.player_id);
            cm.send_local_command_direct(&msg, relay);
            self.last_keep_alive_send_time = cur_time;
        }
    }

    /// `populateDisconnectScreen`.
    fn populate_disconnect_screen(&mut self, cm: &mut ConnectionCore) {
        for i in 0..MAX_SLOTS as i32 {
            let name = cm.get_player_name(i as u32);
            let slot = translated_slot_position(i, cm.local_slot as i32);
            if slot != -1 {
                cm.events.push(NetEvent::DisconnectPlayerName {
                    position: slot,
                    name,
                });
                let votes = self.count_votes_for_player(i, cm);
                cm.events.push(NetEvent::DisconnectVotes {
                    position: slot,
                    votes,
                });
            }
        }
    }

    /// `resetPlayerTimeouts`.
    fn reset_player_timeouts(&mut self, cm: &ConnectionCore) {
        for i in 0..MAX_SLOTS as i32 {
            let slot = translated_slot_position(i, cm.local_slot as i32);
            if slot != -1 {
                self.reset_player_timeout(slot, cm);
            }
        }
    }

    /// `resetPlayerTimeout`.
    fn reset_player_timeout(&mut self, slot: i32, cm: &ConnectionCore) {
        if let Some(timeout) = self.player_timeouts.get_mut(slot as usize) {
            *timeout = cm.now as i32;
        }
    }

    /// `turnOnScreen`.
    fn turn_on_screen(&mut self, cm: &mut ConnectionCore) {
        cm.events.push(NetEvent::DisconnectScreenOn);
        self.disconnect_state = DisconnectState::ScreenOn;
        self.last_keep_alive_send_time = -1;
        self.populate_disconnect_screen(cm);
        self.reset_player_timeouts(cm);
        self.have_notified_other_players_of_current_frame = false;
        self.time_of_disconnect_screen_on = cm.now as i32;
    }

    /// `DisconnectManager::disconnectPlayer`.
    fn disconnect_player(&mut self, slot: i32, cm: &mut ConnectionCore) {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return;
        }
        cm.events
            .push(NetEvent::SlotDisconnected { slot: slot as u32 });
        let trans = translated_slot_position(slot, cm.local_slot as i32);
        if trans != -1 {
            let name = cm.get_player_name(slot as u32);
            cm.events.push(NetEvent::DisconnectPlayerRemoved {
                position: trans,
                slot: slot as u32,
                name,
            });
            if cm.disconnect_player(slot as u32) == PlayerLeaveCode::PacketRouter {
                cm.resend_pending_commands();
            }
        }
    }

    /// `sendDisconnectCommand`.
    fn send_disconnect_command(&mut self, slot: i32, cm: &mut ConnectionCore) {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return;
        }
        let disconnect_frame = self.get_max_disconnect_frame();
        let msg = cm
            .local_msg(NetCommandBody::DisconnectPlayer {
                disconnect_slot: slot as u8,
                disconnect_frame,
            })
            .shared();
        cm.send_local_command(&msg, 0xff);
    }

    /// `sendVoteCommand`.
    fn send_vote_command(&mut self, slot: i32, cm: &mut ConnectionCore) {
        let msg = cm
            .local_msg(NetCommandBody::DisconnectVote {
                slot: slot as u8,
                vote_frame: cm.logic_frame,
            })
            .shared();
        cm.send_local_command_direct(&msg, !bit(cm.local_slot));
    }

    /// `voteForPlayerDisconnect`: `slot` is a disconnect menu position.
    fn vote_for_player_disconnect(&mut self, slot: i32, cm: &mut ConnectionCore) {
        let local = cm.local_slot as i32;
        let trans = untranslated_slot_position(slot, local);
        if !(0..MAX_SLOTS as i32).contains(&trans) || !(0..MAX_SLOTS as i32).contains(&local) {
            return;
        }
        if !self.player_votes[trans as usize][local as usize].vote {
            self.player_votes[trans as usize][local as usize].vote = true;
            self.send_vote_command(trans, cm);
            let frame = cm.logic_frame;
            self.apply_disconnect_vote(trans, frame, local, cm);
        }
    }

    /// `allOnSameFrame`.
    fn all_on_same_frame(&self, cm: &ConnectionCore) -> bool {
        let local = cm.local_slot as i32;
        let local_frame = self
            .disconnect_frames
            .get(local as usize)
            .copied()
            .unwrap_or(0);
        let mut retval = true;
        let mut i = 0;
        while i < MAX_SLOTS && retval {
            let trans = translated_slot_position(i as i32, local);
            if trans != -1 && cm.is_player_connected(i as u32) && self.is_player_in_game(trans, cm)
            {
                if !self.disconnect_frames_received[i] {
                    retval = false;
                }
                if self.disconnect_frames_received[i] && local_frame != self.disconnect_frames[i] {
                    retval = false;
                }
            }
            i += 1;
        }
        retval
    }

    /// `isLocalPlayerNextPacketRouter`: skipping timed-out or voted-out
    /// players down the fallback plan.
    fn is_local_player_next_packet_router(&self, cm: &ConnectionCore) -> bool {
        let local = cm.local_slot;
        let mut router = cm.packet_router_slot;
        let mut trans = translated_slot_position(router as i32, local as i32);
        while trans != -1 && !self.is_player_in_game(trans, cm) {
            router = cm.get_next_packet_router_slot(router);
            if router as usize >= MAX_SLOTS {
                return false;
            }
            trans = translated_slot_position(router as i32, local as i32);
        }
        router == local
    }

    /// `hasPlayerTimedOut`.
    fn has_player_timed_out(&self, slot: i32, cm: &ConnectionCore) -> bool {
        if slot == -1 {
            return false;
        }
        let last = self
            .player_timeouts
            .get(slot as usize)
            .copied()
            .unwrap_or(0);
        let new_time = cm
            .timing
            .player_timeout_time
            .wrapping_sub((cm.now as i32).wrapping_sub(last));
        new_time <= 0
    }

    /// `sendPlayerDestruct`: a frame-synchronised order to blow up `slot`'s
    /// units one frame past the next execution frame.
    fn send_player_destruct(&mut self, slot: i32, cm: &mut ConnectionCore) {
        let current_id = cm.next_id();
        let mut msg = NetCommandMsg::new(NetCommandBody::DestroyPlayer {
            player_index: slot as u32,
        });
        msg.execution_frame = (cm.get_execution_frame() + 1) as u32;
        msg.player_id = cm.local_slot;
        msg.id = current_id;
        cm.send_local_command(&msg.shared(), 0xff);
    }

    /// `isPlayerVotedOut`: `slot` is a menu position.
    fn is_player_voted_out(&self, slot: i32, cm: &ConnectionCore) -> bool {
        if slot == -1 {
            return false;
        }
        let trans = untranslated_slot_position(slot, cm.local_slot as i32);
        self.count_votes_for_player(trans, cm) >= cm.get_num_players() - 1
    }

    /// `getMaxDisconnectFrame`.
    fn get_max_disconnect_frame(&self) -> u32 {
        self.disconnect_frames.iter().copied().max().unwrap_or(0)
    }

    /// `isPlayerInGame`: `slot` is a menu position.
    fn is_player_in_game(&self, slot: i32, cm: &ConnectionCore) -> bool {
        let trans = untranslated_slot_position(slot, cm.local_slot as i32);
        if !(0..MAX_SLOTS as i32).contains(&trans) || !cm.is_player_connected(trans as u32) {
            return false;
        }
        !self.is_player_voted_out(slot, cm) && !self.has_player_timed_out(slot, cm)
    }

    /// `playerHasAdvancedAFrame`.
    pub fn player_has_advanced_a_frame(&mut self, slot: usize, frame: u32) {
        if slot < MAX_SLOTS && frame >= self.disconnect_frames[slot] {
            self.disconnect_frames[slot] = frame;
            self.disconnect_frames_received[slot] = false;
        }
    }

    /// `countVotesForPlayer`: only votes cast on the current frame count.
    fn count_votes_for_player(&self, slot: i32, cm: &ConnectionCore) -> i32 {
        if !(0..MAX_SLOTS as i32).contains(&slot) {
            return 0;
        }
        self.player_votes[slot as usize]
            .iter()
            .filter(|vote| vote.vote && vote.frame == cm.logic_frame)
            .count() as i32
    }

    /// `resetPlayersVotes`: drops `player_id`'s votes cast on or before
    /// `frame`.
    fn reset_players_votes(&mut self, player_id: i32, frame: u32, cm: &mut ConnectionCore) {
        if !(0..MAX_SLOTS as i32).contains(&player_id) {
            return;
        }
        for votes in &mut self.player_votes {
            if votes[player_id as usize].frame <= frame {
                votes[player_id as usize].vote = false;
            }
        }
        let votes = self.count_votes_for_player(player_id, cm);
        let trans = translated_slot_position(player_id, cm.local_slot as i32);
        if trans != -1 {
            cm.events.push(NetEvent::DisconnectVotes {
                position: trans,
                votes,
            });
        }
    }

    /// `ConnectionManager::notifyOthersOfCurrentFrame`, which also feeds
    /// our own disconnect frame to the disconnect manager.
    fn notify_others_of_current_frame(&mut self, cm: &mut ConnectionCore, frame: u32) {
        let msg = cm
            .local_msg(NetCommandBody::DisconnectFrame {
                disconnect_frame: frame,
            })
            .shared();
        cm.send_local_command_direct(&msg, 0xff ^ bit(cm.local_slot));
        self.process_disconnect_command(&msg, cm);
    }

    /// `ConnectionManager::notifyOthersOfNewFrame`.
    fn notify_others_of_new_frame(&mut self, cm: &mut ConnectionCore, frame: u32) {
        let msg = cm
            .local_msg(NetCommandBody::DisconnectScreenOff { new_frame: frame })
            .shared();
        cm.send_local_command_direct(&msg, 0xff ^ bit(cm.local_slot));
        self.process_disconnect_command(&msg, cm);
    }
}

/// `translatedSlotPosition`: a slot's position in the disconnect menu,
/// which leaves out the local player (-1).
pub fn translated_slot_position(slot: i32, local_slot: i32) -> i32 {
    if slot < local_slot {
        return slot;
    }
    if slot == local_slot {
        return -1;
    }
    slot - 1
}

/// `untranslatedSlotPosition`.
pub fn untranslated_slot_position(slot: i32, local_slot: i32) -> i32 {
    if slot == -1 {
        return local_slot;
    }
    if slot < local_slot {
        return slot;
    }
    slot + 1
}

impl ConnectionManager {
    /// `ConnectionManager::ConnectionManager` followed by `init`.
    pub fn new(timing: NetworkTiming) -> Self {
        Self {
            core: ConnectionCore::new(timing),
            disconnect: DisconnectManager::new(),
        }
    }

    /// The state shared with the disconnect manager.
    pub fn core(&self) -> &ConnectionCore {
        &self.core
    }

    /// Rejoin, survivor side ([`crate::rejoin`]): whether `next_frame` can
    /// be the rejoin point of dead `slot`. Not in retail. The rejoiner
    /// replaces everything the dead process sent for that frame and later,
    /// so no survivor may hold, and later run, any of those frames with
    /// what the dead process sent. When the dead process sent through the
    /// packet router, every other survivor has at most what the router
    /// relayed; so with us as that router, the point is settled once we
    /// hold no command count of `slot` for `next_frame` (we are stuck on
    /// the dead process, not on someone else while its later frames are in;
    /// a loaded machine or a lossy link makes that common). A dead packet
    /// router, or the mesh, sent to each player directly, and the others
    /// cannot run on without the router's relays anyway: that point is
    /// taken as it is (see the rejoin note in `docs/COMPATIBILITY.md`).
    pub fn rejoin_point_settled(&self, slot: u32, next_frame: u32) -> bool {
        let core = &self.core;
        // The dead process routed (now, or as the first router: the
        // others may have moved on to the next one).
        let routed = slot == core.packet_router_slot || slot == core.packet_router_fallback[0];
        if core.mesh || routed || core.local_slot != core.packet_router_slot {
            return true;
        }
        core.frame_data
            .get(slot as usize)
            .and_then(Option::as_ref)
            .is_some_and(|data| data.frame_command_count(next_frame) == u32::MAX)
    }

    /// A diagnostic: each slot's queued (unacked) command count, `None`
    /// without a connection, and the relayed-commands list's length.
    pub fn queue_lengths(&self) -> ([Option<usize>; MAX_SLOTS], usize) {
        let mut lengths = [None; MAX_SLOTS];
        for (slot, connection) in self.core.connections.iter().enumerate() {
            lengths[slot] = connection.as_ref().map(|c| c.queue().len());
        }
        (lengths, self.core.relayed_commands.len())
    }

    /// Diagnostics: what waits for an ack in each connection's queue, as
    /// `type/originator x count frames lo..hi` groups (empty when none).
    pub fn queue_summaries(&self) -> [String; MAX_SLOTS] {
        let mut out: [String; MAX_SLOTS] = Default::default();
        for (slot, connection) in self.core.connections.iter().enumerate() {
            let Some(connection) = connection else {
                continue;
            };
            let mut groups: Vec<(NetCommandType, u32, usize, u32, u32)> = Vec::new();
            for node in connection.queue().iter() {
                let c = &node.command;
                let key = (c.command_type(), c.player_id);
                match groups.iter_mut().find(|g| (g.0, g.1) == key) {
                    Some(g) => {
                        g.2 += 1;
                        g.3 = g.3.min(c.execution_frame);
                        g.4 = g.4.max(c.execution_frame);
                    }
                    None => groups.push((key.0, key.1, 1, c.execution_frame, c.execution_frame)),
                }
            }
            out[slot] = groups
                .iter()
                .map(|g| format!("{:?}/{}x{} {}..{}", g.0, g.1, g.2, g.3, g.4))
                .collect::<Vec<_>>()
                .join(", ");
        }
        out
    }

    /// A diagnostic: each slot's frame data for `frame`, as
    /// `slot:announced/received [type/id ...]` (`?` when not announced).
    pub fn frame_status(&self, frame: u32) -> String {
        let mut out = Vec::new();
        for (slot, data) in self.core.frame_data.iter().enumerate() {
            let Some(data) = data else {
                continue;
            };
            let count = data.frame_command_count(frame);
            let commands: Vec<String> = data
                .frame_command_list(frame)
                .map(|list| {
                    list.iter()
                        .map(|n| format!("{:?}/{}", n.command.command_type(), n.command.id))
                        .collect()
                })
                .unwrap_or_default();
            out.push(format!(
                "{slot}:{}/{} [{}]",
                if count == u32::MAX {
                    "?".to_owned()
                } else {
                    count.to_string()
                },
                data.command_count(frame),
                commands.join(" ")
            ));
        }
        out.join(", ")
    }

    /// Mutable access to the shared state.
    pub fn core_mut(&mut self) -> &mut ConnectionCore {
        &mut self.core
    }

    /// The disconnect manager.
    pub fn disconnect_manager(&self) -> &DisconnectManager {
        &self.disconnect
    }

    /// Sets what retail reads from `TheGameLogic->getFrame()` and
    /// `timeGetTime()` for the calls that follow.
    pub fn set_clock(&mut self, logic_frame: u32, now: NetMillis) {
        self.core.logic_frame = logic_frame;
        self.core.now = now;
    }

    /// What `TheDisplay->getAverageFPS()` reports to the fps history.
    pub fn set_display_fps(&mut self, fps: f32) {
        self.core.display_fps = fps;
    }

    /// The network's run-ahead (`Network::m_runAhead`).
    pub fn run_ahead(&self) -> i32 {
        self.core.run_ahead
    }

    /// Sets the run-ahead.
    pub fn set_run_ahead(&mut self, run_ahead: i32) {
        self.core.run_ahead = run_ahead;
    }

    /// Sets `Network::m_lastExecutionFrame`.
    pub fn set_last_execution_frame(&mut self, frame: i32) {
        self.core.last_execution_frame = frame;
    }

    /// Installs or clears the [`IncomingFilter`].
    pub fn set_incoming_filter(&mut self, filter: Option<IncomingFilter>) {
        self.core.incoming_filter = filter;
    }

    /// Removes and returns the [`IncomingFilter`], to wrap it.
    pub fn take_incoming_filter(&mut self) -> Option<IncomingFilter> {
        self.core.incoming_filter.take()
    }

    /// Drains the queued [`NetEvent`]s.
    pub fn take_events(&mut self) -> Vec<NetEvent> {
        std::mem::take(&mut self.core.events)
    }

    /// `attachTransport`.
    pub fn attach_transport(&mut self, transport: Transport) {
        self.core.transport = Some(transport);
    }

    /// `setLocalAddress`.
    pub fn set_local_address(&mut self, ip: u32, port: u16) {
        self.core.local_addr = ip;
        self.core.local_port = port;
    }

    /// `initTransport`: binds the game socket to the local address.
    pub fn init_transport(&mut self) -> std::io::Result<()> {
        let mut transport = Transport::new();
        transport.reset();
        transport.init(self.core.local_addr, self.core.local_port)?;
        self.core.transport = Some(transport);
        Ok(())
    }

    /// The bound transport.
    pub fn transport(&self) -> Option<&Transport> {
        self.core.transport.as_ref()
    }

    /// `ConnectionManager::update`: receive, run the disconnect manager,
    /// relay, keep alive, send per connection, drop finished leavers, send.
    pub fn update(&mut self, is_in_game: bool) {
        if self.core.local_addr == 0 || self.core.local_port == 0 {
            return;
        }
        let Some(transport) = self.core.transport.as_mut() else {
            return;
        };
        transport.do_recv();
        let now = self.core.now;
        self.core.frame_metrics.note_update(now);
        if is_in_game {
            self.disconnect.update(&mut self.core);
        }
        self.do_relay();
        // Port addition: abrupt leaves whose last frame has run.
        for slot in self.core.due_deferred_leaves() {
            self.core.finish_deferred_leave(slot);
            self.disconnect
                .disconnect_player(slot as i32, &mut self.core);
        }
        self.core.do_keep_alive();
        self.core.do_router_announce();
        self.core.hedge_direct_commands();
        self.core.cut_tick();

        let core = &mut self.core;
        let now = core.now;
        let logic_frame = core.logic_frame;
        let Some(transport) = core.transport.as_mut() else {
            return;
        };
        for slot in 0..MAX_SLOTS {
            if let Some(connection) = core.connections[slot].as_mut() {
                connection.do_send(transport, now);
                if connection.is_quitting() && connection.is_queue_empty() {
                    core.connections[slot] = None;
                }
            }
            if core.frame_data[slot]
                .as_ref()
                .is_some_and(|data| data.is_quitting() && data.quit_frame() == logic_frame)
            {
                core.frame_data[slot] = None;
            }
        }
        transport.do_send();
    }

    /// `doRelay`: parses every received packet and the reassembled
    /// wrapped commands; acks what needs it, handles what is ours and
    /// passes the rest on.
    fn do_relay(&mut self) {
        let mut incoming = match self.core.transport.as_mut() {
            Some(transport) => transport.take_incoming(),
            None => Vec::new(),
        };
        if let Some(filter) = self.core.incoming_filter.as_mut() {
            incoming = filter(incoming);
        }
        // Port addition: rejoin cut packets ([`crate::rejoin_cut`]).
        let mut cut_packets = Vec::new();
        incoming.retain(|message| {
            if !crate::rejoin_cut::is_cut_packet(&message.data) {
                return true;
            }
            if let Some(slot) = self.core.slot_of_address(message.addr, message.port) {
                cut_packets.push((slot, message.data.clone()));
            }
            false
        });
        for (slot, data) in cut_packets {
            self.core.process_cut_packet(slot, &data);
        }
        // Port addition: desync-recovery packets go aside, unparsed; only
        // peers that negotiated `CAP_RECOVERY` send them.
        incoming.retain(|message| {
            if !crate::recovery::is_recovery_packet(&message.data) {
                return true;
            }
            if let Some(slot) = self.core.slot_of_address(message.addr, message.port) {
                self.core.side_incoming.push((slot, message.data.clone()));
            }
            false
        });
        for message in &incoming {
            let hop = self.core.slot_of_address(message.addr, message.port);
            let mut list = NetPacket::from_transport(message).get_command_list();
            for mut node in list.take_all() {
                self.relay_one(&mut node, hop);
            }
        }
        let mut ready = self.core.net_command_wrapper_list.get_ready_commands();
        for mut node in ready.take_all() {
            self.relay_one(&mut node, None);
        }
    }

    fn relay_one(&mut self, node: &mut NetCommandRef, hop: Option<u32>) {
        if command_requires_ack(node.command()) {
            self.core.ack_command(node, hop);
        }
        self.core.ack_hop = hop;
        let consumed = self.process_net_command(node);
        self.core.ack_hop = None;
        if !consumed {
            self.core.send_remote_command(node);
        }
    }

    /// `processNetCommand`: handles the unsynchronised commands. Returns
    /// true when the command should not be relayed.
    fn process_net_command(&mut self, node: &mut NetCommandRef) -> bool {
        let msg = node.command.clone();
        let core = &mut self.core;
        let command_type = msg.command_type();
        if matches!(
            command_type,
            NetCommandType::AckStage1 | NetCommandType::AckStage2 | NetCommandType::AckBoth
        ) {
            core.process_ack(&msg);
            return false;
        }
        if core.connection(msg.player_id).is_none() && msg.player_id != core.local_slot {
            return true;
        }
        if command_type == NetCommandType::Wrapper {
            core.process_wrapper(&msg);
            return false;
        }
        // Stale synchronised commands would land in the slot 258 frames
        // on and spoil its count.
        if command_type.is_synchronized() && msg.execution_frame < core.logic_frame {
            // Port addition (Enhanced): a frame we are past can still be
            // ahead of another player, as a rejoined router's resume frame
            // is for a survivor a frame behind the one who served the
            // rejoin. Pass it on to them, without taking it ourselves.
            if core.profile.is_enhanced() {
                core.forward_stale_command(node);
            }
            return true;
        }
        match command_type {
            NetCommandType::FrameInfo => {
                core.process_frame_info(&msg);
                node.relay &= 0xff ^ bit(core.local_slot);
                return false;
            }
            NetCommandType::Progress => {
                core.process_progress(&msg);
                node.relay &= 0xff ^ bit(core.local_slot);
                return false;
            }
            NetCommandType::TimeoutStart => {
                core.events.push(NetEvent::TimeOutGameStart);
                return false;
            }
            NetCommandType::RunAheadMetrics => {
                core.process_run_ahead_metrics(&msg);
                return true;
            }
            NetCommandType::KeepAlive => return true,
            _ => {}
        }
        if command_type > NetCommandType::DisconnectStart
            && command_type < NetCommandType::DisconnectEnd
        {
            self.disconnect
                .process_disconnect_command(&msg, &mut self.core);
            return true;
        }
        let core = &mut self.core;
        if command_type == NetCommandType::DisconnectChat {
            // Retail falls through to the checks below and relays it.
            core.process_disconnect_chat(&msg);
        }
        match command_type {
            NetCommandType::LoadComplete => {
                core.events.push(NetEvent::LoadComplete {
                    slot: msg.player_id,
                });
                false
            }
            NetCommandType::Chat => {
                core.process_chat(&msg);
                false
            }
            NetCommandType::File => {
                core.process_file(&msg);
                false
            }
            NetCommandType::FileAnnounce => {
                core.process_file_announce(&msg);
                false
            }
            NetCommandType::FileProgress => {
                core.process_file_progress(&msg);
                false
            }
            NetCommandType::FrameResendRequest => {
                core.process_frame_resend_request(&msg);
                true
            }
            _ => false,
        }
    }

    /// `ConnectionManager::allCommandsReady`: also lets the disconnect
    /// manager hold the frame (and take its screen down) unless only
    /// testing.
    pub fn all_commands_ready(&mut self, frame: u32, just_testing: bool) -> bool {
        let mut retval = self.core.all_commands_ready(frame, just_testing);
        // Port addition: a rejoin cut holds the game ([`crate::rejoin_cut`]).
        if retval && !just_testing && self.core.rejoin_gate_blocks(frame) {
            retval = false;
        }
        if retval && !just_testing {
            let logic_frame = self.core.logic_frame;
            self.disconnect
                .all_commands_ready(logic_frame, &mut self.core, true);
            retval = self.disconnect.allowed_to_continue();
        }
        retval
    }

    /// `handleAllCommandsReady`.
    pub fn handle_all_commands_ready(&mut self) {
        let logic_frame = self.core.logic_frame;
        self.disconnect
            .all_commands_ready(logic_frame, &mut self.core, false);
    }

    /// `notifyOthersOfCurrentFrame`.
    pub fn notify_others_of_current_frame(&mut self, frame: u32) {
        self.disconnect
            .notify_others_of_current_frame(&mut self.core, frame);
    }

    /// `notifyOthersOfNewFrame`.
    pub fn notify_others_of_new_frame(&mut self, frame: u32) {
        self.disconnect
            .notify_others_of_new_frame(&mut self.core, frame);
    }

    /// `voteForPlayerDisconnect`, by disconnect menu position.
    pub fn vote_for_player_disconnect(&mut self, slot: i32) {
        self.disconnect
            .vote_for_player_disconnect(slot, &mut self.core);
    }

    /// `quitGame`: tells everyone directly, flushes, and drops them.
    pub fn quit_game(&mut self) {
        let core = &mut self.core;
        let local = core.local_slot;
        let msg = core
            .local_msg(NetCommandBody::DisconnectPlayer {
                disconnect_slot: local as u8,
                disconnect_frame: 0,
            })
            .shared();
        core.send_local_command_direct(&msg, 0xff ^ bit(local));
        core.flush_connections();
        core.disconnect_local_player();
    }

    /// Port addition ([`NetProfile::Enhanced`]): `quitGame` that lets the
    /// others finish our frames. The `DisconnectPlayer` names `last_frame`,
    /// the last frame we sent command counts for (retail leaves the field
    /// 0), so they keep waiting for our commands up to it
    /// ([`ConnectionCore::defer_leave`]); and our connections quit as
    /// `processPlayerLeave` makes a local leaver's quit, keeping our own
    /// unacked commands and resending them until acked (or
    /// `MaxQuitFlushTime`), instead of being dropped with whatever the
    /// network lost. The caller keeps servicing the network (`liteupdate`)
    /// until `areAllQueuesEmpty`, as after a graceful leave.
    pub fn quit_game_after(&mut self, last_frame: u32) {
        let core = &mut self.core;
        let local = core.local_slot;
        // The mesh: our last frames go through the router as well, as no
        // hedge can follow once our connections quit.
        core.hedge_unacked(true);
        let msg = core
            .local_msg(NetCommandBody::DisconnectPlayer {
                disconnect_slot: local as u8,
                disconnect_frame: last_frame,
            })
            .shared();
        core.send_local_command_direct(&msg, 0xff ^ bit(local));
        core.flush_connections();
        let now = core.now;
        for connection in core.connections.iter_mut().flatten() {
            connection.clear_commands_except_from(local);
            connection.set_quitting(now);
        }
        core.disconnect_local_player();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_translation_skips_the_local_player() {
        assert_eq!(translated_slot_position(0, 2), 0);
        assert_eq!(translated_slot_position(2, 2), -1);
        assert_eq!(translated_slot_position(5, 2), 4);
        assert_eq!(untranslated_slot_position(4, 2), 5);
        assert_eq!(untranslated_slot_position(-1, 2), 2);
    }

    #[test]
    fn relay_bit_masks_shift_like_x86() {
        assert_eq!(bit(3), 0x08);
        assert_eq!(bit(NO_SLOT), 0);
    }

    fn game_info(humans: &[usize]) -> GameInfo {
        let mut info = GameInfo::default();
        for &slot in humans {
            info.slots[slot].state = iron_dunes_formats::game_info::SlotState::Player;
            info.slots[slot].name = "p".encode_utf16().collect();
            info.slots[slot].ip = 0x7f00_0001;
            info.slots[slot].port = 9000 + slot as u16;
        }
        info
    }

    #[test]
    fn user_list_builds_the_fallback_plan_in_slot_order() {
        let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
        cm.core.parse_user_list(&game_info(&[0, 2, 5]), 2);
        assert_eq!(cm.core.local_player_id(), 2);
        assert_eq!(cm.core.packet_router_slot(), 0);
        assert_eq!(&cm.core.packet_router_fallback[..4], &[0, 2, 5, NO_SLOT]);
        assert!(cm.core.connections[0].is_some());
        assert!(cm.core.connections[2].is_none());
        assert!(cm.core.is_player_connected(5));
        assert_eq!(cm.core.get_num_players(), 3);

        // The router leaving hands routing to the next in the plan.
        assert_eq!(cm.core.disconnect_player(0), PlayerLeaveCode::PacketRouter);
        assert_eq!(cm.core.packet_router_slot(), 2);
        assert!(cm.core.is_packet_router());
        assert_eq!(&cm.core.packet_router_fallback[..3], &[2, 5, NO_SLOT]);
    }

    #[test]
    fn run_ahead_from_latency_and_fps() {
        let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
        cm.core.parse_user_list(&game_info(&[0, 1]), 0);
        cm.set_clock(100, 50_000);
        cm.core.latency_averages[1] = 0.5;
        cm.core.fps_averages[1] = 20;
        // Router: latency 0.2 (initial history), fps 30.
        cm.core.update_run_ahead(30, 30, false, 130);
        let list = cm.core.frame_data[0]
            .as_ref()
            .unwrap()
            .frame_command_list(130);
        let node = list.and_then(|l| l.first()).expect("router keeps its copy");
        // ((0.5 + 0.2) / 2) * 20 = 7 (truncated) + 0 slack -> MIN_RUNAHEAD;
        // the router is not the slowest, so it gets the slow player's rate.
        assert_eq!(
            node.command.body,
            NetCommandBody::RunAhead {
                run_ahead: 10,
                frame_rate: 20
            }
        );
        // The slowest player's copy is queued for them with 10% more fps.
        let queued = cm.core.connections[1].as_ref().unwrap().queue();
        let to_slow = queued.first().unwrap();
        assert_eq!(
            to_slow.command.body,
            NetCommandBody::RunAhead {
                run_ahead: 10,
                frame_rate: 22
            }
        );
        assert_eq!(to_slow.command.id, node.command.id);
    }

    #[test]
    fn the_enhanced_router_decides_each_second_and_raises_from_link_timing() {
        let run_aheads = |cm: &ConnectionManager, frame: u32| -> Vec<u16> {
            cm.core.frame_data[0]
                .as_ref()
                .unwrap()
                .frame_command_list(frame)
                .into_iter()
                .flat_map(|list| list.iter())
                .filter_map(|node| match node.command.body {
                    NetCommandBody::RunAhead { run_ahead, .. } => Some(run_ahead),
                    _ => None,
                })
                .collect()
        };
        let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
        cm.core.parse_user_list(&game_info(&[0, 1]), 0);
        cm.core.set_profile(NetProfile::Enhanced);
        let start = crate::profile::ENHANCED_START_RUN_AHEAD;
        // The first round: nothing timed in the game yet, so the start
        // run-ahead stands (an ack from the loading screen is no measure).
        cm.set_clock(0, 10_000);
        cm.core.update_run_ahead(start, 30, false, 20);
        assert_eq!(run_aheads(&cm, 20), vec![start as u16]);
        // Not a second later: no round.
        cm.set_clock(10, 10_900);
        cm.core.update_run_ahead(start, 30, false, 30);
        assert!(run_aheads(&cm, 30).is_empty());
        // A second later, with a 400 ms round trip timed on the link: up at
        // once, before any frame is timed (400 ms plus its 200 ms deviation
        // capped at 100: 1.0 s in `getLargestLatency`'s units).
        let link = cm.core.connections[1].as_mut().unwrap();
        let mut ids = CommandIdGenerator::new();
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        msg.id = 7;
        msg.player_id = 0;
        msg.execution_frame = 20;
        link.send_net_command_msg(&msg.shared(), 0x02, &mut ids);
        let mut transport = crate::transport::Transport::new();
        transport
            .init(u32::from(std::net::Ipv4Addr::LOCALHOST), 0)
            .unwrap();
        link.do_send(&mut transport, 10_100);
        link.process_ack(7, 0, 10_500).unwrap();
        cm.set_clock(30, 11_001);
        cm.core.update_run_ahead(start, 30, false, 40);
        let (fps, _) = cm.core.get_minimum_fps();
        let expected = enhanced_run_ahead(1.0, fps.clamp(5, 30), ENHANCED_MIN_RUN_AHEAD, 64);
        assert!(expected > start + 1);
        assert_eq!(run_aheads(&cm, 40), vec![expected as u16]);
    }

    #[test]
    fn a_rejoining_router_relays_what_the_dead_one_never_did() {
        let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
        cm.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
        cm.core.set_profile(NetProfile::Enhanced);
        assert_eq!(cm.core.packet_router_slot(), 0);
        // Our count for frame 40 goes through the router, for slot 2.
        let mut msg = cm
            .core
            .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
        msg.execution_frame = 40;
        let id = msg.id;
        cm.core.send_local_command(&msg.shared(), 0xff);
        let to_router = |cm: &ConnectionManager| {
            cm.core.connections[0]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .find(|n| n.command.id == id && n.command.player_id == 1)
                .map(|n| n.relay)
        };
        assert_eq!(to_router(&cm), Some(!bit(1)));
        // The router dies before relaying it; its new process rejoins.
        cm.core.begin_rejoin(0, 38);
        assert_eq!(to_router(&cm), None);
        cm.core.finish_rejoin(0, 38, 40, 40);
        // The count goes to the new router again, still for slot 2.
        assert_eq!(to_router(&cm).map(|r| r & bit(2)), Some(bit(2)));
    }

    #[test]
    fn a_rejoined_router_has_every_survivor_resend_what_died_with_the_old_one() {
        // Slot 2 survives a router (slot 0) kill but does not serve the
        // rejoin. Its count for frame 40, for slot 1, went to the router,
        // which acked it and died before relaying it.
        for profile in [NetProfile::Retail, NetProfile::Enhanced] {
            let mut survivor = ConnectionManager::new(NetworkTiming::RETAIL);
            survivor.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
            survivor.core.set_profile(profile);
            let mut msg = survivor
                .core
                .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
            msg.execution_frame = 40;
            let id = msg.id;
            survivor.core.send_local_command(&msg.shared(), 0xff);
            let to_router = |cm: &ConnectionManager| {
                cm.core.connections[0]
                    .as_ref()
                    .unwrap()
                    .queue()
                    .iter()
                    .find(|n| n.command.id == id && n.command.player_id == 2)
                    .map(|n| n.relay)
            };
            assert!(to_router(&survivor).is_some());
            survivor.core.connections[0]
                .as_mut()
                .unwrap()
                .process_ack(id, 2, 10_000);
            assert_eq!(to_router(&survivor), None);

            // The router's new process resumes and announces itself.
            let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
            router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
            router.core.set_profile(profile);
            router.set_clock(38, 20_000);
            router.core.announce_rejoined_router();
            let announcements = |cm: &ConnectionManager, to: usize| -> Vec<SharedCommand> {
                cm.core.connections[to]
                    .as_ref()
                    .unwrap()
                    .queue()
                    .iter()
                    .filter(|n| n.command.command_type() == NetCommandType::PacketRouterAck)
                    .map(|n| n.command.clone())
                    .collect()
            };
            router.core.do_router_announce();
            let sent = announcements(&router, 2);
            if profile == NetProfile::Retail {
                // Retail has no rejoin; nothing is announced.
                assert!(sent.is_empty());
                assert!(announcements(&router, 1).is_empty());
                continue;
            }
            assert_eq!(sent.len(), 1);
            assert_eq!(announcements(&router, 1).len(), 1);
            // Repeated on its interval, and no longer after its window.
            router.set_clock(38, 20_000 + ROUTER_ANNOUNCE_INTERVAL_MS - 1);
            router.core.do_router_announce();
            assert_eq!(announcements(&router, 2).len(), 1);
            router.set_clock(38, 20_000 + ROUTER_ANNOUNCE_INTERVAL_MS);
            router.core.do_router_announce();
            assert_eq!(announcements(&router, 2).len(), 2);
            router.set_clock(38, 20_000 + ROUTER_ANNOUNCE_MS);
            router.core.do_router_announce();
            router.set_clock(
                38,
                20_000 + ROUTER_ANNOUNCE_MS + ROUTER_ANNOUNCE_INTERVAL_MS,
            );
            router.core.do_router_announce();
            assert_eq!(announcements(&router, 2).len(), 2);

            // The survivor resends its count through the new router, and
            // its disconnect screen, off, stays off.
            assert!(survivor.disconnect.allowed_to_continue());
            let mut node = NetCommandRef::new(sent[0].clone());
            survivor.process_net_command(&mut node);
            assert_eq!(to_router(&survivor).map(|r| r & bit(1)), Some(bit(1)));
            assert!(survivor.disconnect.allowed_to_continue());
        }
    }

    #[test]
    fn an_enhanced_router_passes_a_quit_on() {
        // Slot 2 quits after frame 150; slot 1 may not hear it straight.
        for (profile, passed) in [(NetProfile::Enhanced, 1), (NetProfile::Retail, 0)] {
            let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
            router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
            router.core.set_profile(profile);
            router.set_clock(100, 10_000);
            let mut msg = NetCommandMsg::new(NetCommandBody::DisconnectPlayer {
                disconnect_slot: 2,
                disconnect_frame: 150,
            });
            msg.player_id = 2;
            msg.id = 900;
            let mut node = NetCommandRef::new(msg.shared());
            node.relay = bit(0);
            router.process_net_command(&mut node);
            let to_slot1 = router.core.connections[1]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .filter(|n| {
                    n.command.player_id == 2
                        && n.command.command_type() == NetCommandType::DisconnectPlayer
                })
                .count();
            assert_eq!(to_slot1, passed, "{profile:?}");
        }
    }

    /// Slot 2 of a mesh game of slots 0 (router), 1 and 2, at `now`.
    fn mesh_peer(mesh: bool) -> ConnectionManager {
        let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
        cm.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
        cm.core.set_profile(NetProfile::Enhanced);
        cm.core.set_mesh(mesh);
        cm.set_clock(10, 10_000);
        cm
    }

    fn queued(cm: &ConnectionManager, to: usize, id: u16) -> Option<u8> {
        cm.core.connections[to]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .find(|n| n.command.id == id && n.command.player_id == 2)
            .map(|n| n.relay)
    }

    fn frame_info(cm: &mut ConnectionManager, frame: u32) -> SharedCommand {
        let mut msg = cm
            .core
            .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
        msg.execution_frame = frame;
        msg.shared()
    }

    #[test]
    fn the_mesh_sends_a_synchronised_command_straight_to_each_peer() {
        // The star: one copy to the router, relayed to slots 0 and 1, and
        // pending its stage-2 ack.
        let mut star = mesh_peer(false);
        let msg = frame_info(&mut star, 40);
        star.core.send_local_command(&msg, !bit(2));
        // (retail's mask: every slot but ours, the router skips the rest)
        assert_eq!(queued(&star, 0, msg.id), Some(!bit(2)));
        assert_eq!(queued(&star, 1, msg.id), None);
        assert!(star
            .core
            .pending_commands
            .find_message_by_id(msg.id, 2)
            .is_some());

        // The mesh: a copy to each, for that peer alone, and nothing
        // pending at the router.
        let mut mesh = mesh_peer(true);
        let msg = frame_info(&mut mesh, 40);
        mesh.core.send_local_command(&msg, !bit(2));
        assert_eq!(queued(&mesh, 0, msg.id), Some(bit(0)));
        assert_eq!(queued(&mesh, 1, msg.id), Some(bit(1)));
        assert!(mesh
            .core
            .pending_commands
            .find_message_by_id(msg.id, 2)
            .is_none());

        // Retail never plays the mesh.
        let mut retail = ConnectionManager::new(NetworkTiming::RETAIL);
        retail.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
        retail.core.set_mesh(true);
        assert!(!retail.core.is_mesh());
    }

    /// Ages every copy queued to `slot` as first sent at `at`.
    fn age_copies(cm: &mut ConnectionManager, slot: usize, at: i32) {
        for node in cm.core.connections[slot]
            .as_mut()
            .unwrap()
            .queue_mut()
            .iter_mut()
        {
            node.time_first_sent = at;
            node.time_last_sent = at;
        }
    }

    /// The hedge carriers waiting to go to the router (slot 0).
    fn carriers(cm: &ConnectionManager, id: u16) -> Vec<u8> {
        cm.core.connections[0]
            .as_ref()
            .unwrap()
            .once_queue()
            .iter()
            .filter(|n| n.command.id == id)
            .map(|n| n.relay)
            .collect()
    }

    /// An ack of `msg` from `player`, arriving from `hop`.
    fn ack_from(
        cm: &mut ConnectionManager,
        kind: NetCommandType,
        msg: &SharedCommand,
        player: u32,
        hop: u32,
    ) {
        let mut ack = NetCommandMsg::ack_for(kind, msg).unwrap();
        ack.player_id = player;
        cm.core.ack_hop = Some(hop);
        cm.core.process_ack(&ack);
        cm.core.ack_hop = None;
    }

    #[test]
    fn an_overdue_direct_copy_is_hedged_through_the_router_and_stays_owed() {
        let mut cm = mesh_peer(true);
        let msg = frame_info(&mut cm, 40);
        cm.core.send_local_command(&msg, !bit(2));
        // Slot 1's copy went out just past its hedge wait (short of a dead
        // path) and is still unacked; the router's is acked.
        let after = cm.core.connections[1].as_ref().unwrap().hedge_after();
        age_copies(&mut cm, 1, 10_000 - after - 1);
        cm.core.connections[0]
            .as_mut()
            .unwrap()
            .process_ack(msg.id, 2, 10_000);
        cm.core.hedge_direct_commands();
        // A carrier for the router to pass to slot 1, sent once; nothing
        // pending, and slot 1 is not routed.
        assert_eq!(carriers(&cm, msg.id), vec![bit(1)]);
        assert!(cm
            .core
            .pending_commands
            .find_message_by_id(msg.id, 2)
            .is_none());
        assert_eq!(cm.core.mesh_routed, 0);
        // Hedged once: within the backoff, no second carrier.
        cm.core.hedge_direct_commands();
        assert_eq!(carriers(&cm, msg.id), vec![bit(1)]);
        // Past twice the wait, another.
        cm.set_clock(10, 10_000 + 2 * after as u32 + 1);
        cm.core.hedge_direct_commands();
        assert_eq!(carriers(&cm, msg.id), vec![bit(1), bit(1)]);

        // The router's own acks say nothing of slot 1: its copy stays owed.
        for kind in [
            NetCommandType::AckStage1,
            NetCommandType::AckStage2,
            NetCommandType::AckBoth,
        ] {
            ack_from(&mut cm, kind, &msg, 0, 0);
        }
        assert_eq!(queued(&cm, 1, msg.id), Some(bit(1)));
        // The router passes on slot 1's ack of its relayed copy: done,
        // and untimed.
        ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 0);
        assert_eq!(queued(&cm, 1, msg.id), None);
        assert_eq!(cm.core.mesh_routed, 0);
    }

    #[test]
    fn a_dead_peer_is_reached_through_the_router_until_a_probe_comes_back() {
        let mut cm = mesh_peer(true);
        let msg = frame_info(&mut cm, 40);
        cm.core.send_local_command(&msg, !bit(2));
        // Unacked for 10 s, and no direct ack from slot 1 ever.
        age_copies(&mut cm, 1, 0);
        cm.core.hedge_direct_commands();
        assert_eq!(cm.core.mesh_routed, bit(1));

        // The next command goes through the router's own copy to slot 1,
        // pending its stage 2, with a direct probe (none has gone out yet).
        cm.set_clock(11, 10_000 + MESH_PROBE_MS as u32);
        let next = frame_info(&mut cm, 41);
        cm.core.send_local_command(&next, !bit(2));
        assert_eq!(queued(&cm, 1, next.id), Some(bit(1)));
        assert_eq!(queued(&cm, 0, next.id), Some(bit(0) | bit(1)));
        assert!(cm
            .core
            .pending_commands
            .find_message_by_id(next.id, 2)
            .is_some());
        // Within the probe interval, no direct copy.
        let third = frame_info(&mut cm, 42);
        cm.core.send_local_command(&third, !bit(2));
        assert_eq!(queued(&cm, 1, third.id), None);
        assert_eq!(queued(&cm, 0, third.id), Some(bit(0) | bit(1)));

        // An ack slot 1 sends through the router does not end it.
        ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 0);
        assert_eq!(cm.core.mesh_routed, bit(1));
        // Slot 1 acks the probe straight: the direct path is back.
        ack_from(&mut cm, NetCommandType::AckStage1, &next, 1, 1);
        assert_eq!(cm.core.mesh_routed, 0);
        let fourth = frame_info(&mut cm, 43);
        cm.core.send_local_command(&fourth, !bit(2));
        assert_eq!(queued(&cm, 1, fourth.id), Some(bit(1)));
        assert_eq!(queued(&cm, 0, fourth.id), Some(bit(0)));
    }

    #[test]
    fn a_peer_reached_only_through_the_router_is_routed() {
        // A one-way block: slot 1 never gets our direct copies, so every
        // one is hedged and cleared by the router passing slot 1's ack on,
        // and none is ever left unacked for long.
        let mut cm = mesh_peer(true);
        let dead =
            ConnectionCore::mesh_dead_after(cm.core.connections[1].as_ref().unwrap().hedge_after());
        let mut at = 10_000u32;
        let mut frame = 40;
        while cm.core.mesh_routed == 0 && at < 10_000 + 2 * dead as u32 + 200 {
            cm.set_clock(frame, at);
            let msg = frame_info(&mut cm, frame + 10);
            cm.core.send_local_command(&msg, !bit(2));
            ack_from(&mut cm, NetCommandType::AckStage1, &msg, 0, 0);
            ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 0);
            assert_eq!(queued(&cm, 1, msg.id), None);
            at += 100;
            frame += 3;
        }
        assert_eq!(cm.core.mesh_routed, bit(1));
        assert!(at > 10_000 + dead as u32, "routed after {} ms", at - 10_000);
    }

    #[test]
    fn a_leave_goes_both_ways_at_once() {
        let mut cm = mesh_peer(true);
        let mut leave = cm.core.local_msg(NetCommandBody::PlayerLeave {
            leaving_player_id: 2,
        });
        leave.execution_frame = 50;
        let leave = leave.shared();
        cm.core.send_local_command(&leave, !bit(2));
        assert_eq!(queued(&cm, 1, leave.id), Some(bit(1)));
        assert_eq!(queued(&cm, 0, leave.id), Some(bit(0) | bit(1)));
        assert!(cm
            .core
            .pending_commands
            .find_message_by_id(leave.id, 2)
            .is_some());
    }

    /// The invariant behind the mesh's acks: a sender (slot 3) drops its
    /// direct copy to a player only once that player has the command. The
    /// router (slot 0) holds three copies of it (the direct one, for it
    /// alone, and two hedges, for slot 1 and for slots 1 and 2), and acks
    /// name only the command and its sender, so no ack of the router's,
    /// in any order, doubled or lost, may clear a copy owed to slot 1 or 2.
    #[test]
    fn a_direct_copy_is_cleared_only_by_an_ack_naming_its_player() {
        let kinds = [
            NetCommandType::AckStage1,
            NetCommandType::AckStage2,
            NetCommandType::AckBoth,
        ];
        let orders: [[usize; 3]; 6] = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        let owed = |cm: &ConnectionManager, slot: usize, id: u16| {
            cm.core.connections[slot]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .any(|n| n.command.id == id && n.command.player_id == 3)
        };
        for order in orders {
            for copies in 1..=3 {
                let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
                cm.core.parse_user_list(&game_info(&[0, 1, 2, 3]), 3);
                cm.core.set_profile(NetProfile::Enhanced);
                cm.core.set_mesh(true);
                cm.set_clock(10, 10_000);
                let msg = {
                    let mut msg = cm
                        .core
                        .local_msg(NetCommandBody::FrameInfo { command_count: 0 });
                    msg.execution_frame = 40;
                    msg.shared()
                };
                cm.core.send_local_command(&msg, !bit(3));
                for slot in [1, 2] {
                    let after = cm.core.connections[slot].as_ref().unwrap().hedge_after();
                    age_copies(&mut cm, slot, 10_000 - after - 1);
                }
                cm.core.hedge_direct_commands();
                assert_eq!(carriers(&cm, msg.id), vec![bit(1) | bit(2)]);
                // Every ack the router could send for its copies (one per
                // copy, `copies` times over, some doubled).
                for _ in 0..copies {
                    for &k in &order {
                        ack_from(&mut cm, kinds[k], &msg, 0, 0);
                    }
                    ack_from(&mut cm, kinds[order[0]], &msg, 0, 0);
                }
                assert!(owed(&cm, 1, msg.id), "{order:?} x{copies}");
                assert!(owed(&cm, 2, msg.id), "{order:?} x{copies}");
                // Slot 1's own ack clears only slot 1's copy.
                ack_from(&mut cm, NetCommandType::AckBoth, &msg, 1, 1);
                assert!(!owed(&cm, 1, msg.id));
                assert!(owed(&cm, 2, msg.id));
                // The router passing on slot 2's ack clears slot 2's; a
                // second is harmless.
                ack_from(&mut cm, NetCommandType::AckStage1, &msg, 2, 0);
                ack_from(&mut cm, NetCommandType::AckStage1, &msg, 2, 0);
                assert!(!owed(&cm, 2, msg.id));
            }
        }
    }

    #[test]
    fn the_mesh_router_passes_each_players_ack_on_to_the_sender() {
        for mesh in [true, false] {
            let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
            router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
            router.core.set_profile(NetProfile::Enhanced);
            router.core.set_mesh(mesh);
            router.set_clock(10, 10_000);
            let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
            msg.execution_frame = 40;
            msg.id = 77;
            msg.player_id = 2;
            let msg = msg.shared();
            // Slot 2's hedge carrier, for slot 1: relayed.
            let mut node = NetCommandRef::new(msg.clone());
            node.relay = bit(1);
            router.relay_one(&mut node, Some(2));
            // Slot 1 acks the relayed copy.
            let mut ack = NetCommandMsg::ack_for(NetCommandType::AckBoth, &msg).unwrap();
            ack.player_id = 1;
            let mut ack = NetCommandRef::new(ack.shared());
            router.relay_one(&mut ack, Some(1));
            let passed: Vec<(NetCommandType, u32)> = router.core.connections[2]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .filter(|n| n.command.command_type() == NetCommandType::AckStage1)
                .map(|n| (n.command.command_type(), n.command.player_id))
                .collect();
            if mesh {
                assert!(
                    passed.contains(&(NetCommandType::AckStage1, 1)),
                    "{passed:?}"
                );
            } else {
                assert!(!passed.iter().any(|&(_, p)| p == 1), "{passed:?}");
            }
        }
    }

    #[test]
    fn the_router_acks_a_direct_copy_at_stage_1_only() {
        // A direct copy names the router alone; an AckBoth for it would
        // read at the sender as the stage 2 of the router's routed copy.
        for (mesh, expected) in [
            (true, NetCommandType::AckStage1),
            (false, NetCommandType::AckBoth),
        ] {
            let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
            router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
            router.core.set_profile(NetProfile::Enhanced);
            router.core.set_mesh(mesh);
            router.set_clock(10, 10_000);
            let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
            msg.execution_frame = 40;
            msg.id = 77;
            msg.player_id = 2;
            let mut node = NetCommandRef::new(msg.shared());
            node.relay = bit(0);
            router.relay_one(&mut node, Some(2));
            let acks: Vec<NetCommandType> = router.core.connections[2]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .map(|n| n.command.command_type())
                .filter(|t| matches!(t, NetCommandType::AckStage1 | NetCommandType::AckBoth))
                .collect();
            assert_eq!(acks, vec![expected], "mesh {mesh}");
        }
    }

    #[test]
    fn a_copy_resent_on_its_timeout_or_hedged_is_not_timed_but_a_ride_along_is() {
        for (rto_resent, hedges, timed) in [(true, 0, false), (false, 1, false), (false, 0, true)] {
            let mut cm = mesh_peer(true);
            cm.set_clock(100, 10_000);
            let msg = frame_info(&mut cm, 120);
            cm.core
                .frame_metrics
                .do_per_frame_metrics(120, 10_000, 30.0);
            cm.core.send_local_command(&msg, !bit(2));
            for node in cm.core.connections[1]
                .as_mut()
                .unwrap()
                .queue_mut()
                .iter_mut()
            {
                node.time_first_sent = 10_000;
                // A second send 30 ms on: a ride-along unless flagged.
                node.time_last_sent = 10_030;
                node.rto_resent = rto_resent;
                node.hedges = hedges;
            }
            cm.set_clock(100, 10_300);
            ack_from(&mut cm, NetCommandType::AckStage1, &msg, 1, 1);
            assert_eq!(
                cm.core.frame_metrics.has_enhanced_sample(),
                timed,
                "rto_resent {rto_resent} hedges {hedges}"
            );
        }
    }

    #[test]
    fn an_enhanced_router_relays_a_frame_it_is_past_to_a_player_behind() {
        // The rejoined router (slot 0) resumes at 2008, the frame its
        // server (slot 1) was on; slot 2 is still on 2007. Slot 1's resent
        // count for 2007 reaches the router, for slots 0 and 2.
        for profile in [NetProfile::Retail, NetProfile::Enhanced] {
            let mut router = ConnectionManager::new(NetworkTiming::RETAIL);
            router.core.parse_user_list(&game_info(&[0, 1, 2]), 0);
            router.core.set_profile(profile);
            router.set_clock(2008, 20_000);
            let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
            msg.execution_frame = 2007;
            msg.id = 555;
            msg.player_id = 1;
            let mut node = NetCommandRef::new(msg.shared());
            node.relay = bit(0) | bit(2);
            assert!(router.process_net_command(&mut node));
            let to_slot2 = router.core.connections[2]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .filter(|n| n.command.id == 555 && n.command.player_id == 1)
                .count();
            // Retail drops it as out of date; Enhanced passes it on to slot
            // 2 and tracks it for the stage-2 ack to slot 1.
            let enhanced = profile == NetProfile::Enhanced;
            assert_eq!(to_slot2, usize::from(enhanced), "{profile:?}");
            assert_eq!(
                router
                    .core
                    .relayed_commands
                    .find_message_by_id(555, 1)
                    .is_some(),
                enhanced,
                "{profile:?}"
            );
            // Never into the router's own frame data for 2007 + 256.
            let data = router.core.frame_data[1].as_ref().unwrap();
            assert_eq!(data.frame_command_count(2007), u32::MAX, "{profile:?}");
        }
    }

    #[test]
    fn a_copy_sent_straight_is_acked_to_the_player_who_sent_it() {
        // Slot 2 sends slot 1 its copy of the router's (slot 0's) count for
        // frame 40, as when it resends a frame to whoever is behind.
        let mut sender = ConnectionManager::new(NetworkTiming::RETAIL);
        sender.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
        sender.core.set_profile(NetProfile::Enhanced);
        let mut msg = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        msg.execution_frame = 40;
        msg.id = 777;
        msg.player_id = 0;
        sender.core.send_local_command_direct(&msg.shared(), bit(1));
        let queued = |cm: &ConnectionManager, to: usize| {
            cm.core.connections[to]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .filter(|n| n.command.command_type() == NetCommandType::FrameInfo)
                .count()
        };
        assert_eq!(queued(&sender, 1), 1);
        let copy = sender.core.connections[1]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .next()
            .unwrap()
            .clone();

        let acks = |cm: &ConnectionManager, to: usize| -> Vec<NetCommandMsg> {
            cm.core.connections[to]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .filter(|n| {
                    matches!(
                        n.command.command_type(),
                        NetCommandType::AckStage1
                            | NetCommandType::AckStage2
                            | NetCommandType::AckBoth
                    )
                })
                .map(|n| (*n.command).clone())
                .collect()
        };
        for (profile, to_sender, to_router) in
            [(NetProfile::Retail, 0, 1), (NetProfile::Enhanced, 1, 0)]
        {
            let mut receiver = ConnectionManager::new(NetworkTiming::RETAIL);
            receiver.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
            receiver.core.set_profile(profile);
            receiver.core.ack_command(&copy, Some(2));
            assert_eq!(acks(&receiver, 2).len(), to_sender, "{profile:?}");
            assert_eq!(acks(&receiver, 0).len(), to_router, "{profile:?}");
            if profile == NetProfile::Enhanced {
                // The ack takes the copy out of the sender's queue.
                let ack = acks(&receiver, 2).remove(0);
                assert_eq!(ack.command_type(), NetCommandType::AckStage1);
                sender.core.process_ack(&ack);
                assert_eq!(queued(&sender, 1), 0);
            }
        }
    }

    #[test]
    fn a_rejoiner_never_serves_frames_from_before_its_rejoin_point() {
        // Slot 1 rejoined at frame 200 and is now at 210; slot 2, behind at
        // frame 190, asks for the frames it lacks (a resend request, or
        // the disconnect screen's frame exchange).
        let mut rejoiner = ConnectionManager::new(NetworkTiming::RETAIL);
        rejoiner.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
        rejoiner.core.set_profile(NetProfile::Enhanced);
        rejoiner.core.reinit_frame_data();
        rejoiner.core.set_rejoined_from(200);
        rejoiner.core.logic_frame = 210;
        let queued = |cm: &ConnectionManager| -> Vec<u32> {
            cm.core.connections[2]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .map(|node| node.command.execution_frame)
                .collect()
        };
        rejoiner.core.send_frame_data_to_player(2, 190);
        let frames = queued(&rejoiner);
        // Frame infos for slots 0 and 1 of frames 200..210 only: frames
        // 190..199 would go out as empty, and slot 2 would run them so.
        assert_eq!(frames.len(), 2 * 10, "{frames:?}");
        assert!(
            frames.iter().all(|&f| (200..210).contains(&f)),
            "{frames:?}"
        );
    }

    #[test]
    fn a_rejoiner_acks_what_it_missed_to_the_survivor_who_served_it() {
        // Slot 2 serves slot 1's rejoin; slot 0 is the router. Slot 2 sends
        // slot 1 the router's count for frame 40 and its own.
        let mut survivor = ConnectionManager::new(NetworkTiming::RETAIL);
        survivor.core.parse_user_list(&game_info(&[0, 1, 2]), 2);
        survivor.core.set_profile(NetProfile::Enhanced);
        survivor
            .core
            .frame_data_mut(0)
            .unwrap()
            .set_frame_command_count(40, 0);
        survivor.core.begin_rejoin(1, 40);
        survivor.core.finish_rejoin(1, 40, 40, 40);
        let to_rejoiner = |cm: &ConnectionManager| -> Vec<NetCommandRef> {
            cm.core.connections[1]
                .as_ref()
                .unwrap()
                .queue()
                .iter()
                .cloned()
                .collect()
        };
        let copies = to_rejoiner(&survivor);
        assert_eq!(copies.len(), 2);

        // Each copy the rejoiner acks goes back to slot 2, which stops
        // resending it. (Retail's acks went to the router, so slot 2 resent
        // them until the game ended, and the rejoiner queued an ack for
        // every resend.)
        let mut rejoiner = ConnectionManager::new(NetworkTiming::RETAIL);
        rejoiner.core.parse_user_list(&game_info(&[0, 1, 2]), 1);
        rejoiner.core.set_profile(NetProfile::Enhanced);
        for copy in &copies {
            rejoiner.core.ack_command(copy, Some(2));
        }
        assert!(rejoiner.core.connections[0]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .next()
            .is_none());
        let acks: Vec<NetCommandRef> = rejoiner.core.connections[2]
            .as_ref()
            .unwrap()
            .queue()
            .iter()
            .cloned()
            .collect();
        assert_eq!(acks.len(), 2);
        for ack in &acks {
            survivor.core.process_ack(&ack.command);
        }
        assert!(to_rejoiner(&survivor).is_empty());
    }

    #[test]
    fn the_enhanced_disconnect_screen_comes_sooner() {
        let mut cm = ConnectionManager::new(NetworkTiming::RETAIL);
        assert_eq!(cm.core.disconnect_time(), 5000);
        assert_eq!(cm.core.disconnect_screen_notify_time(), 15000);
        cm.core.set_profile(NetProfile::Enhanced);
        assert_eq!(cm.core.disconnect_time(), 2500);
        assert_eq!(cm.core.disconnect_screen_notify_time(), 3000);
    }
}
