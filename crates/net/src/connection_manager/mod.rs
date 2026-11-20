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
//!
//! ## Where things are
//!
//! [`ConnectionCore`] holds the state; its methods are split by topic:
//!
//! - this file: the types, construction, accessors, and
//!   [`ConnectionManager`] itself (`update`, `doRelay`, `processNetCommand`,
//!   which dispatches each incoming command to the files below);
//! - `routing`: sending local commands, acks, relaying, keep-alives;
//! - `frames`: per-frame command counts, frame completion, frame resends;
//! - `run_ahead`: `updateRunAhead` and the latency and fps reports;
//! - `leave`: players leaving and the packet router changing;
//! - `chat_files`: chat, file transfer and load progress;
//! - `disconnect`: [`DisconnectManager`] (`DisconnectManager.cpp`);
//! - `mesh`, `rejoin`: the Enhanced mesh and mid-game rejoin (port
//!   additions).

use std::collections::BTreeMap;

use iron_dunes_formats::game_info::GameInfo;

use crate::command::{
    command_requires_ack, CommandIdGenerator, NetCommandBody, NetCommandMsg, NetCommandType,
    MAX_SLOTS,
};
use crate::command_list::{NetCommandList, NetCommandRef, NetCommandWrapperList};
use crate::connection::{Connection, User};
use crate::frame_data::{FrameDataManager, MAX_FRAMES_AHEAD};
use crate::frame_metrics::{FrameMetrics, NetMillis, NetworkTiming};
use crate::packet::NetPacket;
use crate::profile::{NetProfile, RunAheadHold};
use crate::rejoin_cut::{CutGate, CutServe};
use crate::transport::{Transport, TransportMessage};

mod chat_files;
mod disconnect;
mod frames;
mod leave;
mod mesh;
mod rejoin;
mod routing;
mod run_ahead;
#[cfg(test)]
mod tests;

pub use disconnect::{
    translated_slot_position, untranslated_slot_position, DisconnectManager, DisconnectState,
    DisconnectVote,
};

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
