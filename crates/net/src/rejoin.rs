//! Mid-game rejoin: a player whose process died (or who relaunched after a
//! network loss) comes back into the same game. Not in retail.
//!
//! ## Design
//!
//! - **The survivor holds the game.** When a peer stops sending, retail's
//!   `DisconnectManager` freezes everyone on the frame whose commands are
//!   missing, shows the disconnect screen, and only drops the player after
//!   `NetworkPlayerTimeoutTime` (60 s). That frozen frame is the rejoin
//!   point. A peer whose network merely drops for less than that needs
//!   nothing new: its process still holds the game and retail's resends
//!   carry on once the link is back.
//! - **The rejoiner asks over TCP** on the survivor's game address (the
//!   game port's UDP stays pure retail traffic): a [`RejoinRequest`] with
//!   the game id (the lobby's seed), its slot and its build checksums
//!   (`exe_crc`, `ini_crc`, as the lobby's join request carries them).
//! - **The survivor answers** with [`RejoinAccept`]: the rejoin point
//!   ([`RejoinPoint`]: the frozen frame, its run-ahead and frame rate),
//!   every command executed before it (frame by frame, from frame 0), the
//!   execution frames of the logic CRCs in flight past it, and, when the
//!   request asked for one ([`RejoinRequest::snapshot`]), the offer of a
//!   snapshot of its logic state at the rejoin point ([`SnapshotOffer`]:
//!   length, chunk count, FNV-1a hash and the logic CRC of that state). At
//!   the same time ([`Network::begin_rejoin`](crate::network::Network::begin_rejoin))
//!   it forgets whatever the dead process had sent for the frozen frame
//!   and later, so nobody can execute those frames until the new process
//!   supplies them. A survivor that routes the dead process's commands
//!   holds the request while it still has the dead process's count for its
//!   next frame (it is stuck on someone else, and the others it relayed
//!   those frames to could run them with the dead process's commands):
//!   [`Network::rejoin_pending`](crate::network::Network::rejoin_pending).
//! - **The snapshot follows in chunks** ([`RejoinMessage::Chunk`], up to
//!   [`SNAPSHOT_CHUNK`] bytes each) on the same connection. The survivor
//!   never blocks on it: it queues at most a few chunks ahead of what the
//!   socket took and tops the queue up on every poll, so TCP's window is
//!   the flow control and its retransmission the loss recovery, while the
//!   survivor's game loop keeps servicing lockstep and the disconnect
//!   screen. The state is the save code's (`SAV1`/`SAV2`, as
//!   `replay --save-at` and `--resume-from` use it).
//! - **The rejoiner loads or re-simulates.** With a snapshot it checks the
//!   bytes' length and hash, loads them and compares its logic CRC with the
//!   survivor's ([`load_rejoin_snapshot`]); only a state that proves equal
//!   is played on. A transfer that would take longer than re-simulating
//!   (a slow link) is given up for the log. If any check fails it falls
//!   back: it starts the game again and re-simulates frames 0 to the
//!   rejoin point from the log as fast as it can, without the network, as
//!   version 1 did. Either way it
//!   then enters lockstep at the rejoin point
//!   ([`Network::resume_at`](crate::network::Network::resume_at)),
//!   resends the CRCs in flight (re-simulated, its own values; from a
//!   snapshot, the survivor's [`RejoinAccept::crcs`], which a game in sync
//!   shares; their frames are the ones the survivor listed, which are the
//!   frames the dead process used, because every peer derives execution
//!   frames from the same run-ahead history), and sends
//!   [`RejoinMessage::Ready`].
//! - **The survivor resends** its commands and counts from the rejoin
//!   frame on ([`Network::finish_rejoin`](crate::network::Network::finish_rejoin)),
//!   and both continue. Orders the dead process had issued for frames past
//!   the rejoin point are lost, as its player would expect.
//!
//! While a rejoin is in progress the survivor keeps the rejoiner's
//! disconnect timeout from running out, so a slow transfer or a long
//! re-simulation does not get it kicked.
//!
//! **The survivor dropping.** A transfer that breaks (the connection closes
//! or stalls for the caller's timeout) fails on the rejoiner before it has
//! started its game, and it asks the next human instead (and goes round
//! the survivors a second time: with two humans, the one it asked first
//! still holds the game, and the stall may have passed). A snapshot that
//! arrived whole but fails a check comes from a live survivor holding the
//! game for us, so the rejoiner re-simulates with that survivor's log.
//!
//! Limits: one rejoin at a time; a dead packet router (or a dead peer in
//! the mesh) sent to each survivor directly, so one survivor may have run
//! its frames past the point another chose: such a rejoin can desync on a
//! loaded machine or a lossy link (see the rejoin notes in
//! `docs/COMPATIBILITY.md`); the command log is every executed
//! command, so it grows with the game (a few hundred kilobytes for an hour
//! of play); with more than two humans the survivor that answers must be
//! the one the rejoiner reaches first.
//!
//! ## Wire
//!
//! Every message is a little-endian `u32` length, then that many bytes:
//! the magic `IDRJ`, a `u16` version, a `u8` kind, then the body. Version 2
//! adds the request's flags byte, the accept's CRC values, AI last frames
//! and snapshot offer, and the chunk message. Both ends of a rejoin run the
//! same build (the request's checksums must match), so a survivor answers
//! a request of another version only with [`RejoinDeny::Version`], encoded
//! in that version's header so the asker can read it. Version 3 sends the
//! snapshot compressed (the offer's raw length and encoding); version 4
//! adds the accept's logic milliseconds, what re-simulating would cost.
//!
//! | kind | name    | body |
//! |------|---------|------|
//! | 1    | Request | `i32` game id, `u8` slot, `u32` exe CRC, `u32` INI CRC, `u8` flags (bit 0: send a snapshot) |
//! | 2    | Accept  | `u32` frame, run-ahead, frame rate; CRC sends; CRC values; AI last frames; `u32` logic ms; `u8` has snapshot (then `u32` length, `u32` chunks, `u64` hash, `u32` CRC); the log |
//! | 3    | Deny    | `u8` reason |
//! | 4    | Ready   | |
//! | 5    | Chunk   | `u32` index, then the chunk's bytes to the end of the message |

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use iron_dunes_formats::replay::ReplayArgument;

use crate::command::GameMessage;
use crate::network::RejoinPoint;
use crate::recovery::{state_hash, StateSnapshot};

/// The first bytes of every rejoin message.
pub const REJOIN_MAGIC: [u8; 4] = *b"IDRJ";
/// The protocol version.
pub const REJOIN_VERSION: u16 = 4;
/// The largest message accepted (a long game's command log fits).
pub const MAX_REJOIN_MESSAGE: usize = 64 << 20;
/// Snapshot bytes per [`RejoinMessage::Chunk`].
pub const SNAPSHOT_CHUNK: usize = 64 << 10;
/// The largest snapshot accepted.
pub const MAX_SNAPSHOT: u32 = 256 << 20;
/// The survivor encodes more chunks once less than this is queued for the
/// socket.
const OUT_LOW_WATER: usize = 4 * SNAPSHOT_CHUNK;

/// What a returning player asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RejoinRequest {
    /// The game's id: the lobby's seed.
    pub game_id: i32,
    /// The slot the player had.
    pub slot: u8,
    pub exe_crc: u32,
    pub ini_crc: u32,
    /// Asks for a snapshot of the logic at the rejoin point; without one
    /// the rejoiner re-simulates from the log.
    pub snapshot: bool,
}

/// [`RejoinRequest`]'s flags: send a snapshot.
const REQUEST_SNAPSHOT: u8 = 1;

/// [`SnapshotOffer::encoding`]: the state's bytes as they are.
pub const SNAPSHOT_RAW: u8 = 0;
/// [`SnapshotOffer::encoding`]: a zlib stream of the state's bytes
/// (`iron_dunes_formats::deflate`).
pub const SNAPSHOT_ZLIB: u8 = 1;

/// The snapshot a survivor sends after its [`RejoinAccept`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotOffer {
    /// The length in bytes of what is sent (the encoded state).
    pub len: u32,
    /// The number of [`RejoinMessage::Chunk`]s ([`chunk_count`]).
    pub chunks: u32,
    /// [`state_hash`] of the state's bytes (decoded).
    pub hash: u64,
    /// The survivor's logic CRC of the state (`GameLogic::getCRC`).
    pub crc: u32,
    /// The state's length in bytes (decoded).
    pub raw_len: u32,
    /// How the sent bytes encode the state: [`SNAPSHOT_RAW`] or
    /// [`SNAPSHOT_ZLIB`].
    pub encoding: u8,
}

