//! Desync recovery: when the logic CRC exchange finds a mismatch, the host
//! copies its logic state to every other peer mid-game and lockstep goes on
//! from it. Not in retail, which shows its mismatch dialog, keeps playing a
//! diverged game and stops comparing CRCs. The simulation stays
//! retail-exact: recovery only replaces a diverged state by the host's, it
//! never changes how a frame is computed.
//!
//! The logic's side is the [`StateSnapshot`] trait (capture the full logic
//! state between frames, restore it mid-game, compute the logic CRC); the
//! save system implements it. Everything else (the barrier, the transfer,
//! the CRC proof, the resume) is here and works on any implementation.
//!
//! ## Which state wins
//!
//! The **host**, the packet router ([`Network::packet_router_slot`], slot 0
//! unless it left). With two players a mismatch cannot say who is wrong,
//! so any fixed choice is as good as a vote, and every peer knows the
//! router without a round trip.
//!
//! ## Protocol
//!
//! 1. **Freeze at a deterministic barrier.** `MSG_LOGIC_CRC` is an ordinary
//!    frame-synchronised command, so every peer compares the same CRCs while
//!    executing the same frame `M` and sees the mismatch there. Each peer
//!    calls [`Recovery::begin`] right after executing `M` with the barrier
//!    `F = M + 1` and stops running logic frames (it only services the
//!    network, `Network::liteupdate`) until [`Recovery::is_frozen`] clears.
//!    No peer can have executed `F` yet: each stops on its own detection,
//!    and detection happens on `M` everywhere. The barrier frame is also
//!    the session id on the wire.
//! 2. **Hello.** Each client sends `Hello { last_execution_frame }` to the
//!    host until the offer comes.
//! 3. **Capture and offer.** The host captures its state at `F`
//!    ([`StateSnapshot::capture`]) with its logic CRC
//!    ([`StateSnapshot::crc`]) and a 64-bit FNV-1a hash of the bytes. Once
//!    every client has said hello it fixes the CRC quiet window `Q` (below)
//!    and sends each client an `Offer` (length, chunk count, hash, CRC, `Q`)
//!    until the client acks it.
//! 4. **Chunks.** The state goes as `Chunk`s of up to [`CHUNK_DATA`] bytes,
//!    at most [`RecoveryConfig::window`] unacked and
//!    [`RecoveryConfig::burst`] per poll. The client acks with the count of
//!    chunks it holds contiguously from 0 plus a bitmap of the next 1024
//!    (selective ack), so a lost chunk costs one resend and a stalled link
//!    resumes where it stopped instead of restarting. Progress is reported
//!    in [`RecoveryEvent::Progress`].
//! 5. **Restore and prove.** With every chunk in, the client checks the
//!    hash, restores ([`StateSnapshot::restore`]) and compares its logic CRC
//!    with the host's, then reports `Restored { status, crc }` until the
//!    host answers.
//! 6. **Resume barrier.** The host resumes once every client has reported
//!    (or failed) and answers each good report with `Resume`; a client
//!    resumes on `Resume`. Both then execute `F` from the same state. The
//!    host keeps answering a late `Restored` with `Resume` after it has
//!    moved on, and lockstep itself holds it at most a run-ahead past `F`
//!    until the client's commands come.
//!
//! **Commands past the barrier are kept.** Every command for `F` onwards
//! that any peer sent before freezing is already in every peer's frame data
//! (lockstep is unchanged: no command is dropped, re-sent or re-timed), and
//! the commands do not depend on the state they were issued from, so the
//! recovered peers execute identical command lists on identical states.
//!
//! **CRC quiet window.** The logic CRCs sent before the freeze describe
//! pre-recovery states and some execute after `F`; a diverged peer's would
//! report the old desync again. Every command sent before the freeze has
//! an execution frame at most its sender's `m_lastExecutionFrame` at the
//! freeze, so the host takes `Q` = the largest of its own and the clients'
//! (from their hellos) and every peer skips the CRC comparison on frames up
//! to `Q` ([`Recovery::crc_check_armed`]). The first CRC that executes after
//! `Q` proves the recovery.
//!
//! ## Failures
//!
//! - **Stall timeout**: no progress (a first hello, an ack of a new chunk,
//!   a report, the offer, a new chunk, the resume) for
//!   [`RecoveryConfig::stall_timeout_ms`] fails the session on that side.
//! - **Peer lost**: a client whose connection the network dropped fails;
//!   the client fails when the host is gone.
//! - **CRC still mismatched** after the restore (a lossy save/load), a hash
//!   mismatch or a restore error: the client reports it and fails, the host
//!   fails that client.
//!
//! A failed session unfreezes too and the game carries on diverged, as
//! retail's would; the caller shows retail's mismatch dialog. Each desync
//! is one attempt, and a successful recovery resets the count: after
//! [`RecoveryConfig::max_attempts`] failed sessions in a row recovery gives
//! up for the game ([`RecoveryEvent::GaveUp`]) and the caller falls back to
//! retail's behaviour (stop comparing). Only consecutive failures count
//! because a recovered game is as good as a fresh one: a long game may
//! desync and recover any number of times, while a save/load that keeps
//! failing (or a peer that cannot take the state) stops wasting freezes.
//!
//! ## Why UDP and not the rejoin TCP channel
//!
//! The rejoin channel ([`crate::rejoin`]) runs from the returning process
//! to a survivor's listener; here the host pushes to clients that are
//! already in the game, over the game socket and the connection addresses
//! lockstep has proven reachable both ways, so nothing new must get through
//! a firewall. The frozen lockstep leaves that link idle, the transport's
//! CRC already protects each datagram, and the chunked, selectively acked
//! transfer runs through the same `IncomingFilter`, so the link simulator
//! ([`crate::link_sim`]) tests it under loss, jitter and outages.
//!
//! Recovery packets are datagrams on the game port, encrypted and CRC'd like
//! retail's, whose payload starts with [`RECOVERY_MAGIC`] (`0xFF` is never a
//! retail packet's first field tag). `ConnectionManager::doRelay` sets them
//! aside before parsing. Only peers in a game where every human advertised
//! [`CAP_RECOVERY`] send them, so a retail peer never sees one.
//!
//! ## Wire
//!
//! Every packet: [`RECOVERY_MAGIC`], a `u8` version, a `u8` kind, the
//! session (the barrier frame, `u32`), then the body; integers
//! little-endian.
//!
//! | kind | name     | body |
//! |------|----------|------|
//! | 1    | Hello    | `u32` last execution frame |
//! | 2    | Offer    | `u32` length, `u16` chunk length, `u32` chunks, `u64` hash, `u32` CRC, `u32` quiet-until |
//! | 3    | Chunk    | `u32` index, data |
//! | 4    | Ack      | `u32` contiguous count, `u16` bitmap bytes, bitmap (bit `i` = chunk count + `i`) |
//! | 5    | Restored | `u8` status (0 ok, 1 CRC mismatch, 2 hash mismatch, 3 restore error), `u32` CRC |
//! | 6    | Resume   | |
//! | 7    | Abort    | `u8` reason |