impl SnapshotOffer {
    /// The offer of `bytes` sent as they are, whose logic CRC is `crc`.
    pub fn of(bytes: &[u8], crc: u32) -> SnapshotOffer {
        SnapshotOffer {
            len: bytes.len() as u32,
            chunks: chunk_count(bytes.len() as u32),
            hash: state_hash(bytes),
            crc,
            raw_len: bytes.len() as u32,
            encoding: SNAPSHOT_RAW,
        }
    }

    /// The offer of `state` compressed (not in retail: a rejoin snapshot
    /// is 3.5-7 MB, minutes on a slow link), with the bytes to send. When
    /// compression does not shrink it, the state goes as it is.
    pub fn pack(state: &[u8], crc: u32) -> (SnapshotOffer, Vec<u8>) {
        let packed = iron_dunes_formats::deflate::zlib_encode(state);
        if packed.len() >= state.len() {
            return (SnapshotOffer::of(state, crc), state.to_vec());
        }
        let offer = SnapshotOffer {
            len: packed.len() as u32,
            chunks: chunk_count(packed.len() as u32),
            hash: state_hash(state),
            crc,
            raw_len: state.len() as u32,
            encoding: SNAPSHOT_ZLIB,
        };
        (offer, packed)
    }

    /// The state from the sent bytes: decoded, of the offered length and
    /// hash.
    pub fn unpack(&self, sent: &[u8]) -> io::Result<Vec<u8>> {
        if sent.len() != self.len as usize {
            return Err(invalid(&format!(
                "snapshot is {} bytes, {} offered",
                sent.len(),
                self.len
            )));
        }
        let state = match self.encoding {
            SNAPSHOT_RAW => sent.to_vec(),
            SNAPSHOT_ZLIB => iron_dunes_formats::inflate::zlib_decode(sent, self.raw_len as usize)?,
            other => return Err(invalid(&format!("snapshot encoding {other}"))),
        };
        if state.len() != self.raw_len as usize {
            return Err(invalid(&format!(
                "snapshot state is {} bytes, {} offered",
                state.len(),
                self.raw_len
            )));
        }
        if state_hash(&state) != self.hash {
            return Err(invalid("snapshot hash mismatch"));
        }
        Ok(state)
    }
}

/// How many chunks carry `len` bytes.
pub fn chunk_count(len: u32) -> u32 {
    len.div_ceil(SNAPSHOT_CHUNK as u32)
}

/// Chunk `index` of `bytes`.
pub fn snapshot_chunk(bytes: &[u8], index: u32) -> &[u8] {
    let start = (index as usize)
        .saturating_mul(SNAPSHOT_CHUNK)
        .min(bytes.len());
    let end = (start + SNAPSHOT_CHUNK).min(bytes.len());
    &bytes[start..end]
}

/// Everything a rejoiner needs to catch up.
#[derive(Debug, Clone, PartialEq)]
pub struct RejoinAccept {
    pub point: RejoinPoint,
    /// Every command executed before `point.frame`, in execution order:
    /// (frame, message with its player index).
    pub log: Vec<(u32, GameMessage)>,
    /// `(crc_frame, execution_frame)` for each logic CRC computed on
    /// `crc_frame` whose message executes on or after `point.frame`.
    pub crc_sends: Vec<(u32, u32)>,
    /// `(crc_frame, value)`: the survivor's logic CRCs of the frames in
    /// `crc_sends` and of the frame before `point.frame` (computed, not
    /// sent yet), which a rejoiner that loads the snapshot sends as its
    /// own.
    pub crcs: Vec<(u32, u32)>,
    /// `(slot, frame)`: each AI slot defeated before `point.frame`, with
    /// its last frame in game (`VictoryConditions::update`).
    pub ai_last_frames: Vec<(u8, u32)>,
    /// The survivor's logic time for frames 0 to `point.frame`, in
    /// milliseconds: about what re-simulating from `log` costs, against
    /// which a rejoiner weighs the snapshot's transfer
    /// ([`choose_rejoin_path`]).
    pub logic_ms: u32,
    /// The snapshot that follows, when asked for and captured.
    pub snapshot: Option<SnapshotOffer>,
}

/// Why a rejoin was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RejoinDeny {
    /// Not this game.
    WrongGame = 1,
    /// The build checksums differ.
    CrcMismatch = 2,
    /// The slot is not a player who can rejoin (or one is already
    /// rejoining).
    BadSlot = 3,
    /// Something else.
    Other = 4,
    /// The request's protocol version is not ours.
    Version = 5,
}

impl RejoinDeny {
    fn from_u8(value: u8) -> Self {
        match value {
            1 => Self::WrongGame,
            2 => Self::CrcMismatch,
            3 => Self::BadSlot,
            5 => Self::Version,
            _ => Self::Other,
        }
    }
}

/// A rejoin protocol message.
#[derive(Debug, Clone, PartialEq)]
pub enum RejoinMessage {
    Request(RejoinRequest),
    Accept(RejoinAccept),
    Deny(RejoinDeny),
    /// The rejoiner has caught up and is in lockstep.
    Ready,
    /// Part of the snapshot: its bytes from `index * SNAPSHOT_CHUNK` on.
    Chunk {
        index: u32,
        data: Vec<u8>,
    },
}

const KIND_REQUEST: u8 = 1;
const KIND_ACCEPT: u8 = 2;
const KIND_DENY: u8 = 3;
const KIND_READY: u8 = 4;
const KIND_CHUNK: u8 = 5;

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_argument(out: &mut Vec<u8>, argument: &ReplayArgument) {
    let words: Vec<u32> = match *argument {
        ReplayArgument::Integer(v) => vec![0, v as u32],
        ReplayArgument::Real(v) => vec![1, v.to_bits()],
        ReplayArgument::Boolean(v) => vec![2, u32::from(v)],
        ReplayArgument::ObjectId(v) => vec![3, v as u32],
        ReplayArgument::DrawableId(v) => vec![4, v as u32],
        ReplayArgument::TeamId(v) => vec![5, v],
        ReplayArgument::Location { x, y, z } => vec![6, x.to_bits(), y.to_bits(), z.to_bits()],
        ReplayArgument::Pixel { x, y } => vec![7, x as u32, y as u32],
        ReplayArgument::PixelRegion {
            lo_x,
            lo_y,
            hi_x,
            hi_y,
        } => vec![8, lo_x as u32, lo_y as u32, hi_x as u32, hi_y as u32],
        ReplayArgument::Timestamp(v) => vec![9, v],
        ReplayArgument::WideChar(v) => vec![10, u32::from(v)],
    };
    out.push(words[0] as u8);
    for word in &words[1..] {
        put_u32(out, *word);
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn bytes(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len());
        let end = end.ok_or_else(|| invalid("truncated rejoin message"))?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        let b = self.bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> io::Result<u32> {
        let b = self.bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn i32(&mut self) -> io::Result<i32> {
        Ok(self.u32()? as i32)
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn argument(&mut self) -> io::Result<ReplayArgument> {
        Ok(match self.u8()? {
            0 => ReplayArgument::Integer(self.i32()?),
            1 => ReplayArgument::Real(self.f32()?),
            2 => ReplayArgument::Boolean(self.u32()? != 0),
            3 => ReplayArgument::ObjectId(self.i32()?),
            4 => ReplayArgument::DrawableId(self.i32()?),
            5 => ReplayArgument::TeamId(self.u32()?),
            6 => ReplayArgument::Location {
                x: self.f32()?,
                y: self.f32()?,
                z: self.f32()?,
            },
            7 => ReplayArgument::Pixel {
                x: self.i32()?,
                y: self.i32()?,
            },
            8 => ReplayArgument::PixelRegion {
                lo_x: self.i32()?,
                lo_y: self.i32()?,
                hi_x: self.i32()?,
                hi_y: self.i32()?,
            },
            9 => ReplayArgument::Timestamp(self.u32()?),
            10 => ReplayArgument::WideChar(self.u32()? as u16),
            other => return Err(invalid(&format!("bad argument tag {other}"))),
        })
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn put_pairs(out: &mut Vec<u8>, pairs: &[(u32, u32)]) {
    put_u32(out, pairs.len() as u32);
    for &(a, b) in pairs {
        put_u32(out, a);
        put_u32(out, b);
    }
}

impl Cursor<'_> {
    fn pairs(&mut self) -> io::Result<Vec<(u32, u32)>> {
        let count = self.u32()? as usize;
        let mut pairs = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            pairs.push((self.u32()?, self.u32()?));
        }
        Ok(pairs)
    }
}

/// The version in a message payload's header, if it has one.
fn payload_version(data: &[u8]) -> Option<u16> {
    (data.len() >= 6 && data[..4] == REJOIN_MAGIC).then(|| u16::from_le_bytes([data[4], data[5]]))
}

impl RejoinMessage {
    /// The payload (without the length prefix).
    pub fn encode(&self) -> Vec<u8> {
        self.encode_as(REJOIN_VERSION)
    }

    /// The payload with `version` in its header (a deny to an asker of
    /// another version; every other message is ours).
    fn encode_as(&self, version: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&REJOIN_MAGIC);
        out.extend_from_slice(&version.to_le_bytes());
        match self {
            RejoinMessage::Request(r) => {
                out.push(KIND_REQUEST);
                put_u32(&mut out, r.game_id as u32);
                out.push(r.slot);
                put_u32(&mut out, r.exe_crc);
                put_u32(&mut out, r.ini_crc);
                out.push(if r.snapshot { REQUEST_SNAPSHOT } else { 0 });
            }
            RejoinMessage::Accept(a) => {
                out.push(KIND_ACCEPT);
                put_u32(&mut out, a.point.frame);
                put_u32(&mut out, a.point.run_ahead);
                put_u32(&mut out, a.point.frame_rate);
                put_pairs(&mut out, &a.crc_sends);
                put_pairs(&mut out, &a.crcs);
                put_u32(&mut out, a.ai_last_frames.len() as u32);
                for &(slot, frame) in &a.ai_last_frames {
                    out.push(slot);
                    put_u32(&mut out, frame);
                }
                put_u32(&mut out, a.logic_ms);
                match a.snapshot {
                    Some(offer) => {
                        out.push(1);
                        put_u32(&mut out, offer.len);
                        put_u32(&mut out, offer.chunks);
                        out.extend_from_slice(&offer.hash.to_le_bytes());
                        put_u32(&mut out, offer.crc);
                        put_u32(&mut out, offer.raw_len);
                        out.push(offer.encoding);
                    }
                    None => out.push(0),
                }
                put_u32(&mut out, a.log.len() as u32);
                for (frame, message) in &a.log {
                    put_u32(&mut out, *frame);
                    put_u32(&mut out, message.message_type as u32);
                    put_u32(&mut out, message.player_index as u32);
                    put_u32(&mut out, message.arguments.len() as u32);
                    for argument in &message.arguments {
                        put_argument(&mut out, argument);
                    }
                }
            }
            RejoinMessage::Deny(reason) => {
                out.push(KIND_DENY);
                out.push(*reason as u8);
            }
            RejoinMessage::Ready => out.push(KIND_READY),
            RejoinMessage::Chunk { index, data } => {
                out.reserve(data.len() + 4);
                out.push(KIND_CHUNK);
                put_u32(&mut out, *index);
                out.extend_from_slice(data);
            }
        }
        out
    }

    /// Parses a payload.
    pub fn decode(data: &[u8]) -> io::Result<RejoinMessage> {
        let mut c = Cursor { data, at: 0 };
        if c.bytes(4)? != REJOIN_MAGIC {
            return Err(invalid("not a rejoin message"));
        }
        let version = c.u16()?;
        if version != REJOIN_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("rejoin protocol version {version}, ours is {REJOIN_VERSION}"),
            ));
        }
        Ok(match c.u8()? {
            KIND_REQUEST => RejoinMessage::Request(RejoinRequest {
                game_id: c.i32()?,
                slot: c.u8()?,
                exe_crc: c.u32()?,
                ini_crc: c.u32()?,
                snapshot: c.u8()? & REQUEST_SNAPSHOT != 0,
            }),
            KIND_ACCEPT => {
                let point = RejoinPoint {
                    frame: c.u32()?,
                    run_ahead: c.u32()?,
                    frame_rate: c.u32()?,
                };
                let crc_sends = c.pairs()?;
                let crcs = c.pairs()?;
                let count = c.u32()? as usize;
                let mut ai_last_frames = Vec::with_capacity(count.min(16));
                for _ in 0..count {
                    ai_last_frames.push((c.u8()?, c.u32()?));
                }
                let logic_ms = c.u32()?;
                let snapshot = match c.u8()? {
                    0 => None,
                    _ => {
                        let len = c.u32()?;
                        let chunks = c.u32()?;
                        let hash = c.bytes(8)?;
                        let hash = u64::from_le_bytes(hash.try_into().expect("8 bytes"));
                        let crc = c.u32()?;
                        Some(SnapshotOffer {
                            len,
                            chunks,
                            hash,
                            crc,
                            raw_len: c.u32()?,
                            encoding: c.u8()?,
                        })
                    }
                };
                let count = c.u32()? as usize;
                let mut log = Vec::with_capacity(count.min(1 << 16));
                for _ in 0..count {
                    let frame = c.u32()?;
                    let mut message = GameMessage::new(c.i32()?);
                    message.player_index = c.i32()?;
                    let args = c.u32()? as usize;
                    for _ in 0..args {
                        message.arguments.push(c.argument()?);
                    }
                    log.push((frame, message));
                }
                RejoinMessage::Accept(RejoinAccept {
                    point,
                    log,
                    crc_sends,
                    crcs,
                    ai_last_frames,
                    logic_ms,
                    snapshot,
                })
            }
            KIND_DENY => RejoinMessage::Deny(RejoinDeny::from_u8(c.u8()?)),
            KIND_READY => RejoinMessage::Ready,
            KIND_CHUNK => {
                let index = c.u32()?;
                let rest = data.len() - c.at;
                RejoinMessage::Chunk {
                    index,
                    data: c.bytes(rest)?.to_vec(),
                }
            }
            other => return Err(invalid(&format!("bad rejoin message kind {other}"))),
        })
    }
}

fn frame_payload(payload: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
}

fn write_message(stream: &mut TcpStream, message: &RejoinMessage) -> io::Result<()> {
    let mut framed = Vec::new();
    frame_payload(&message.encode(), &mut framed);
    stream.write_all(&framed)?;
    stream.flush()
}

/// The payload of the complete message at the front of `buf`, if there is
/// one, and its framed length.
fn front_payload(buf: &[u8]) -> io::Result<Option<(&[u8], usize)>> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_REJOIN_MESSAGE {
        return Err(invalid("rejoin message too long"));
    }
    if buf.len() < 4 + len {
        return Ok(None);
    }
    Ok(Some((&buf[4..4 + len], 4 + len)))
}

/// Takes one complete message off the front of `buf`, if there is one.
fn take_message(buf: &mut Vec<u8>) -> io::Result<Option<RejoinMessage>> {
    let Some((payload, framed)) = front_payload(buf)? else {
        return Ok(None);
    };
    let message = RejoinMessage::decode(payload);
    buf.drain(..framed);
    message.map(Some)
}

/// Reassembles a snapshot from its chunks, in order (the connection keeps
/// them in order, so a gap is a broken sender).
#[derive(Debug)]
pub struct SnapshotReceiver {
    offer: SnapshotOffer,
    bytes: Vec<u8>,
    next: u32,
}

impl SnapshotReceiver {
    /// Expects the snapshot `offer` describes; refuses an offer that is
    /// too large or inconsistent.
    pub fn new(offer: SnapshotOffer) -> io::Result<SnapshotReceiver> {
        if offer.len == 0
            || offer.len > MAX_SNAPSHOT
            || offer.raw_len == 0
            || offer.raw_len > MAX_SNAPSHOT
            || offer.encoding > SNAPSHOT_ZLIB
            || offer.chunks != chunk_count(offer.len)
        {
            return Err(invalid("bad snapshot offer"));
        }
        Ok(SnapshotReceiver {
            offer,
            bytes: Vec::with_capacity(offer.len as usize),
            next: 0,
        })
    }

    /// Takes chunk `index`; it must be the next one and of its length.
    pub fn push(&mut self, index: u32, data: &[u8]) -> io::Result<()> {
        if index != self.next || self.next >= self.offer.chunks {
            return Err(invalid(&format!(
                "snapshot chunk {index}, expected {}",
                self.next
            )));
        }
        let expected = (self.offer.len as usize - self.bytes.len()).min(SNAPSHOT_CHUNK);
        if data.len() != expected {
            return Err(invalid(&format!(
                "snapshot chunk {index} has {} bytes, expected {expected}",
                data.len()
            )));
        }
        self.bytes.extend_from_slice(data);
        self.next += 1;
        Ok(())
    }