use std::io;

use crate::command::MAX_SLOTS;
use crate::network::Network;
use crate::profile::{Capabilities, CAP_RECOVERY};
use crate::transport::MAX_PACKET_SIZE;

/// The logic state the save system provides: the boundary desync recovery
/// needs from it.
pub trait StateSnapshot {
    /// The full logic state between frames: everything a later
    /// `GameLogic::update` reads, after the frame before `frame` ran and
    /// before `frame` runs. Must not change the state.
    fn capture(&mut self, frame: u32) -> Vec<u8>;
    /// Replaces the running logic state with `bytes` from
    /// [`StateSnapshot::capture`] of `frame` on another peer; afterwards the
    /// logic runs `frame` next. On error the state should be left as it
    /// was.
    fn restore(&mut self, frame: u32, bytes: &[u8]) -> io::Result<()>;
    /// The logic CRC (`GameLogic::getCRC`) of the current state, as the CRC
    /// exchange computes it.
    fn crc(&self) -> u32;
}

/// The first bytes of a recovery packet's payload.
pub const RECOVERY_MAGIC: [u8; 4] = [0xFF, b'I', b'D', b'R'];
/// The protocol version.
pub const RECOVERY_VERSION: u8 = 1;
/// Magic, version, kind, session.
const HEADER_LEN: usize = 10;
/// The header and a chunk index.
pub const CHUNK_HEADER_LEN: usize = HEADER_LEN + 4;
/// State bytes per chunk: a chunk fills a retail-sized datagram.
pub const CHUNK_DATA: usize = MAX_PACKET_SIZE - CHUNK_HEADER_LEN;
/// The largest state accepted.
pub const MAX_STATE_LEN: u32 = 256 << 20;
/// Bytes of selective-ack bitmap in an ack (1024 chunks).
pub const ACK_BITMAP_BYTES: usize = 128;

const KIND_HELLO: u8 = 1;
const KIND_OFFER: u8 = 2;
const KIND_CHUNK: u8 = 3;
const KIND_ACK: u8 = 4;
const KIND_RESTORED: u8 = 5;
const KIND_RESUME: u8 = 6;
const KIND_ABORT: u8 = 7;

/// `Restored` status: the restored state's CRC is the host's.
pub const RESTORED_OK: u8 = 0;
/// `Restored` status: the restored state's CRC differs.
pub const RESTORED_CRC_MISMATCH: u8 = 1;
/// `Restored` status: the received bytes' hash differs.
pub const RESTORED_HASH_MISMATCH: u8 = 2;
/// `Restored` status: [`StateSnapshot::restore`] failed.
pub const RESTORED_ERROR: u8 = 3;

/// Whether a received payload is a recovery packet.
pub fn is_recovery_packet(data: &[u8]) -> bool {
    data.len() >= HEADER_LEN && data[..4] == RECOVERY_MAGIC
}

/// Whether a game whose humans share `caps` (the lobby's AND of every
/// human's flags) may run desync recovery.
pub fn recovery_negotiated(caps: Capabilities) -> bool {
    caps.has(CAP_RECOVERY)
}

/// 64-bit FNV-1a: the transfer's end-to-end check.
pub fn state_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// What the host offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub total_len: u32,
    pub chunk_len: u16,
    pub chunks: u32,
    pub hash: u64,
    /// The host's logic CRC of the state.
    pub crc: u32,
    /// CRC comparisons on frames up to this one are skipped.
    pub quiet_until: u32,
}

/// One recovery packet's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryPacket {
    Hello { last_exec: u32 },
    Offer(Offer),
    Chunk { index: u32, data: Vec<u8> },
    Ack { received: u32, bitmap: Vec<u8> },
    Restored { status: u8, crc: u32 },
    Resume,
    Abort { reason: u8 },
}

impl RecoveryPacket {
    /// The payload for session `session`.
    pub fn encode(&self, session: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(&RECOVERY_MAGIC);
        out.push(RECOVERY_VERSION);
        let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        let kind = match self {
            RecoveryPacket::Hello { .. } => KIND_HELLO,
            RecoveryPacket::Offer(_) => KIND_OFFER,
            RecoveryPacket::Chunk { .. } => KIND_CHUNK,
            RecoveryPacket::Ack { .. } => KIND_ACK,
            RecoveryPacket::Restored { .. } => KIND_RESTORED,
            RecoveryPacket::Resume => KIND_RESUME,
            RecoveryPacket::Abort { .. } => KIND_ABORT,
        };
        out.push(kind);
        put(&mut out, session);
        match self {
            RecoveryPacket::Hello { last_exec } => put(&mut out, *last_exec),
            RecoveryPacket::Offer(o) => {
                put(&mut out, o.total_len);
                out.extend_from_slice(&o.chunk_len.to_le_bytes());
                put(&mut out, o.chunks);
                out.extend_from_slice(&o.hash.to_le_bytes());
                put(&mut out, o.crc);
                put(&mut out, o.quiet_until);
            }
            RecoveryPacket::Chunk { index, data } => {
                put(&mut out, *index);
                out.extend_from_slice(data);
            }
            RecoveryPacket::Ack { received, bitmap } => {
                put(&mut out, *received);
                out.extend_from_slice(&(bitmap.len() as u16).to_le_bytes());
                out.extend_from_slice(bitmap);
            }
            RecoveryPacket::Restored { status, crc } => {
                out.push(*status);
                put(&mut out, *crc);
            }
            RecoveryPacket::Resume => {}
            RecoveryPacket::Abort { reason } => out.push(*reason),
        }
        out
    }

    /// Parses a payload: `(session, packet)`, or `None` when it is not a
    /// well-formed recovery packet of this version.
    pub fn decode(data: &[u8]) -> Option<(u32, RecoveryPacket)> {
        if !is_recovery_packet(data) || data[4] != RECOVERY_VERSION {
            return None;
        }
        let kind = data[5];
        let session = u32::from_le_bytes(data[6..10].try_into().ok()?);
        let body = &data[HEADER_LEN..];
        let u32_at = |at: usize| -> Option<u32> {
            Some(u32::from_le_bytes(body.get(at..at + 4)?.try_into().ok()?))
        };
        let packet = match kind {
            KIND_HELLO => RecoveryPacket::Hello {
                last_exec: u32_at(0)?,
            },
            KIND_OFFER => RecoveryPacket::Offer(Offer {
                total_len: u32_at(0)?,
                chunk_len: u16::from_le_bytes(body.get(4..6)?.try_into().ok()?),
                chunks: u32_at(6)?,
                hash: u64::from_le_bytes(body.get(10..18)?.try_into().ok()?),
                crc: u32_at(18)?,
                quiet_until: u32_at(22)?,
            }),
            KIND_CHUNK => RecoveryPacket::Chunk {
                index: u32_at(0)?,
                data: body.get(4..)?.to_vec(),
            },
            KIND_ACK => {
                let len = usize::from(u16::from_le_bytes(body.get(4..6)?.try_into().ok()?));
                RecoveryPacket::Ack {
                    received: u32_at(0)?,
                    bitmap: body.get(6..6 + len)?.to_vec(),
                }
            }
            KIND_RESTORED => RecoveryPacket::Restored {
                status: *body.first()?,
                crc: u32_at(1)?,
            },
            KIND_RESUME => RecoveryPacket::Resume,
            KIND_ABORT => RecoveryPacket::Abort {
                reason: *body.first()?,
            },
            _ => return None,
        };
        Some((session, packet))
    }
}

/// Timers and limits; times are on the caller's millisecond clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryConfig {
    /// Resend interval for control messages and unacked chunks.
    pub resend_ms: u64,
    /// A session with no progress for this long fails.
    pub stall_timeout_ms: u64,
    /// Most chunks in flight (sent, unacked) per client.
    pub window: u32,
    /// Most chunks sent per poll, all clients together (the transport's
    /// out table has 128 slots, shared with lockstep).
    pub burst: u32,
    /// Failed sessions in a row before giving up for the game (a
    /// successful one resets the count).
    pub max_attempts: u32,
}

impl Default for RecoveryConfig {
    fn default() -> Self {
        Self {
            resend_ms: 100,
            stall_timeout_ms: 10_000,
            window: 512,
            burst: 48,
            max_attempts: 3,
        }
    }
}

/// Which side of a session this peer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryRole {
    /// The packet router: its state wins.
    Host,
    /// Receives the host's state.
    Client,
}