    /// `(chunks received, chunks)`.
    pub fn progress(&self) -> (u32, u32) {
        (self.next, self.offer.chunks)
    }

    /// Every chunk is in.
    pub fn is_complete(&self) -> bool {
        self.next == self.offer.chunks
    }

    /// The snapshot's state, once complete, decoded and matching the
    /// offer's length and hash.
    pub fn finish(self) -> io::Result<Vec<u8>> {
        if !self.is_complete() {
            return Err(invalid("snapshot incomplete"));
        }
        self.offer.unpack(&self.bytes)
    }
}

/// Why a rejoiner does not play on from the survivor's snapshot and
/// re-simulates from the log instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotFallback {
    /// The bytes are not the offered ones (length or hash).
    Transfer(String),
    /// The save code could not load them.
    Restore(String),
    /// The loaded state's logic CRC is not the survivor's.
    CrcMismatch { expected: u32, loaded: u32 },
}

impl std::fmt::Display for SnapshotFallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SnapshotFallback::Transfer(why) => write!(f, "snapshot transfer: {why}"),
            SnapshotFallback::Restore(why) => write!(f, "snapshot load: {why}"),
            SnapshotFallback::CrcMismatch { expected, loaded } => write!(
                f,
                "snapshot CRC {loaded:#010x}, the survivor's is {expected:#010x}"
            ),
        }
    }
}

/// Loads a rejoin snapshot of frame `frame` into `state` and proves it:
/// the bytes must be the offered ones and the loaded state's logic CRC the
/// survivor's. On `Err` the caller must not play on from `state` (a CRC
/// mismatch leaves the snapshot loaded); it starts over and re-simulates.
pub fn load_rejoin_snapshot(
    state: &mut dyn StateSnapshot,
    frame: u32,
    bytes: &[u8],
    offer: &SnapshotOffer,
) -> Result<(), SnapshotFallback> {
    if bytes.len() != offer.raw_len as usize {
        return Err(SnapshotFallback::Transfer(format!(
            "{} bytes, {} offered",
            bytes.len(),
            offer.raw_len
        )));
    }
    if state_hash(bytes) != offer.hash {
        return Err(SnapshotFallback::Transfer("hash mismatch".to_owned()));
    }
    state
        .restore(frame, bytes)
        .map_err(|e| SnapshotFallback::Restore(e.to_string()))?;
    let loaded = state.crc();
    if loaded != offer.crc {
        return Err(SnapshotFallback::CrcMismatch {
            expected: offer.crc,
            loaded,
        });
    }
    Ok(())
}

fn socket(ip: u32, port: u16) -> SocketAddr {
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::from(ip), port))
}

/// The rejoiner's side: a blocking client.
pub struct RejoinClient {
    stream: TcpStream,
    buf: Vec<u8>,
    /// Counts every byte read, when set ([`RejoinClient::count_bytes`]).
    counter: Option<Arc<AtomicU64>>,
}

impl RejoinClient {
    /// Connects to a survivor's game address.
    pub fn connect(ip: u32, port: u16, timeout: Duration) -> io::Result<RejoinClient> {
        let stream = TcpStream::connect_timeout(&socket(ip, port), timeout)?;
        stream.set_nodelay(true)?;
        Ok(RejoinClient {
            stream,
            buf: Vec::new(),
            counter: None,
        })
    }

    /// Reads until a complete message is buffered, each read waiting at
    /// most `timeout`.
    fn next_message(&mut self, timeout: Duration) -> io::Result<RejoinMessage> {
        self.stream.set_read_timeout(Some(timeout))?;
        loop {
            if let Some(message) = take_message(&mut self.buf)? {
                return Ok(message);
            }
            let mut chunk = vec![0u8; 256 * 1024];
            let n = match self.stream.read(&mut chunk) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "the survivor stopped sending",
                    ))
                }
                Err(e) => return Err(e),
            };
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the survivor closed the rejoin connection",
                ));
            }
            if let Some(counter) = &self.counter {
                counter.fetch_add(n as u64, Ordering::Relaxed);
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
    }

    /// Adds every byte read from now on to `counter`: a snapshot's
    /// progress finer than its chunks, for another thread.
    pub fn count_bytes(&mut self, counter: Arc<AtomicU64>) {
        self.counter = Some(counter);
    }

    /// Sends the request and waits up to `timeout` for the answer.
    pub fn request(
        &mut self,
        request: RejoinRequest,
        timeout: Duration,
    ) -> io::Result<Result<RejoinAccept, RejoinDeny>> {
        write_message(&mut self.stream, &RejoinMessage::Request(request))?;
        match self.next_message(timeout)? {
            RejoinMessage::Accept(accept) => Ok(Ok(accept)),
            RejoinMessage::Deny(reason) => Ok(Err(reason)),
            _ => Err(invalid("unexpected rejoin answer")),
        }
    }

    /// Receives the snapshot `offer` announced. Fails when the connection
    /// breaks or nothing arrives for `stall` (the survivor is gone:
    /// [`io::ErrorKind::UnexpectedEof`], `TimedOut` or a socket error), or
    /// when the bytes are not the offered ones (`InvalidData`).
    pub fn receive_snapshot(
        &mut self,
        offer: SnapshotOffer,
        stall: Duration,
        mut progress: impl FnMut(u32, u32),
    ) -> io::Result<Vec<u8>> {
        self.receive_snapshot_unless(offer, stall, |done, total| {
            progress(done, total);
            true
        })
        .map(|bytes| bytes.expect("never given up"))
    }

    /// [`RejoinClient::receive_snapshot`], giving up (`Ok(None)`) when
    /// `go_on` says so after a chunk: the rest stays unread, the
    /// connection open (a [`RejoinMessage::Ready`] still goes on it), and
    /// the survivor's queue of chunks simply never drains.
    pub fn receive_snapshot_unless(
        &mut self,
        offer: SnapshotOffer,
        stall: Duration,
        mut go_on: impl FnMut(u32, u32) -> bool,
    ) -> io::Result<Option<Vec<u8>>> {
        let mut receiver = SnapshotReceiver::new(offer)?;
        while !receiver.is_complete() {
            match self.next_message(stall)? {
                RejoinMessage::Chunk { index, data } => receiver.push(index, &data)?,
                RejoinMessage::Deny(reason) => {
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        format!("the survivor gave up the rejoin: {reason:?}"),
                    ))
                }
                _ => return Err(invalid("unexpected message during the snapshot")),
            }
            let (done, total) = receiver.progress();
            if !go_on(done, total) && !receiver.is_complete() {
                return Ok(None);
            }
        }
        receiver.finish().map(Some)
    }

    /// Tells the survivor we are in lockstep.
    pub fn ready(&mut self) -> io::Result<()> {
        write_message(&mut self.stream, &RejoinMessage::Ready)
    }

    /// A second handle on the connection that only sends
    /// [`RejoinMessage::Ready`], for a rejoiner whose snapshot arrives on
    /// another thread (and may still be arriving when it is in lockstep).
    pub fn ready_handle(&self) -> io::Result<RejoinReadyHandle> {
        Ok(RejoinReadyHandle {
            stream: self.stream.try_clone()?,
        })
    }
}

/// [`RejoinClient::ready_handle`].
pub struct RejoinReadyHandle {
    stream: TcpStream,
}

impl RejoinReadyHandle {
    /// Tells the survivor we are in lockstep.
    pub fn ready(&mut self) -> io::Result<()> {
        write_message(&mut self.stream, &RejoinMessage::Ready)
    }
}

/// Not in retail: a rejoiner's snapshot transfer so far, for
/// [`choose_rejoin_path`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransferProgress {
    /// Bytes received.
    pub done: u64,
    /// Bytes offered ([`SnapshotOffer::len`]).
    pub total: u64,
    /// Since the transfer began (the accept arrived).
    pub elapsed: Duration,
    /// Every byte is in.
    pub complete: bool,
}

/// What a rejoiner whose snapshot is arriving does next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RejoinPath {
    /// The snapshot is in: load it.
    Load,
    /// Not known yet: look again shortly.
    Wait,
    /// Re-simulating is sooner than the rest of the transfer, `rest`
    /// seconds by its rate so far (infinite with nothing received).
    Resimulate { rest: f64 },
}

/// How long a transfer runs before its rate is trusted.
pub const TRANSFER_JUDGED_AFTER: Duration = Duration::from_millis(500);

/// A re-simulation shorter than this is not worth waiting on a transfer
/// for.
pub const RESIMULATE_ANYWAY: Duration = Duration::from_millis(250);

/// A transfer that has brought nothing at all this long after it began
/// loses to the log however long re-simulating takes; before that, it
/// loses only to a re-simulation no longer than this.
pub const NOTHING_RECEIVED_LIMIT: Duration = Duration::from_secs(3);

/// Not in retail: snapshot or re-simulation, for a rejoiner whose map is
/// loaded and whose snapshot is still arriving. `resimulate` is the
/// estimated re-simulation (the survivor's [`RejoinAccept::logic_ms`] with
/// a margin). Re-simulating wins once the rest of the transfer, at its rate
/// since it began (connection latency and stalls included), would take
/// longer; the transfer is judged again on each call, so a link that
/// stalls later still loses to the log. Nothing has been re-simulated yet,
/// so the time already spent waiting does not count against either. With
/// nothing received yet there is no rate: see [`NOTHING_RECEIVED_LIMIT`].
pub fn choose_rejoin_path(progress: TransferProgress, resimulate: Duration) -> RejoinPath {
    if progress.complete {
        return RejoinPath::Load;
    }
    let rest = if progress.done == 0 {
        f64::INFINITY
    } else {
        let rate = progress.done as f64 / progress.elapsed.as_secs_f64().max(1e-3);
        progress.total.saturating_sub(progress.done) as f64 / rate
    };
    if resimulate < RESIMULATE_ANYWAY {
        return RejoinPath::Resimulate { rest };
    }
    if progress.elapsed < TRANSFER_JUDGED_AFTER {
        return RejoinPath::Wait;
    }
    if progress.done == 0 {
        return if resimulate <= NOTHING_RECEIVED_LIMIT || progress.elapsed >= NOTHING_RECEIVED_LIMIT
        {
            RejoinPath::Resimulate { rest }
        } else {
            RejoinPath::Wait
        };
    }
    if rest > resimulate.as_secs_f64() {
        RejoinPath::Resimulate { rest }
    } else {
        RejoinPath::Wait
    }
}

/// What a [`RejoinServer`] heard.
#[derive(Debug, Clone, PartialEq)]
pub enum RejoinServerEvent {
    /// A rejoin request on session `session`; answer with
    /// [`RejoinServer::accept`] or [`RejoinServer::deny`].
    Request {
        session: u32,
        request: RejoinRequest,
    },
    /// The session's snapshot has gone into the socket whole.
    SnapshotSent { session: u32 },
    /// The session's rejoiner is in lockstep.
    Ready { session: u32 },
    /// The session closed (or broke) before it was ready.
    Closed { session: u32 },
}

struct Session {
    id: u32,
    stream: TcpStream,
    buf: Vec<u8>,
    /// Framed bytes not yet taken by the socket, from `out_at`.
    out: Vec<u8>,
    out_at: usize,
    /// The snapshot being sent and its next chunk.
    snapshot: Option<(Vec<u8>, u32)>,
    /// A snapshot was queued whose last byte the socket has not taken.
    unreported: bool,
}