/// Why a session failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryFailure {
    /// No progress for the stall timeout.
    Timeout,
    /// The network dropped this peer.
    PeerLost { slot: u32 },
    /// The restored state's CRC is not the host's (save/load is lossy).
    RestoredCrcMismatch { expected: u32, got: u32 },
    /// The received bytes' hash is not the host's.
    HashMismatch,
    /// [`StateSnapshot::restore`] failed.
    RestoreError,
    /// The host gave the session up.
    Aborted,
}

impl RecoveryFailure {
    fn reason_code(self) -> u8 {
        match self {
            RecoveryFailure::Timeout => 1,
            RecoveryFailure::PeerLost { .. } => 2,
            RecoveryFailure::RestoredCrcMismatch { .. } => 3,
            RecoveryFailure::HashMismatch => 4,
            RecoveryFailure::RestoreError => 5,
            RecoveryFailure::Aborted => 6,
        }
    }
}

/// What a [`Recovery`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryEvent {
    /// A session began; the game is frozen before `frame`.
    Started { frame: u32, role: RecoveryRole },
    /// Transfer progress to (host) or from (client) `slot`, in chunks;
    /// reported every tenth.
    Progress { slot: u32, chunks: u32, total: u32 },
    /// Every peer runs `frame` from the host's state. CRC comparisons on
    /// frames up to `quiet_until` are skipped.
    Done { frame: u32, quiet_until: u32 },
    /// The session failed; the game carries on diverged.
    Failed {
        frame: u32,
        failure: RecoveryFailure,
    },
    /// No more recoveries this game (`max_attempts` failures in a row).
    GaveUp,
}

struct Image {
    bytes: Vec<u8>,
    hash: u64,
    crc: u32,
    chunks: u32,
}

struct HostClient {
    slot: u32,
    hello: Option<u32>,
    last_progress: u64,
    last_offer: Option<u64>,
    offer_acked: bool,
    acked: Vec<bool>,
    acked_count: u32,
    sent_at: Vec<u64>,
    base: u32,
    next_new: u32,
    result: Option<Result<(), RecoveryFailure>>,
    reported: u32,
}

struct HostSession {
    frame: u32,
    own_last_exec: u32,
    image: Option<Image>,
    quiet_until: Option<u32>,
    clients: Vec<HostClient>,
}

struct ClientSession {
    frame: u32,
    host: u32,
    last_exec: u32,
    last_progress: u64,
    last_hello: Option<u64>,
    offer: Option<Offer>,
    buf: Vec<u8>,
    received: Vec<bool>,
    contiguous: u32,
    count: u32,
    last_ack: Option<u64>,
    ack_due: bool,
    restored: Option<u32>,
    last_restored: Option<u64>,
    reported: u32,
}

enum Session {
    Host(HostSession),
    Client(ClientSession),
}

impl Session {
    fn frame(&self) -> u32 {
        match self {
            Session::Host(h) => h.frame,
            Session::Client(c) => c.frame,
        }
    }
}

/// A finished session, kept to answer late packets.
struct Finished {
    frame: u32,
    host: bool,
    /// Slots (host side) whose restore succeeded.
    ok_slots: u8,
}

/// How a session ended, for the bookkeeping in [`Recovery::finish`].
struct Outcome {
    result: Result<(), RecoveryFailure>,
    quiet_until: u32,
    ok_slots: u8,
}

/// Desync recovery for one game: drives sessions and answers late packets.
/// The game loop owns one when [`recovery_negotiated`] and calls
/// [`Recovery::poll`] after every network update.
pub struct Recovery {
    config: RecoveryConfig,
    session: Option<Session>,
    finished: Option<Finished>,
    /// Sessions since the last successful one.
    attempts: u32,
    gave_up: bool,
    quiet_until: Option<u32>,
    events: Vec<RecoveryEvent>,
}

impl Recovery {
    pub fn new(config: RecoveryConfig) -> Self {
        Self {
            config,
            session: None,
            finished: None,
            attempts: 0,
            gave_up: false,
            quiet_until: None,
            events: Vec::new(),
        }
    }

    /// A session is running: the caller runs no logic frame (it only
    /// services the network) until this clears.
    pub fn is_frozen(&self) -> bool {
        self.session.is_some()
    }

    /// Recovery gave up for this game.
    pub fn gave_up(&self) -> bool {
        self.gave_up
    }

    /// Whether the CRC comparison on `frame` counts: false inside the
    /// quiet window after a recovery (see the module docs).
    pub fn crc_check_armed(&self, frame: u32) -> bool {
        self.quiet_until.is_none_or(|q| frame > q)
    }

    /// The running session's transfer so far, in chunks: `(done, total)`
    /// (the host counts what every client acked; `None` before the host
    /// has captured or the client has the offer).
    pub fn progress(&self) -> Option<(u32, u32)> {
        match self.session.as_ref()? {
            Session::Host(h) => {
                let image = h.image.as_ref()?;
                let done = h.clients.iter().map(|c| c.acked_count).min().unwrap_or(0);
                Some((done, image.chunks))
            }
            Session::Client(c) => c.offer.map(|o| (c.count, o.chunks)),
        }
    }

    /// The events since the last call.
    pub fn take_events(&mut self) -> Vec<RecoveryEvent> {
        std::mem::take(&mut self.events)
    }

    /// Starts a session at barrier `frame` (the frame after the one whose
    /// CRC comparison failed). False when no session can run: one is
    /// running, the attempts are used up, or there is nobody to recover
    /// with; the caller then behaves as retail.
    pub fn begin(&mut self, net: &Network, frame: u32, now_ms: u64) -> bool {
        if self.session.is_some() {
            return false;
        }
        if self.attempts >= self.config.max_attempts {
            if !self.gave_up {
                self.gave_up = true;
                self.events.push(RecoveryEvent::GaveUp);
            }
            return false;
        }
        let local = net.local_player_id();
        let router = net.packet_router_slot();
        let last_exec = net.last_execution_frame();
        let session = if router == local {
            let clients: Vec<HostClient> = (0..MAX_SLOTS as u32)
                .filter(|&s| s != local && net.is_player_connected(s))
                .map(|slot| HostClient {
                    slot,
                    hello: None,
                    last_progress: now_ms,
                    last_offer: None,
                    offer_acked: false,
                    acked: Vec::new(),
                    acked_count: 0,
                    sent_at: Vec::new(),
                    base: 0,
                    next_new: 0,
                    result: None,
                    reported: u32::MAX,
                })
                .collect();
            if clients.is_empty() {
                return false;
            }
            Session::Host(HostSession {
                frame,
                own_last_exec: last_exec,
                image: None,
                quiet_until: None,
                clients,
            })
        } else {
            if !net.is_player_connected(router) {
                return false;
            }
            Session::Client(ClientSession {
                frame,
                host: router,
                last_exec,
                last_progress: now_ms,
                last_hello: None,
                offer: None,
                buf: Vec::new(),
                received: Vec::new(),
                contiguous: 0,
                count: 0,
                last_ack: None,
                ack_due: false,
                restored: None,
                last_restored: None,
                reported: u32::MAX,
            })
        };
        let role = match session {
            Session::Host(_) => RecoveryRole::Host,
            Session::Client(_) => RecoveryRole::Client,
        };
        self.attempts += 1;
        self.session = Some(session);
        self.events.push(RecoveryEvent::Started { frame, role });
        true
    }

    /// Handles the received recovery packets and moves the session on.
    /// Call after every `Network::update` or `liteupdate`, frozen or not
    /// (a host answers late reports after it resumed).
    pub fn poll(&mut self, net: &mut Network, snapshot: &mut dyn StateSnapshot, now_ms: u64) {
        let mut mine = Vec::new();
        let active = self.session.as_ref().map(Session::frame);
        for (slot, data) in net.take_side_packets() {
            let Some((session, packet)) = RecoveryPacket::decode(&data) else {
                continue;
            };
            if Some(session) == active {
                mine.push((slot, packet));
            } else {
                self.answer_late(net, slot, session, &packet);
            }
        }
        let outcome = match self.session.as_mut() {
            Some(Session::Host(h)) => {
                h.poll(net, snapshot, &self.config, mine, now_ms, &mut self.events)
            }
            Some(Session::Client(c)) => {
                c.poll(net, snapshot, &self.config, mine, now_ms, &mut self.events)
            }
            None => None,
        };
        if let Some(outcome) = outcome {
            self.finish(outcome);
        }
    }

    fn finish(&mut self, outcome: Outcome) {
        let Some(session) = self.session.take() else {
            return;
        };
        let frame = session.frame();
        self.quiet_until = Some(outcome.quiet_until.max(self.quiet_until.unwrap_or(0)));
        self.finished = Some(Finished {
            frame,
            host: matches!(session, Session::Host(_)),
            ok_slots: outcome.ok_slots,
        });
        if outcome.result.is_ok() {
            self.attempts = 0;
        }
        self.events.push(match outcome.result {
            Ok(()) => RecoveryEvent::Done {
                frame,
                quiet_until: outcome.quiet_until,
            },
            Err(failure) => RecoveryEvent::Failed { frame, failure },
        });
    }

    /// A packet for a session that is not running: the host repeats its
    /// verdict on a finished one; anything else is stale.
    fn answer_late(&mut self, net: &mut Network, slot: u32, session: u32, packet: &RecoveryPacket) {
        let Some(finished) = &self.finished else {
            return;
        };
        if !finished.host || finished.frame != session {
            return;
        }
        if matches!(
            packet,
            RecoveryPacket::Restored { .. } | RecoveryPacket::Hello { .. }
        ) {
            let answer = if finished.ok_slots & (1 << slot) != 0 {
                RecoveryPacket::Resume
            } else {
                RecoveryPacket::Abort {
                    reason: RecoveryFailure::Aborted.reason_code(),
                }
            };
            net.send_side_packet(slot, &answer.encode(session));
        }
    }
}

/// Every tenth of the transfer, once.
fn progress_step(done: u32, total: u32) -> u32 {
    if total == 0 {
        10
    } else {
        (u64::from(done) * 10 / u64::from(total)) as u32
    }
}