impl Session {
    /// Queues framed messages, encoding more snapshot chunks while little
    /// is queued, and writes what the socket takes without blocking.
    /// `Ok(true)` once the snapshot has gone whole.
    fn pump(&mut self) -> io::Result<bool> {
        loop {
            while self.out.len() - self.out_at < OUT_LOW_WATER {
                let Some((bytes, next)) = self.snapshot.as_mut() else {
                    break;
                };
                let chunks = chunk_count(bytes.len() as u32);
                if *next >= chunks {
                    self.snapshot = None;
                    break;
                }
                let message = RejoinMessage::Chunk {
                    index: *next,
                    data: snapshot_chunk(bytes, *next).to_vec(),
                };
                *next += 1;
                frame_payload(&message.encode(), &mut self.out);
            }
            if self.out_at == self.out.len() {
                self.out.clear();
                self.out_at = 0;
                if self.snapshot.is_none() {
                    return Ok(std::mem::take(&mut self.unreported));
                }
                continue;
            }
            match self.stream.write(&self.out[self.out_at..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.out_at += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    // Compact once the sent prefix is large.
                    if self.out_at >= OUT_LOW_WATER {
                        self.out.drain(..self.out_at);
                        self.out_at = 0;
                    }
                    return Ok(false);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// The survivor's side: a non-blocking listener the game loop polls.
pub struct RejoinServer {
    listener: TcpListener,
    sessions: Vec<Session>,
    next_id: u32,
}

impl RejoinServer {
    /// Listens on the game address (TCP; the UDP game socket is separate).
    pub fn bind(ip: u32, port: u16) -> io::Result<RejoinServer> {
        let listener = TcpListener::bind(socket(ip, port))?;
        listener.set_nonblocking(true)?;
        Ok(RejoinServer {
            listener,
            sessions: Vec::new(),
            next_id: 1,
        })
    }

    /// The bound port.
    pub fn local_port(&self) -> io::Result<u16> {
        Ok(self.listener.local_addr()?.port())
    }

    /// Accepts connections, reads what arrived and writes what is queued,
    /// without blocking.
    pub fn poll(&mut self) -> Vec<RejoinServerEvent> {
        let mut events = Vec::new();
        while let Ok((stream, _)) = self.listener.accept() {
            if stream.set_nonblocking(true).is_ok() {
                let _ = stream.set_nodelay(true);
                self.sessions.push(Session {
                    id: self.next_id,
                    stream,
                    buf: Vec::new(),
                    out: Vec::new(),
                    out_at: 0,
                    snapshot: None,
                    unreported: false,
                });
                self.next_id += 1;
            }
        }
        let mut index = 0;
        while index < self.sessions.len() {
            let session = &mut self.sessions[index];
            let mut closed = false;
            let mut chunk = [0u8; 4096];
            loop {
                match session.stream.read(&mut chunk) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(n) => session.buf.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
            loop {
                // A request of another version: say so in its header.
                if let Ok(Some((payload, _))) = front_payload(&session.buf) {
                    if let Some(version) = payload_version(payload).filter(|&v| v != REJOIN_VERSION)
                    {
                        let mut framed = Vec::new();
                        frame_payload(
                            &RejoinMessage::Deny(RejoinDeny::Version).encode_as(version),
                            &mut framed,
                        );
                        let _ = session.stream.set_nonblocking(false);
                        let _ = session.stream.write_all(&framed);
                        closed = true;
                        break;
                    }
                }
                match take_message(&mut session.buf) {
                    Ok(Some(RejoinMessage::Request(request))) => {
                        events.push(RejoinServerEvent::Request {
                            session: session.id,
                            request,
                        });
                    }
                    Ok(Some(RejoinMessage::Ready)) => {
                        events.push(RejoinServerEvent::Ready {
                            session: session.id,
                        });
                    }
                    Ok(Some(_)) | Err(_) => {
                        closed = true;
                        break;
                    }
                    Ok(None) => break,
                }
            }
            if !closed {
                match session.pump() {
                    Ok(true) => events.push(RejoinServerEvent::SnapshotSent {
                        session: session.id,
                    }),
                    Ok(false) => {}
                    Err(_) => closed = true,
                }
            }
            if closed {
                events.push(RejoinServerEvent::Closed {
                    session: session.id,
                });
                self.sessions.remove(index);
            } else {
                index += 1;
            }
        }
        events
    }

    fn session(&mut self, session: u32) -> io::Result<&mut Session> {
        self.sessions
            .iter_mut()
            .find(|s| s.id == session)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such session"))
    }

    /// Answers a request with the catch-up state, then `snapshot` (the
    /// bytes `accept.snapshot` offers) in chunks. Nothing blocks: the
    /// answer goes out as the socket takes it, on this and later
    /// [`RejoinServer::poll`]s.
    pub fn accept(
        &mut self,
        session: u32,
        accept: RejoinAccept,
        snapshot: Option<Vec<u8>>,
    ) -> io::Result<()> {
        let s = self.session(session)?;
        frame_payload(&RejoinMessage::Accept(accept).encode(), &mut s.out);
        s.snapshot = snapshot.filter(|bytes| !bytes.is_empty()).map(|b| (b, 0));
        s.unreported = s.snapshot.is_some();
        Ok(())
    }

    /// `(chunks queued for the socket, chunks)` of the session's snapshot
    /// while it is being sent.
    pub fn snapshot_progress(&self, session: u32) -> Option<(u32, u32)> {
        let s = self.sessions.iter().find(|s| s.id == session)?;
        let (bytes, next) = s.snapshot.as_ref()?;
        Some((*next, chunk_count(bytes.len() as u32)))
    }

    /// Refuses a request and closes the session.
    pub fn deny(&mut self, session: u32, reason: RejoinDeny) -> io::Result<()> {
        let result = self.session(session).and_then(|s| {
            // A small message: write it blocking, then close.
            s.stream.set_nonblocking(false)?;
            s.out.drain(..s.out_at);
            s.out_at = 0;
            let pending = std::mem::take(&mut s.out);
            s.stream.write_all(&pending)?;
            write_message(&mut s.stream, &RejoinMessage::Deny(reason))
        });
        self.sessions.retain(|s| s.id != session);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let mut order = GameMessage::new(1049);
        order.player_index = 3;
        order.arguments = vec![
            ReplayArgument::Integer(-5),
            ReplayArgument::Real(1.5),
            ReplayArgument::Boolean(true),
            ReplayArgument::ObjectId(77),
            ReplayArgument::DrawableId(78),
            ReplayArgument::TeamId(9),
            ReplayArgument::Location {
                x: 1.0,
                y: -2.0,
                z: 3.25,
            },
            ReplayArgument::Pixel { x: 4, y: 5 },
            ReplayArgument::PixelRegion {
                lo_x: 1,
                lo_y: 2,
                hi_x: 3,
                hi_y: 4,
            },
            ReplayArgument::Timestamp(123),
            ReplayArgument::WideChar(0x263a),
        ];
        let snapshot: Vec<u8> = (0..200_000u32).map(|i| (i * 7 + i / 300) as u8).collect();
        let messages = [
            RejoinMessage::Request(RejoinRequest {
                game_id: -7,
                slot: 1,
                exe_crc: 0xdead_beef,
                ini_crc: 42,
                snapshot: true,
            }),
            RejoinMessage::Request(RejoinRequest {
                game_id: 9,
                slot: 2,
                exe_crc: 1,
                ini_crc: 2,
                snapshot: false,
            }),
            RejoinMessage::Accept(RejoinAccept {
                point: RejoinPoint {
                    frame: 1500,
                    run_ahead: 10,
                    frame_rate: 30,
                },
                log: vec![(3, order.clone()), (1499, GameMessage::new(1095))],
                crc_sends: vec![(1400, 1511)],
                crcs: vec![(1400, 0x1234_5678), (1499, 0x9abc_def0)],
                ai_last_frames: vec![(3, 1200), (5, 1490)],
                logic_ms: 2345,
                snapshot: Some(SnapshotOffer::of(&snapshot, 0x0bad_cafe)),
            }),
            RejoinMessage::Accept(RejoinAccept {
                point: RejoinPoint {
                    frame: 2,
                    run_ahead: 3,
                    frame_rate: 4,
                },
                log: Vec::new(),
                crc_sends: Vec::new(),
                crcs: Vec::new(),
                ai_last_frames: Vec::new(),
                logic_ms: 0,
                snapshot: None,
            }),
            RejoinMessage::Deny(RejoinDeny::CrcMismatch),
            RejoinMessage::Deny(RejoinDeny::Version),
            RejoinMessage::Ready,
            RejoinMessage::Chunk {
                index: 3,
                data: snapshot_chunk(&snapshot, 3).to_vec(),
            },
            RejoinMessage::Chunk {
                index: 0,
                data: Vec::new(),
            },
        ];
        for message in messages {
            let mut framed = (message.encode().len() as u32).to_le_bytes().to_vec();
            framed.extend(message.encode());
            framed.extend_from_slice(&[1, 2]);
            assert_eq!(take_message(&mut framed).unwrap(), Some(message));
            assert_eq!(framed, vec![1, 2]);
        }
    }

    #[test]
    fn another_version_is_refused_by_kind() {
        let mut payload = RejoinMessage::Ready.encode();
        payload[4..6].copy_from_slice(&1u16.to_le_bytes());
        let error = RejoinMessage::decode(&payload).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        // A deny in the asker's version keeps its reason readable there.
        let deny = RejoinMessage::Deny(RejoinDeny::Version).encode_as(1);
        assert_eq!(payload_version(&deny), Some(1));
        assert_eq!(deny[6..], [KIND_DENY, RejoinDeny::Version as u8]);
    }

    /// A pseudo-random snapshot of `len` bytes.
    fn state_bytes(len: usize, seed: u32) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    #[test]
    fn a_snapshot_splits_into_chunks_and_reassembles() {
        for len in [
            1,
            SNAPSHOT_CHUNK - 1,
            SNAPSHOT_CHUNK,
            SNAPSHOT_CHUNK + 1,
            5 * SNAPSHOT_CHUNK + 77,
        ] {
            let bytes = state_bytes(len, len as u32);
            let offer = SnapshotOffer::of(&bytes, 5);
            assert_eq!(offer.chunks as usize, len.div_ceil(SNAPSHOT_CHUNK));
            let mut rx = SnapshotReceiver::new(offer).unwrap();
            for index in 0..offer.chunks {
                assert!(!rx.is_complete());
                rx.push(index, snapshot_chunk(&bytes, index)).unwrap();
            }
            assert_eq!(rx.progress(), (offer.chunks, offer.chunks));
            assert_eq!(rx.finish().unwrap(), bytes);
        }
    }

    #[test]
    fn a_broken_chunk_stream_is_refused() {
        let bytes = state_bytes(3 * SNAPSHOT_CHUNK + 10, 9);
        let offer = SnapshotOffer::of(&bytes, 0);
        // A gap, a repeat, a short chunk, one too many.
        let mut rx = SnapshotReceiver::new(offer).unwrap();
        assert!(rx.push(1, snapshot_chunk(&bytes, 1)).is_err());
        let mut rx = SnapshotReceiver::new(offer).unwrap();
        rx.push(0, snapshot_chunk(&bytes, 0)).unwrap();
        assert!(rx.push(0, snapshot_chunk(&bytes, 0)).is_err());
        let mut rx = SnapshotReceiver::new(offer).unwrap();
        assert!(rx.push(0, &snapshot_chunk(&bytes, 0)[1..]).is_err());
        let mut rx = SnapshotReceiver::new(offer).unwrap();
        for index in 0..offer.chunks {
            rx.push(index, snapshot_chunk(&bytes, index)).unwrap();
        }
        assert!(rx.push(offer.chunks, &[0]).is_err());
        // Incomplete, then a flipped byte: no snapshot.
        let mut rx = SnapshotReceiver::new(offer).unwrap();
        rx.push(0, snapshot_chunk(&bytes, 0)).unwrap();
        assert!(rx.finish().is_err());
        let mut rx = SnapshotReceiver::new(offer).unwrap();
        for index in 0..offer.chunks {
            let mut data = snapshot_chunk(&bytes, index).to_vec();
            if index == 2 {
                data[100] ^= 1;
            }
            rx.push(index, &data).unwrap();
        }
        assert_eq!(rx.finish().unwrap_err().kind(), io::ErrorKind::InvalidData);
        // Offers that cannot be right.
        for bad in [
            SnapshotOffer { len: 0, ..offer },
            SnapshotOffer {
                chunks: offer.chunks + 1,
                ..offer
            },
            SnapshotOffer {
                len: MAX_SNAPSHOT + 1,
                chunks: chunk_count(MAX_SNAPSHOT + 1),
                ..offer
            },
        ] {
            assert!(SnapshotReceiver::new(bad).is_err());
        }
    }

    /// A save-like state: records of small counters and a little noise.
    fn save_like(records: usize, seed: u32) -> Vec<u8> {
        let noise = state_bytes(records, seed);
        let mut out = Vec::with_capacity(records * 16);
        for (i, n) in noise.iter().enumerate() {
            out.extend_from_slice(&(i as u32 / 5).to_le_bytes());
            out.extend_from_slice(&(f32::from(*n & 7) * 0.5).to_le_bytes());
            out.extend_from_slice(&[*n & 1, 0, 0, 0, 0xff, 0xff, 0, 0]);
        }
        out
    }

    #[test]
    fn a_packed_snapshot_is_smaller_and_unpacks_to_the_state() {
        let state = save_like(200_000, 4);
        let (offer, sent) = SnapshotOffer::pack(&state, 77);
        assert_eq!(offer.encoding, SNAPSHOT_ZLIB);
        assert_eq!(offer.raw_len as usize, state.len());
        assert_eq!(offer.len as usize, sent.len());
        assert!(
            sent.len() * 3 < state.len(),
            "{} of {}",
            sent.len(),
            state.len()
        );
        // Through the chunks and the wire format.
        let message = RejoinMessage::Accept(RejoinAccept {
            snapshot: Some(offer),
            ..accept_for(900, None)
        });
        let RejoinMessage::Accept(a) = RejoinMessage::decode(&message.encode()).unwrap() else {
            panic!("not an accept");
        };
        assert_eq!(a.snapshot, Some(offer));
        let mut rx = SnapshotReceiver::new(offer).unwrap();
        for index in 0..offer.chunks {
            rx.push(index, snapshot_chunk(&sent, index)).unwrap();
        }
        let unpacked = rx.finish().unwrap();
        assert_eq!(unpacked, state);
        // The CRC check holds on the decoded state.
        let offer = SnapshotOffer {
            crc: state_hash(&state) as u32,
            ..offer
        };
        let mut loaded = fake(false, 0);
        assert_eq!(
            load_rejoin_snapshot(&mut loaded, 900, &unpacked, &offer),
            Ok(())
        );
        assert_eq!(loaded.bytes, state);
        // A damaged stream does not decode to a state.
        let mut broken = sent.clone();
        let at = broken.len() / 2;
        broken[at] ^= 0x40;
        assert!(offer.unpack(&broken).is_err());
        // Noise does not shrink, so it goes as it is.
        let noise = state_bytes(50_000, 8);
        let (offer, sent) = SnapshotOffer::pack(&noise, 1);
        assert_eq!(offer.encoding, SNAPSHOT_RAW);
        assert_eq!(sent, noise);
        assert_eq!(offer.unpack(&sent).unwrap(), noise);
    }

    /// A logic state: its bytes are the state, its CRC a function of them.
    struct FakeState {
        frame: u32,
        bytes: Vec<u8>,
        fail_restore: bool,
        crc_offset: u32,
    }

    impl StateSnapshot for FakeState {
        fn capture(&mut self, _frame: u32) -> Vec<u8> {
            self.bytes.clone()
        }
        fn restore(&mut self, frame: u32, bytes: &[u8]) -> io::Result<()> {
            if self.fail_restore {
                return Err(io::Error::other("no"));
            }
            self.frame = frame;
            self.bytes = bytes.to_vec();
            Ok(())
        }
        fn crc(&self) -> u32 {
            (state_hash(&self.bytes) as u32).wrapping_add(self.crc_offset)
        }
    }

    fn fake(fail_restore: bool, crc_offset: u32) -> FakeState {
        FakeState {
            frame: 0,
            bytes: vec![1, 2, 3],
            fail_restore,
            crc_offset,
        }
    }

    #[test]
    fn a_snapshot_is_played_on_only_when_its_crc_proves_it() {
        let bytes = state_bytes(100_000, 3);
        let offer = SnapshotOffer::of(&bytes, state_hash(&bytes) as u32);
        // The survivor's state, proved.
        let mut state = fake(false, 0);
        assert_eq!(
            load_rejoin_snapshot(&mut state, 900, &bytes, &offer),
            Ok(())
        );
        assert_eq!((state.frame, &state.bytes), (900, &bytes));
        // A load that differs (a lossy save/load): the rejoiner replays.
        let mut state = fake(false, 1);
        assert_eq!(
            load_rejoin_snapshot(&mut state, 900, &bytes, &offer),
            Err(SnapshotFallback::CrcMismatch {
                expected: offer.crc,
                loaded: offer.crc.wrapping_add(1),
            })
        );
        // A load that fails.
        let mut state = fake(true, 0);
        assert!(matches!(
            load_rejoin_snapshot(&mut state, 900, &bytes, &offer),
            Err(SnapshotFallback::Restore(_))
        ));
        assert_eq!(state.bytes, vec![1, 2, 3]);
        // Bytes that are not the offered ones are never loaded.
        let mut state = fake(false, 0);
        let mut other = bytes.clone();
        other[5] ^= 0x80;
        assert!(matches!(
            load_rejoin_snapshot(&mut state, 900, &other, &offer),
            Err(SnapshotFallback::Transfer(_))
        ));
        assert!(matches!(
            load_rejoin_snapshot(&mut state, 900, &bytes[1..], &offer),
            Err(SnapshotFallback::Transfer(_))
        ));
        assert_eq!(state.bytes, vec![1, 2, 3]);
    }

    fn request(snapshot: bool) -> RejoinRequest {
        RejoinRequest {
            game_id: 1,
            slot: 1,
            exe_crc: 2,
            ini_crc: 3,
            snapshot,
        }
    }

    fn progress(done: u64, total: u64, ms: u64) -> TransferProgress {
        TransferProgress {
            done,
            total,
            elapsed: Duration::from_millis(ms),
            complete: false,
        }
    }

    #[test]
    fn a_short_resimulation_does_not_wait_for_a_transfer() {
        // Early in a game the log is sooner than any transfer.
        let quick = Duration::from_millis(200);
        assert!(matches!(
            choose_rejoin_path(progress(0, 170_000, 0), quick),
            RejoinPath::Resimulate { .. }
        ));
        // Unless the snapshot is already in.
        let done = TransferProgress {
            complete: true,
            ..progress(170_000, 170_000, 50)
        };
        assert_eq!(choose_rejoin_path(done, quick), RejoinPath::Load);
    }

    #[test]
    fn a_transfer_is_judged_by_its_rate_since_it_began() {
        let resim = Duration::from_secs(3);
        // Too early to tell.
        assert_eq!(
            choose_rejoin_path(progress(0, 500_000, 100), resim),
            RejoinPath::Wait
        );
        // A LAN: 300 KB in 0.6 s, 0.4 s to go.
        assert_eq!(
            choose_rejoin_path(progress(300_000, 500_000, 600), resim),
            RejoinPath::Wait
        );
        // The bad link: 64 KB in 2.3 s, 10 s to go.
        let RejoinPath::Resimulate { rest } =
            choose_rejoin_path(progress(65_536, 330_000, 2300), resim)
        else {
            panic!("a slow transfer should lose to the log");
        };
        assert!((rest - 9.28).abs() < 0.05, "{rest}");
        // Nothing received after the window: the log.
        assert!(matches!(
            choose_rejoin_path(progress(0, 330_000, 800), resim),
            RejoinPath::Resimulate { rest } if rest.is_infinite()
        ));
    }

    #[test]
    fn a_long_game_waits_for_a_slow_snapshot() {
        // 20000 frames of an 8-player game: 40 s of logic.
        let resim = Duration::from_secs(40);
        // Nothing yet: latency, not a rate. Until nothing comes for long.
        assert_eq!(
            choose_rejoin_path(progress(0, 550_000, 800), resim),
            RejoinPath::Wait
        );
        assert!(matches!(
            choose_rejoin_path(progress(0, 550_000, 3500), resim),
            RejoinPath::Resimulate { .. }
        ));
        assert_eq!(
            choose_rejoin_path(progress(131_072, 550_000, 4000), resim),
            RejoinPath::Wait
        );
        // A transfer that stalls later loses: 128 KB in 60 s.
        assert!(matches!(
            choose_rejoin_path(progress(131_072, 550_000, 60_000), resim),
            RejoinPath::Resimulate { .. }
        ));
    }

    #[test]
    fn a_ready_handle_reaches_the_survivor_while_a_thread_reads() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let client = RejoinClient::connect(0x7f00_0001, port, Duration::from_secs(3)).unwrap();
        let (mut survivor, _) = listener.accept().unwrap();
        let mut ready = client.ready_handle().unwrap();
        // The client reads on another thread.
        let reader = std::thread::spawn(move || {
            let mut client = client;
            client.next_message(Duration::from_millis(300)).is_err()
        });
        ready.ready().unwrap();
        survivor
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut buf = Vec::new();
        let message = loop {
            if let Some(message) = take_message(&mut buf).unwrap() {
                break message;
            }
            let mut chunk = [0u8; 64];
            let n = survivor.read(&mut chunk).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&chunk[..n]);
        };
        assert_eq!(message, RejoinMessage::Ready);
        assert!(reader.join().unwrap(), "nothing was sent to the reader");
    }

    fn accept_for(frame: u32, snapshot: Option<&[u8]>) -> RejoinAccept {
        RejoinAccept {
            point: RejoinPoint {
                frame,
                run_ahead: 12,
                frame_rate: 30,
            },
            log: (0..frame).map(|f| (f, GameMessage::new(1001))).collect(),
            crc_sends: vec![(frame - 100, frame + 5)],
            crcs: vec![(frame - 100, 77), (frame - 1, 78)],
            ai_last_frames: vec![(4, 10)],
            logic_ms: frame / 4,
            snapshot: snapshot.map(|b| SnapshotOffer::of(b, 99)),
        }
    }

    #[test]
    fn client_and_server_talk_over_loopback() {
        let mut server = RejoinServer::bind(0x7f00_0001, 0).unwrap();
        let port = server.local_port().unwrap();
        let handle = std::thread::spawn(move || {
            let mut client =
                RejoinClient::connect(0x7f00_0001, port, Duration::from_secs(5)).unwrap();
            let answer = client
                .request(request(false), Duration::from_secs(5))
                .unwrap();
            client.ready().unwrap();
            answer
        });
        let mut session = None;
        let mut ready = false;
        for _ in 0..5000 {
            for event in server.poll() {
                match event {
                    RejoinServerEvent::Request {
                        session: s,
                        request,
                    } => {
                        assert_eq!(request.slot, 1);
                        assert!(!request.snapshot);
                        server.accept(s, accept_for(2000, None), None).unwrap();
                        session = Some(s);
                    }
                    RejoinServerEvent::Ready { session: s } => {
                        assert_eq!(Some(s), session);
                        ready = true;
                    }
                    RejoinServerEvent::SnapshotSent { .. } => panic!("no snapshot was sent"),
                    RejoinServerEvent::Closed { .. } => {}
                }
            }
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(ready);
        let accept = handle.join().unwrap().expect("accepted");
        assert_eq!(accept, accept_for(2000, None));
    }

    /// The survivor streams a 24 MB snapshot to a rejoiner that reads
    /// slowly: no poll blocks (the socket's window is the flow control),
    /// and the rejoiner gets every byte.
    #[test]
    fn a_large_snapshot_streams_without_blocking_the_survivor() {
        let bytes = state_bytes(24 << 20, 11);
        let expected = bytes.clone();
        let mut server = RejoinServer::bind(0x7f00_0001, 0).unwrap();
        let port = server.local_port().unwrap();
        let handle = std::thread::spawn(move || {
            let mut client =
                RejoinClient::connect(0x7f00_0001, port, Duration::from_secs(5)).unwrap();
            let accept = client
                .request(request(true), Duration::from_secs(5))
                .unwrap()
                .expect("accepted");
            let offer = accept.snapshot.expect("a snapshot is offered");
            let mut calls = 0;
            let snapshot = client
                .receive_snapshot(offer, Duration::from_secs(10), |done, total| {
                    calls += 1;
                    assert!(done <= total);
                    // A slow reader for the first few chunks.
                    if done < 8 {
                        std::thread::sleep(Duration::from_millis(30));
                    }
                })
                .unwrap();
            assert_eq!(calls, offer.chunks);
            client.ready().unwrap();
            (accept, snapshot)
        });
        let mut sent = false;
        let mut ready = false;
        let mut slowest = Duration::ZERO;
        let started = std::time::Instant::now();
        while !ready && started.elapsed() < Duration::from_secs(60) {
            let at = std::time::Instant::now();
            for event in server.poll() {
                match event {
                    RejoinServerEvent::Request { session, request } => {
                        assert!(request.snapshot);
                        let accept = accept_for(3000, Some(&bytes));
                        server.accept(session, accept, Some(bytes.clone())).unwrap();
                    }
                    RejoinServerEvent::SnapshotSent { .. } => sent = true,
                    RejoinServerEvent::Ready { .. } => ready = true,
                    RejoinServerEvent::Closed { .. } => assert!(ready, "the session broke"),
                }
            }
            slowest = slowest.max(at.elapsed());
            std::thread::sleep(Duration::from_micros(200));
        }
        assert!(sent && ready);
        assert!(
            slowest < Duration::from_millis(250),
            "a poll took {slowest:?}"
        );
        let (accept, snapshot) = handle.join().unwrap();
        assert_eq!(accept, accept_for(3000, Some(&expected)));
        assert!(snapshot == expected, "the snapshot arrived changed");
    }

    /// The survivor dies mid-transfer: the rejoiner's receive fails as a
    /// lost connection (it asks the next human), not as bad data (which
    /// would make it re-simulate with this survivor's log).
    #[test]
    fn the_survivor_dropping_mid_transfer_fails_the_receive() {
        let bytes = state_bytes(32 << 20, 5);
        let mut server = RejoinServer::bind(0x7f00_0001, 0).unwrap();
        let port = server.local_port().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::spawn(move || {
            let mut client =
                RejoinClient::connect(0x7f00_0001, port, Duration::from_secs(5)).unwrap();
            let accept = client
                .request(request(true), Duration::from_secs(5))
                .unwrap()
                .expect("accepted");
            let offer = accept.snapshot.expect("offered");
            client.receive_snapshot(offer, Duration::from_secs(10), |done, _| {
                if done == 3 {
                    let _ = tx.send(());
                    // Let the survivor die while we hold the rest unread.
                    std::thread::sleep(Duration::from_millis(200));
                }
            })
        });
        let started = std::time::Instant::now();
        loop {
            assert!(started.elapsed() < Duration::from_secs(30));
            for event in server.poll() {
                if let RejoinServerEvent::Request { session, .. } = event {
                    let accept = accept_for(500, Some(&bytes));
                    server.accept(session, accept, Some(bytes.clone())).unwrap();
                }
            }
            if rx.try_recv().is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(server);
        let error = handle.join().unwrap().unwrap_err();
        assert_ne!(error.kind(), io::ErrorKind::InvalidData, "{error}");
    }

    /// A survivor that stops sending (alive, but its link is gone) fails
    /// the receive after the stall timeout.
    #[test]
    fn a_stalled_transfer_times_out() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let bytes = state_bytes(3 * SNAPSHOT_CHUNK, 1);
        let offer = SnapshotOffer::of(&bytes, 0);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 256];
            while take_message(&mut buf).unwrap().is_none() {
                let n = stream.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
            }
            let mut accept = accept_for(100, None);
            accept.snapshot = Some(offer);
            write_message(&mut stream, &RejoinMessage::Accept(accept)).unwrap();
            let first = RejoinMessage::Chunk {
                index: 0,
                data: snapshot_chunk(&bytes, 0).to_vec(),
            };
            write_message(&mut stream, &first).unwrap();
            std::thread::sleep(Duration::from_secs(2));
            drop(stream);
        });
        let mut client = RejoinClient::connect(0x7f00_0001, port, Duration::from_secs(5)).unwrap();
        let accept = client
            .request(request(true), Duration::from_secs(5))
            .unwrap()
            .unwrap();
        let at = std::time::Instant::now();
        let error = client
            .receive_snapshot(
                accept.snapshot.unwrap(),
                Duration::from_millis(300),
                |_, _| {},
            )
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(at.elapsed() < Duration::from_secs(2));
        server.join().unwrap();
    }

    #[test]
    fn a_request_of_another_version_gets_a_deny_it_can_read() {
        let mut server = RejoinServer::bind(0x7f00_0001, 0).unwrap();
        let port = server.local_port().unwrap();
        let handle = std::thread::spawn(move || {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            // A version 1 request (no flags byte).
            let mut payload = REJOIN_MAGIC.to_vec();
            payload.extend_from_slice(&1u16.to_le_bytes());
            payload.push(KIND_REQUEST);
            payload.extend_from_slice(&[0; 13]);
            let mut framed = Vec::new();
            frame_payload(&payload, &mut framed);
            stream.write_all(&framed).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).unwrap();
            answer
        });
        let started = std::time::Instant::now();
        let mut closed = false;
        while !closed && started.elapsed() < Duration::from_secs(10) {
            for event in server.poll() {
                assert!(!matches!(event, RejoinServerEvent::Request { .. }));
                closed |= matches!(event, RejoinServerEvent::Closed { .. });
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(closed);
        let answer = handle.join().unwrap();
        let (payload, _) = front_payload(&answer).unwrap().unwrap();
        assert_eq!(payload_version(payload), Some(1));
        assert_eq!(payload[6..], [KIND_DENY, RejoinDeny::Version as u8]);
    }
}