impl HostSession {
    fn poll(
        &mut self,
        net: &mut Network,
        snapshot: &mut dyn StateSnapshot,
        config: &RecoveryConfig,
        packets: Vec<(u32, RecoveryPacket)>,
        now: u64,
        events: &mut Vec<RecoveryEvent>,
    ) -> Option<Outcome> {
        let frame = self.frame;
        if self.image.is_none() {
            let bytes = snapshot.capture(frame);
            let chunks = bytes.len().div_ceil(CHUNK_DATA) as u32;
            self.image = Some(Image {
                hash: state_hash(&bytes),
                crc: snapshot.crc(),
                chunks,
                bytes,
            });
            for client in &mut self.clients {
                client.acked = vec![false; chunks as usize];
                client.sent_at = vec![0; chunks as usize];
            }
        }
        let image = self.image.as_ref().expect("captured");

        for (slot, packet) in packets {
            let Some(client) = self.clients.iter_mut().find(|c| c.slot == slot) else {
                continue;
            };
            if client.result.is_some() {
                continue;
            }
            match packet {
                RecoveryPacket::Hello { last_exec } => {
                    if client.hello.is_none() {
                        client.hello = Some(last_exec);
                        client.last_progress = now;
                    }
                }
                RecoveryPacket::Ack { received, bitmap } => {
                    if self.quiet_until.is_none() {
                        continue;
                    }
                    if !client.offer_acked {
                        client.offer_acked = true;
                        client.last_progress = now;
                    }
                    let base = client.base;
                    let mut mark = |index: u32| {
                        if let Some(acked) = client.acked.get_mut(index as usize) {
                            if !*acked {
                                *acked = true;
                                client.acked_count += 1;
                                client.last_progress = now;
                            }
                        }
                    };
                    for index in base..received.min(image.chunks) {
                        mark(index);
                    }
                    for (byte_index, byte) in bitmap.iter().enumerate() {
                        for bit in 0..8 {
                            if byte & (1 << bit) != 0 {
                                mark(received.saturating_add((byte_index * 8 + bit) as u32));
                            }
                        }
                    }
                    while client.base < image.chunks && client.acked[client.base as usize] {
                        client.base += 1;
                    }
                }
                RecoveryPacket::Restored { status, crc } => {
                    client.last_progress = now;
                    client.result = Some(match status {
                        RESTORED_OK if crc == image.crc => Ok(()),
                        RESTORED_OK | RESTORED_CRC_MISMATCH => {
                            Err(RecoveryFailure::RestoredCrcMismatch {
                                expected: image.crc,
                                got: crc,
                            })
                        }
                        RESTORED_HASH_MISMATCH => Err(RecoveryFailure::HashMismatch),
                        _ => Err(RecoveryFailure::RestoreError),
                    });
                }
                _ => {}
            }
        }

        for client in &mut self.clients {
            if client.result.is_some() {
                continue;
            }
            if !net.is_player_connected(client.slot) {
                client.result = Some(Err(RecoveryFailure::PeerLost { slot: client.slot }));
            } else if now.saturating_sub(client.last_progress) > config.stall_timeout_ms {
                client.result = Some(Err(RecoveryFailure::Timeout));
            }
        }

        if self.quiet_until.is_none()
            && self
                .clients
                .iter()
                .all(|c| c.result.is_some() || c.hello.is_some())
        {
            let clients_max = self.clients.iter().filter_map(|c| c.hello).max();
            self.quiet_until = Some(self.own_last_exec.max(clients_max.unwrap_or(0)));
        }

        if let Some(quiet_until) = self.quiet_until {
            let offer = RecoveryPacket::Offer(Offer {
                total_len: image.bytes.len() as u32,
                chunk_len: CHUNK_DATA as u16,
                chunks: image.chunks,
                hash: image.hash,
                crc: image.crc,
                quiet_until,
            })
            .encode(frame);
            let mut budget = config.burst;
            for client in self.clients.iter_mut().filter(|c| c.result.is_none()) {
                if !client.offer_acked {
                    if client
                        .last_offer
                        .is_none_or(|at| now.saturating_sub(at) >= config.resend_ms)
                        && net.send_side_packet(client.slot, &offer)
                    {
                        client.last_offer = Some(now);
                    }
                    continue;
                }
                client.send_chunks(net, image, frame, config, now, &mut budget);
                let step = progress_step(client.acked_count, image.chunks);
                if step != client.reported {
                    client.reported = step;
                    events.push(RecoveryEvent::Progress {
                        slot: client.slot,
                        chunks: client.acked_count,
                        total: image.chunks,
                    });
                }
            }
        }

        if self.clients.iter().any(|c| c.result.is_none()) {
            return None;
        }
        // Everyone reported or failed: the resume barrier.
        let mut ok_slots = 0u8;
        let mut result = Ok(());
        for client in &self.clients {
            let answer = match client.result.expect("all done") {
                Ok(()) => {
                    ok_slots |= 1u8 << client.slot;
                    RecoveryPacket::Resume
                }
                Err(failure) => {
                    if result.is_ok() {
                        result = Err(failure);
                    }
                    RecoveryPacket::Abort {
                        reason: failure.reason_code(),
                    }
                }
            };
            net.send_side_packet(client.slot, &answer.encode(frame));
        }
        Some(Outcome {
            result,
            quiet_until: self.quiet_until.unwrap_or(self.own_last_exec),
            ok_slots,
        })
    }
}

impl HostClient {
    /// Resends what timed out, then new chunks inside the window.
    fn send_chunks(
        &mut self,
        net: &mut Network,
        image: &Image,
        session: u32,
        config: &RecoveryConfig,
        now: u64,
        budget: &mut u32,
    ) {
        let send = |net: &mut Network, index: u32| {
            let start = index as usize * CHUNK_DATA;
            let end = (start + CHUNK_DATA).min(image.bytes.len());
            let packet = RecoveryPacket::Chunk {
                index,
                data: image.bytes[start..end].to_vec(),
            };
            net.send_side_packet(self.slot, &packet.encode(session))
        };
        let mut index = self.base;
        while index < self.next_new && *budget > 0 {
            let i = index as usize;
            if !self.acked[i] && now.saturating_sub(self.sent_at[i]) >= config.resend_ms {
                if !send(net, index) {
                    return;
                }
                self.sent_at[i] = now;
                *budget -= 1;
            }
            index += 1;
        }
        while self.next_new < image.chunks
            && self.next_new < self.base.saturating_add(config.window)
            && *budget > 0
        {
            let i = self.next_new as usize;
            if !self.acked[i] {
                if !send(net, self.next_new) {
                    return;
                }
                self.sent_at[i] = now;
                *budget -= 1;
            }
            self.next_new += 1;
        }
    }
}

impl ClientSession {
    fn poll(
        &mut self,
        net: &mut Network,
        snapshot: &mut dyn StateSnapshot,
        config: &RecoveryConfig,
        packets: Vec<(u32, RecoveryPacket)>,
        now: u64,
        events: &mut Vec<RecoveryEvent>,
    ) -> Option<Outcome> {
        let frame = self.frame;
        let quiet = |s: &Self| {
            s.offer
                .map_or(s.last_exec, |o| o.quiet_until.max(s.last_exec))
        };
        for (slot, packet) in packets {
            if slot != self.host {
                continue;
            }
            match packet {
                RecoveryPacket::Offer(offer) => {
                    if self.offer.is_none() {
                        let valid = offer.total_len <= MAX_STATE_LEN
                            && offer.chunk_len > 0
                            && usize::from(offer.chunk_len) <= CHUNK_DATA
                            && offer.chunks == offer.total_len.div_ceil(u32::from(offer.chunk_len));
                        if !valid {
                            continue;
                        }
                        self.offer = Some(offer);
                        self.buf = vec![0; offer.total_len as usize];
                        self.received = vec![false; offer.chunks as usize];
                        self.last_progress = now;
                    }
                    self.ack_due = true;
                }
                RecoveryPacket::Chunk { index, data } => {
                    let Some(offer) = self.offer else {
                        continue;
                    };
                    self.ack_due = true;
                    if index >= offer.chunks || self.received[index as usize] {
                        continue;
                    }
                    let chunk_len = usize::from(offer.chunk_len);
                    let start = index as usize * chunk_len;
                    let end = (start + chunk_len).min(self.buf.len());
                    if data.len() != end - start {
                        continue;
                    }
                    self.buf[start..end].copy_from_slice(&data);
                    self.received[index as usize] = true;
                    self.count += 1;
                    self.last_progress = now;
                    while (self.contiguous as usize) < self.received.len()
                        && self.received[self.contiguous as usize]
                    {
                        self.contiguous += 1;
                    }
                }
                RecoveryPacket::Resume => {
                    if self.restored.is_some() {
                        return Some(Outcome {
                            result: Ok(()),
                            quiet_until: quiet(self),
                            ok_slots: 0,
                        });
                    }
                }
                RecoveryPacket::Abort { .. } => {
                    return Some(Outcome {
                        result: Err(RecoveryFailure::Aborted),
                        quiet_until: quiet(self),
                        ok_slots: 0,
                    });
                }
                _ => {}
            }
        }

        if !net.is_player_connected(self.host) {
            return Some(Outcome {
                result: Err(RecoveryFailure::PeerLost { slot: self.host }),
                quiet_until: quiet(self),
                ok_slots: 0,
            });
        }
        if now.saturating_sub(self.last_progress) > config.stall_timeout_ms {
            // Restored and verified, but the host's resume never came: our
            // state is the host's, so play on.
            let result = if self.restored.is_some() {
                Ok(())
            } else {
                Err(RecoveryFailure::Timeout)
            };
            return Some(Outcome {
                result,
                quiet_until: quiet(self),
                ok_slots: 0,
            });
        }

        let Some(offer) = self.offer else {
            if self
                .last_hello
                .is_none_or(|at| now.saturating_sub(at) >= config.resend_ms)
            {
                let hello = RecoveryPacket::Hello {
                    last_exec: self.last_exec,
                };
                if net.send_side_packet(self.host, &hello.encode(frame)) {
                    self.last_hello = Some(now);
                }
            }
            return None;
        };

        if self.restored.is_none() && self.count == offer.chunks {
            let (status, crc) = if state_hash(&self.buf) != offer.hash {
                (RESTORED_HASH_MISMATCH, 0)
            } else if snapshot.restore(frame, &self.buf).is_err() {
                (RESTORED_ERROR, 0)
            } else {
                let crc = snapshot.crc();
                let status = if crc == offer.crc {
                    RESTORED_OK
                } else {
                    RESTORED_CRC_MISMATCH
                };
                (status, crc)
            };
            self.buf = Vec::new();
            self.last_progress = now;
            if status != RESTORED_OK {
                // Tell the host (a few copies; it times out otherwise) and
                // give up: the game carries on diverged.
                let report = RecoveryPacket::Restored { status, crc }.encode(frame);
                for _ in 0..3 {
                    net.send_side_packet(self.host, &report);
                }
                let failure = match status {
                    RESTORED_HASH_MISMATCH => RecoveryFailure::HashMismatch,
                    RESTORED_ERROR => RecoveryFailure::RestoreError,
                    _ => RecoveryFailure::RestoredCrcMismatch {
                        expected: offer.crc,
                        got: crc,
                    },
                };
                return Some(Outcome {
                    result: Err(failure),
                    quiet_until: quiet(self),
                    ok_slots: 0,
                });
            }
            self.restored = Some(crc);
        }

        if let Some(crc) = self.restored {
            if self
                .last_restored
                .is_none_or(|at| now.saturating_sub(at) >= config.resend_ms)
            {
                let report = RecoveryPacket::Restored {
                    status: RESTORED_OK,
                    crc,
                };
                if net.send_side_packet(self.host, &report.encode(frame)) {
                    self.last_restored = Some(now);
                }
            }
            return None;
        }

        if self.ack_due
            || self
                .last_ack
                .is_none_or(|at| now.saturating_sub(at) >= config.resend_ms)
        {
            let mut bitmap = vec![0u8; ACK_BITMAP_BYTES];
            for (bit, slot) in bitmap.iter_mut().enumerate() {
                for b in 0..8 {
                    let index = self.contiguous as usize + bit * 8 + b;
                    if self.received.get(index) == Some(&true) {
                        *slot |= 1 << b;
                    }
                }
            }
            let ack = RecoveryPacket::Ack {
                received: self.contiguous,
                bitmap,
            };
            if net.send_side_packet(self.host, &ack.encode(frame)) {
                self.last_ack = Some(now);
                self.ack_due = false;
            }
        }
        let step = progress_step(self.count, offer.chunks);
        if step != self.reported {
            self.reported = step;
            events.push(RecoveryEvent::Progress {
                slot: self.host,
                chunks: self.count,
                total: offer.chunks,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_round_trip() {
        let packets = [
            RecoveryPacket::Hello { last_exec: 1234 },
            RecoveryPacket::Offer(Offer {
                total_len: 4_000_000,
                chunk_len: CHUNK_DATA as u16,
                chunks: 4_000_000u32.div_ceil(CHUNK_DATA as u32),
                hash: 0x0123_4567_89ab_cdef,
                crc: 0xdead_beef,
                quiet_until: 777,
            }),
            RecoveryPacket::Chunk {
                index: 9,
                data: vec![7; CHUNK_DATA],
            },
            RecoveryPacket::Ack {
                received: 40,
                bitmap: vec![0x81; ACK_BITMAP_BYTES],
            },
            RecoveryPacket::Restored {
                status: RESTORED_CRC_MISMATCH,
                crc: 5,
            },
            RecoveryPacket::Resume,
            RecoveryPacket::Abort { reason: 3 },
        ];
        for packet in packets {
            let bytes = packet.encode(4321);
            assert!(bytes.len() <= MAX_PACKET_SIZE, "{packet:?}");
            assert!(is_recovery_packet(&bytes));
            assert_eq!(RecoveryPacket::decode(&bytes), Some((4321, packet)));
        }
    }

    #[test]
    fn hello_golden_bytes() {
        // Derived by hand from the wire table: magic, version 1, kind 1,
        // session 0x01020304, last execution frame 0x0a0b0c0d.
        let bytes = RecoveryPacket::Hello {
            last_exec: 0x0a0b_0c0d,
        }
        .encode(0x0102_0304);
        assert_eq!(
            bytes,
            [0xFF, b'I', b'D', b'R', 1, 1, 4, 3, 2, 1, 0x0d, 0x0c, 0x0b, 0x0a]
        );
    }

    #[test]
    fn rejects_truncated_and_foreign_packets() {
        let bytes = RecoveryPacket::Offer(Offer {
            total_len: 1,
            chunk_len: 1,
            chunks: 1,
            hash: 1,
            crc: 1,
            quiet_until: 1,
        })
        .encode(1);
        for len in 0..bytes.len() {
            assert_eq!(RecoveryPacket::decode(&bytes[..len]), None, "{len}");
        }
        // A retail packet starts with a field tag, never 0xFF.
        assert!(!is_recovery_packet(b"T\x01P\x00\x00\x00\x00\x00\x00\x00"));
        let mut other_version = bytes.clone();
        other_version[4] = 2;
        assert_eq!(RecoveryPacket::decode(&other_version), None);
    }

    #[test]
    fn negotiated_only_with_the_capability() {
        assert!(recovery_negotiated(Capabilities::LOCAL));
        assert!(!recovery_negotiated(Capabilities::default()));
        assert!(!recovery_negotiated(Capabilities(
            crate::profile::CAP_ENHANCED_NET | crate::profile::CAP_REJOIN
        )));
    }

    #[test]
    fn progress_steps_by_tenths() {
        assert_eq!(progress_step(0, 100), 0);
        assert_eq!(progress_step(9, 100), 0);
        assert_eq!(progress_step(10, 100), 1);
        assert_eq!(progress_step(100, 100), 10);
        assert_eq!(progress_step(0, 0), 10);
    }
}
