//! Packetizing and parsing net commands, retail `NetPacket.cpp`.
//!
//! A packet is a run of commands. Each command is a set of tagged header
//! fields followed by `'D'` and its type's data:
//!
//! | tag | field | bytes |
//! |-----|-------|-------|
//! | `T` | `NetCommandType` | 1 |
//! | `F` | execution frame | 4 (LE) |
//! | `R` | relay mask | 1 |
//! | `P` | player ID | 1 |
//! | `C` | command ID | 2 (LE) |
//! | `D` | start of data | type-specific |
//! | `Z` | repeat the previous ack or empty frame info | 0 |
//!
//! `NetPacket::add*Command` writes a header field only when it differs
//! from the previous command's (the packet starts from type 0, frame 0,
//! relay 0, player 0, command ID 0), and writes `C` only when the ID is not
//! the previous ID plus one or the player changed. Which fields a type
//! carries, and their order, vary per type exactly as retail writes them;
//! see [`compressed_fields`]. The parser starts from the same state except
//! that it expects command ID 1 first.
//!
//! Deviations from retail, all on malformed or impossible input:
//! - reads past the packet end yield zero bytes instead of stale memory;
//! - a received packet longer than [`MAX_PACKET_SIZE`] is clipped to it
//!   (retail reads past its 476-byte buffer);
//! - a `Z` with no previous ack to repeat is skipped (retail dereferences
//!   NULL or garbage);
//! - `ConstructNetCommandMsgFromRawData` stops at an unknown tag (retail
//!   loops forever);
//! - retail's `isRoomForLoadCompleteMessage` (also used for timeout-start)
//!   forgets the 3-byte `C` field and can overrun the packet buffer; the
//!   port keeps retail's check and additionally refuses a command that
//!   would really exceed [`MAX_PACKET_SIZE`];
//! - `FillBufferWithAckCommand` reads its IDs through a mis-cast pointer;
//!   the port writes the real ack data (acks are never wrapped in practice).

use crate::command::{
    argument_data_size, AckData, CommandIdGenerator, GameMessage, NetCommandBody, NetCommandMsg,
    NetCommandType, ReplayArgument, SharedCommand, WrapperData, ARGUMENTDATATYPE_BOOLEAN,
    ARGUMENTDATATYPE_DRAWABLEID, ARGUMENTDATATYPE_INTEGER, ARGUMENTDATATYPE_LOCATION,
    ARGUMENTDATATYPE_OBJECTID, ARGUMENTDATATYPE_PIXEL, ARGUMENTDATATYPE_PIXELREGION,
    ARGUMENTDATATYPE_REAL, ARGUMENTDATATYPE_TEAMID, ARGUMENTDATATYPE_TIMESTAMP,
    ARGUMENTDATATYPE_UNKNOWN, ARGUMENTDATATYPE_WIDECHAR,
};
use crate::command_list::{NetCommandList, NetCommandRef};
use crate::transport::TransportMessage;
pub use crate::transport::MAX_PACKET_SIZE;

/// A header field tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// `'T'`, command type.
    Type,
    /// `'F'`, execution frame.
    Frame,
    /// `'R'`, relay.
    Relay,
    /// `'P'`, player ID.
    Player,
    /// `'C'`, command ID.
    CommandId,
}

impl Field {
    pub fn tag(self) -> u8 {
        match self {
            Field::Type => b'T',
            Field::Frame => b'F',
            Field::Relay => b'R',
            Field::Player => b'P',
            Field::CommandId => b'C',
        }
    }

    /// Tag plus value.
    fn size(self) -> usize {
        match self {
            Field::Type | Field::Relay | Field::Player => 2,
            Field::Frame => 5,
            Field::CommandId => 3,
        }
    }
}

use Field::{CommandId as C, Frame as F, Player as P, Relay as R, Type as T};

/// The header fields `NetPacket::add<Type>Command` may write, in the order
/// it writes them; `None` for types `addCommand` silently accepts without
/// writing anything (mangler, disconnect start/end).
pub fn compressed_fields(command_type: NetCommandType) -> Option<&'static [Field]> {
    use NetCommandType::*;
    Some(match command_type {
        GameCommand | FrameInfo | Chat | FrameResendRequest | DisconnectScreenOff
        | DisconnectFrame => &[T, F, R, P, C],
        RunAhead | DestroyPlayer | PlayerLeave => &[T, R, F, P, C],
        RunAheadMetrics | DisconnectPlayer | DisconnectVote | LoadComplete | TimeoutStart
        | Wrapper | File | FileAnnounce | FileProgress => &[T, R, P, C],
        KeepAlive | DisconnectKeepAlive | PacketRouterQuery | PacketRouterAck | DisconnectChat
        | Progress => &[T, R, P],
        AckBoth | AckStage1 | AckStage2 => &[T, P],
        _ => return None,
    })
}

/// The fields `NetPacket::isRoomFor<Type>Message` counts. Only load
/// complete and timeout start differ from [`compressed_fields`]: both use
/// `isRoomForLoadCompleteMessage`, which leaves out `C`.
fn room_fields(command_type: NetCommandType) -> Option<&'static [Field]> {
    use NetCommandType::*;
    match command_type {
        LoadComplete | TimeoutStart => Some(&[T, R, P]),
        other => compressed_fields(other),
    }
}

/// The header `NetPacket::FillBufferWith<Type>` writes unconditionally, in
/// order; `None` where retail has no fill function (wrapper and the
/// unpacketized types).
pub fn full_fields(command_type: NetCommandType) -> Option<&'static [Field]> {
    use NetCommandType::*;
    Some(match command_type {
        GameCommand | FrameInfo | Chat => &[T, F, R, P, C],
        RunAhead | DestroyPlayer | PlayerLeave => &[T, R, F, P, C],
        RunAheadMetrics | DisconnectPlayer | DisconnectVote | LoadComplete | TimeoutStart
        | File | FileAnnounce | FileProgress | DisconnectFrame | DisconnectScreenOff
        | FrameResendRequest => &[T, R, P, C],
        KeepAlive | DisconnectKeepAlive | PacketRouterQuery | PacketRouterAck | DisconnectChat
        | Progress => &[T, R, P],
        AckBoth | AckStage1 | AckStage2 => &[T, P],
        _ => return None,
    })
}

fn write_argument(out: &mut Vec<u8>, argument: &ReplayArgument) {
    match *argument {
        ReplayArgument::Integer(v)
        | ReplayArgument::ObjectId(v)
        | ReplayArgument::DrawableId(v) => out.extend_from_slice(&v.to_le_bytes()),
        ReplayArgument::Real(v) => out.extend_from_slice(&v.to_le_bytes()),
        ReplayArgument::Boolean(v) => out.push(u8::from(v)),
        ReplayArgument::TeamId(v) | ReplayArgument::Timestamp(v) => {
            out.extend_from_slice(&v.to_le_bytes())
        }
        ReplayArgument::Location { x, y, z } => {
            for v in [x, y, z] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        ReplayArgument::Pixel { x, y } => {
            for v in [x, y] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        ReplayArgument::PixelRegion {
            lo_x,
            lo_y,
            hi_x,
            hi_y,
        } => {
            for v in [lo_x, lo_y, hi_x, hi_y] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        ReplayArgument::WideChar(v) => out.extend_from_slice(&v.to_le_bytes()),
    }
}

/// UTF-16 text as retail sends it: an `UnsignedByte` length (the real
/// length truncated) and that many code units.
fn write_text(out: &mut Vec<u8>, text: &[u16]) {
    let length = text.len() as u8;
    out.push(length);
    for unit in &text[..usize::from(length)] {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

/// An ASCII filename as `strcpy` writes it: up to the first NUL, then NUL.
fn write_filename(out: &mut Vec<u8>, name: &[u8]) {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    out.extend_from_slice(&name[..end]);
    out.push(0);
}

/// The bytes after `'D'`, as the `add*Command` and `FillBufferWith*`
/// functions write them.
pub fn write_payload(body: &NetCommandBody, out: &mut Vec<u8>) {
    use NetCommandBody as B;
    match body {
        B::GameCommand(message) => {
            out.extend_from_slice(&message.message_type.to_le_bytes());
            let runs = message.argument_type_runs();
            out.push(runs.len() as u8);
            for (data_type, count) in &runs {
                out.push(*data_type);
                out.push(*count as u8);
            }
            for argument in message.wire_arguments() {
                write_argument(out, argument);
            }
        }
        B::AckBoth(ack) | B::AckStage1(ack) | B::AckStage2(ack) => {
            out.extend_from_slice(&ack.command_id.to_le_bytes());
            out.push(ack.original_player_id);
        }
        B::FrameInfo { command_count } => out.extend_from_slice(&command_count.to_le_bytes()),
        B::PlayerLeave { leaving_player_id } => out.push(*leaving_player_id),
        B::RunAheadMetrics {
            average_latency,
            average_fps,
        } => {
            out.extend_from_slice(&average_latency.to_le_bytes());
            out.extend_from_slice(&(*average_fps as u16).to_le_bytes());
        }
        B::RunAhead {
            run_ahead,
            frame_rate,
        } => {
            out.extend_from_slice(&run_ahead.to_le_bytes());
            out.push(*frame_rate);
        }
        B::DestroyPlayer { player_index } => out.extend_from_slice(&player_index.to_le_bytes()),
        B::KeepAlive
        | B::DisconnectKeepAlive
        | B::PacketRouterQuery
        | B::PacketRouterAck
        | B::LoadComplete
        | B::TimeoutStart => {}
        B::DisconnectChat { text } => write_text(out, text),
        B::Chat { text, player_mask } => {
            write_text(out, text);
            out.extend_from_slice(&player_mask.to_le_bytes());
        }
        B::Progress { percentage } => out.push(*percentage),
        B::Wrapper(wrapper) => {
            out.extend_from_slice(&wrapper.wrapped_command_id.to_le_bytes());
            out.extend_from_slice(&wrapper.chunk_number.to_le_bytes());
            out.extend_from_slice(&wrapper.num_chunks.to_le_bytes());
            out.extend_from_slice(&wrapper.total_data_length.to_le_bytes());
            out.extend_from_slice(&(wrapper.data.len() as u32).to_le_bytes());
            out.extend_from_slice(&wrapper.data_offset.to_le_bytes());
            out.extend_from_slice(&wrapper.data);
        }
        B::File {
            portable_filename,
            data,
        } => {
            write_filename(out, portable_filename);
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
        B::FileAnnounce {
            portable_filename,
            file_id,
            player_mask,
        } => {
            write_filename(out, portable_filename);
            out.extend_from_slice(&file_id.to_le_bytes());
            out.push(*player_mask);
        }
        B::FileProgress { file_id, progress } => {
            out.extend_from_slice(&file_id.to_le_bytes());
            out.extend_from_slice(&progress.to_le_bytes());
        }
        B::DisconnectPlayer {
            disconnect_slot,
            disconnect_frame,
        } => {
            out.push(*disconnect_slot);
            out.extend_from_slice(&disconnect_frame.to_le_bytes());
        }
        B::DisconnectVote { slot, vote_frame } => {
            out.push(*slot);
            out.extend_from_slice(&vote_frame.to_le_bytes());
        }
        B::DisconnectFrame { disconnect_frame } => {
            out.extend_from_slice(&disconnect_frame.to_le_bytes())
        }
        B::DisconnectScreenOff { new_frame } => out.extend_from_slice(&new_frame.to_le_bytes()),
        B::FrameResendRequest { frame_to_resend } => {
            out.extend_from_slice(&frame_to_resend.to_le_bytes())
        }
        B::ManglerQuery | B::ManglerResponse | B::DisconnectStart | B::DisconnectEnd => {}
    }
}

fn payload_len(body: &NetCommandBody) -> usize {
    let mut out = Vec::new();
    write_payload(body, &mut out);
    out.len()
}

fn write_field(out: &mut Vec<u8>, field: Field, msg: &NetCommandMsg, relay: u8) {
    out.push(field.tag());
    match field {
        Field::Type => out.push(msg.command_type().value() as u8),
        Field::Frame => out.extend_from_slice(&msg.execution_frame.to_le_bytes()),
        Field::Relay => out.push(relay),
        Field::Player => out.push(msg.player_id as u8),
        Field::CommandId => out.extend_from_slice(&msg.id.to_le_bytes()),
    }
}

/// `NetPacket::GetGameCommandSize`. Retail sums into an `UnsignedShort`,
/// so the result wraps at 65536.
fn game_command_size(message: &GameMessage) -> u32 {
    let mut msglen: u16 = 15; // F, P, R, T, C fields and 'D'
    msglen = msglen.wrapping_add(4 + 1);
    for (data_type, count) in message.argument_type_runs() {
        msglen = msglen.wrapping_add(2);
        msglen = msglen.wrapping_add((count * argument_data_size(data_type)) as u16);
    }
    u32::from(msglen)
}

fn text_units(text: &[u16]) -> u32 {
    u32::from(text.len() as u8)
}

fn filename_len(name: &[u8]) -> u32 {
    name.iter().position(|&b| b == 0).unwrap_or(name.len()) as u32
}

/// `NetPacket::GetBufferSizeNeededForCommand`: each type's uncompressed
/// size as retail's `Get*CommandSize` functions compute it. Several of
/// those disagree with what `FillBufferWith*` writes (run-ahead metrics,
/// load complete and timeout start come up short); the totals are kept
/// as retail has them because they decide the wrapper chunking.
pub fn buffer_size_needed_for_command(msg: &NetCommandMsg) -> u32 {
    use NetCommandBody as B;
    match &msg.body {
        B::GameCommand(message) => game_command_size(message),
        B::AckBoth(_) | B::AckStage1(_) | B::AckStage2(_) => 8,
        B::FrameInfo { .. } => 17,
        B::PlayerLeave { .. } => 16,
        B::RunAheadMetrics { .. } => 15,
        B::RunAhead { .. } => 18,
        B::DestroyPlayer { .. } => 19,
        B::KeepAlive | B::DisconnectKeepAlive | B::PacketRouterQuery | B::PacketRouterAck => 7,
        B::DisconnectPlayer { .. } | B::DisconnectVote { .. } => 15,
        B::DisconnectChat { text } => 8 + 2 * text_units(text),
        B::Chat { text, .. } => 20 + 2 * text_units(text),
        B::Progress { .. } => 8,
        B::LoadComplete | B::TimeoutStart => 7,
        B::Wrapper(_) => 32,
        B::File {
            portable_filename,
            data,
        } => 15 + filename_len(portable_filename) + data.len() as u32,
        B::FileAnnounce {
            portable_filename, ..
        } => 14 + filename_len(portable_filename),
        B::FileProgress { .. } => 16,
        B::DisconnectFrame { .. }
        | B::DisconnectScreenOff { .. }
        | B::FrameResendRequest { .. } => 14,
        B::ManglerQuery | B::ManglerResponse | B::DisconnectStart | B::DisconnectEnd => 0,
    }
}

/// `NetPacket::FillBufferWithCommand`: the command with every header field
/// present. Types without a fill function produce nothing.
pub fn fill_buffer_with_command(command: &NetCommandRef) -> Vec<u8> {
    let msg = command.command();
    let mut out = Vec::new();
    if let Some(fields) = full_fields(msg.command_type()) {
        for &field in fields {
            write_field(&mut out, field, msg, command.relay);
        }
        out.push(b'D');
        write_payload(&msg.body, &mut out);
    }
    out
}

/// A cursor over packet bytes that reads zeros past the end.
struct Reader<'a> {
    data: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> u8 {
        let value = self.data.get(self.i).copied().unwrap_or(0);
        self.i += 1;
        value
    }

    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        for slot in &mut out {
            *slot = self.byte();
        }
        out
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.bytes())
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.bytes())
    }

    fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.bytes())
    }

    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.bytes())
    }

    fn vec(&mut self, length: usize) -> Vec<u8> {
        (0..length).map(|_| self.byte()).collect()
    }

    /// The `readDisconnectChatMessage` / `readChatMessage` text: a length
    /// byte and code units, cut at the first NUL by `UnicodeString::set`.
    fn text(&mut self) -> Vec<u16> {
        let length = usize::from(self.byte());
        let mut units: Vec<u16> = (0..length).map(|_| self.u16()).collect();
        if let Some(nul) = units.iter().position(|&u| u == 0) {
            units.truncate(nul);
        }
        units
    }

    /// A NUL-terminated filename (the NUL is consumed). Stops at the end
    /// of the data rather than reading on.
    fn filename(&mut self) -> Vec<u8> {
        let mut name = Vec::new();
        while self.i < self.data.len() && self.data[self.i] != 0 {
            name.push(self.data[self.i]);
            self.i += 1;
        }
        self.i += 1;
        name
    }

    /// `readGameMessageArgumentFromPacket`.
    fn argument(&mut self, data_type: u8) -> Option<ReplayArgument> {
        Some(match data_type {
            ARGUMENTDATATYPE_INTEGER => ReplayArgument::Integer(self.i32()),
            ARGUMENTDATATYPE_REAL => ReplayArgument::Real(self.f32()),
            ARGUMENTDATATYPE_BOOLEAN => ReplayArgument::Boolean(self.byte() != 0),
            ARGUMENTDATATYPE_OBJECTID => ReplayArgument::ObjectId(self.i32()),
            ARGUMENTDATATYPE_DRAWABLEID => ReplayArgument::DrawableId(self.i32()),
            ARGUMENTDATATYPE_TEAMID => ReplayArgument::TeamId(self.u32()),
            ARGUMENTDATATYPE_LOCATION => ReplayArgument::Location {
                x: self.f32(),
                y: self.f32(),
                z: self.f32(),
            },
            ARGUMENTDATATYPE_PIXEL => ReplayArgument::Pixel {
                x: self.i32(),
                y: self.i32(),
            },
            ARGUMENTDATATYPE_PIXELREGION => ReplayArgument::PixelRegion {
                lo_x: self.i32(),
                lo_y: self.i32(),
                hi_x: self.i32(),
                hi_y: self.i32(),
            },
            ARGUMENTDATATYPE_TIMESTAMP => ReplayArgument::Timestamp(self.u32()),
            ARGUMENTDATATYPE_WIDECHAR => ReplayArgument::WideChar(self.u16()),
            _ => return None,
        })
    }

    /// `NetPacket::readGameMessage`, including its run bookkeeping: a run
    /// with count 0 never brings `argsLeftForType` back to 0, so the rest
    /// of the arguments are read with the earlier type.
    fn game_message(&mut self) -> Option<GameMessage> {
        let mut message = GameMessage::new(self.i32());
        let num_arg_types = self.byte();
        let mut runs: Vec<(u8, i32)> = Vec::new();
        let mut total_arg_count = 0i32;
        for _ in 0..num_arg_types {
            let data_type = self.byte();
            let count = self.byte();
            runs.push((data_type, i32::from(count)));
            total_arg_count += i32::from(count);
        }
        let mut run = 0usize;
        let mut last_type = ARGUMENTDATATYPE_UNKNOWN;
        let mut args_left = 0i32;
        if let Some(&(data_type, count)) = runs.first() {
            last_type = data_type;
            args_left = count;
        }
        for _ in 0..total_arg_count {
            if let Some(argument) = self.argument(last_type) {
                message.arguments.push(argument);
            }
            args_left -= 1;
            if args_left == 0 {
                if run >= runs.len() {
                    return None;
                }
                run += 1;
                if let Some(&(data_type, count)) = runs.get(run) {
                    args_left = count;
                    last_type = data_type;
                }
            }
        }
        Some(message)
    }

    /// The `read*Message` function for `command_type`; `None` for types the
    /// parser's switch has no case for.
    fn body(&mut self, command_type: NetCommandType) -> Option<NetCommandBody> {
        use NetCommandBody as B;
        use NetCommandType as K;
        let ack = |r: &mut Self| AckData {
            command_id: r.u16(),
            original_player_id: r.byte(),
        };
        Some(match command_type {
            K::GameCommand => B::GameCommand(self.game_message()?),
            K::AckBoth => B::AckBoth(ack(self)),
            K::AckStage1 => B::AckStage1(ack(self)),
            K::AckStage2 => B::AckStage2(ack(self)),
            K::FrameInfo => B::FrameInfo {
                command_count: self.u16(),
            },
            K::PlayerLeave => B::PlayerLeave {
                leaving_player_id: self.byte(),
            },
            K::RunAheadMetrics => B::RunAheadMetrics {
                average_latency: self.f32(),
                average_fps: i32::from(self.u16()),
            },
            K::RunAhead => B::RunAhead {
                run_ahead: self.u16(),
                frame_rate: self.byte(),
            },
            K::DestroyPlayer => B::DestroyPlayer {
                player_index: self.u32(),
            },
            K::KeepAlive => B::KeepAlive,
            K::DisconnectKeepAlive => B::DisconnectKeepAlive,
            K::DisconnectPlayer => B::DisconnectPlayer {
                disconnect_slot: self.byte(),
                disconnect_frame: self.u32(),
            },
            K::PacketRouterQuery => B::PacketRouterQuery,
            K::PacketRouterAck => B::PacketRouterAck,
            K::DisconnectChat => B::DisconnectChat { text: self.text() },
            K::DisconnectVote => B::DisconnectVote {
                slot: self.byte(),
                vote_frame: self.u32(),
            },
            K::Chat => B::Chat {
                text: self.text(),
                player_mask: self.i32(),
            },
            K::Progress => B::Progress {
                percentage: self.byte(),
            },
            K::LoadComplete => B::LoadComplete,
            K::TimeoutStart => B::TimeoutStart,
            K::Wrapper => {
                let wrapped_command_id = self.u16();
                let chunk_number = self.u32();
                let num_chunks = self.u32();
                let total_data_length = self.u32();
                let data_length = self.u32();
                let data_offset = self.u32();
                // Clipped to what is left; retail copies blindly.
                let available = self.data.len().saturating_sub(self.i);
                let take = (data_length as usize).min(available);
                let data = self.vec(take);
                self.i += data_length as usize - take;
                B::Wrapper(WrapperData {
                    wrapped_command_id,
                    chunk_number,
                    num_chunks,
                    total_data_length,
                    data_offset,
                    data,
                })
            }
            K::File => {
                let portable_filename = self.filename();
                let data_length = self.u32() as usize;
                let available = self.data.len().saturating_sub(self.i);
                let data = self.vec(data_length.min(available));
                self.i += data_length - data_length.min(available);
                B::File {
                    portable_filename,
                    data,
                }
            }
            K::FileAnnounce => B::FileAnnounce {
                portable_filename: self.filename(),
                file_id: self.u16(),
                player_mask: self.byte(),
            },
            K::FileProgress => B::FileProgress {
                file_id: self.u16(),
                progress: self.i32(),
            },
            K::DisconnectFrame => B::DisconnectFrame {
                disconnect_frame: self.u32(),
            },
            K::DisconnectScreenOff => B::DisconnectScreenOff {
                new_frame: self.u32(),
            },
            K::FrameResendRequest => B::FrameResendRequest {
                frame_to_resend: self.u32(),
            },
            _ => return None,
        })
    }
}

/// `NetPacket::ConstructNetCommandMsgFromRawData`: parses one command in
/// full form (as `FillBufferWithCommand` writes it). Fields absent from
/// the data default to type game command, frame 0, player 0, ID 0,
/// relay 0.
pub fn construct_net_command_msg_from_raw_data(data: &[u8]) -> Option<NetCommandRef> {
    let mut command_type = NetCommandType::GameCommand.value() as u8;
    let mut command_id: u16 = 0;
    let mut frame: u32 = 0;
    let mut player_id: u8 = 0;
    let mut relay: u8 = 0;
    let mut reader = Reader { data, i: 0 };
    while reader.i < data.len() {
        match reader.byte() {
            b'T' => command_type = reader.byte(),
            b'R' => relay = reader.byte(),
            b'P' => player_id = reader.byte(),
            b'C' => command_id = reader.u16(),
            b'F' => frame = reader.u32(),
            b'D' => {
                let kind = NetCommandType::from_u8(command_type)?;
                let body = reader.body(kind)?;
                let msg = NetCommandMsg {
                    timestamp: 0,
                    execution_frame: frame,
                    player_id: u32::from(player_id),
                    id: command_id,
                    body,
                };
                let mut command = NetCommandRef::new(msg.shared());
                command.relay = relay;
                return Some(command);
            }
            _ => return None,
        }
    }
    None
}

/// `NetPacket`.
#[derive(Debug, Clone)]
pub struct NetPacket {
    /// `m_packet[0..m_packetLen]`.
    packet: Vec<u8>,
    addr: u32,
    port: u16,
    /// `m_numCommands`; -1 for a packet built from received data.
    num_commands: i32,
    last_command: Option<NetCommandRef>,
    last_frame: u32,
    last_command_id: u16,
    last_player_id: u8,
    last_command_type: u8,
    last_relay: u8,
    /// Enhanced only: a `Z` repeat also needs the same player, see
    /// [`Self::set_strict_repeats`].
    strict_repeats: bool,
}

impl Default for NetPacket {
    fn default() -> Self {
        Self::new()
    }
}

impl NetPacket {
    /// `NetPacket::NetPacket()` / `init`.
    pub fn new() -> Self {
        Self {
            packet: Vec::with_capacity(MAX_PACKET_SIZE),
            addr: 0,
            port: 0,
            num_commands: 0,
            last_command: None,
            last_frame: 0,
            last_command_id: 0,
            last_player_id: 0,
            last_command_type: 0,
            last_relay: 0,
            strict_repeats: false,
        }
    }

    /// Enhanced profile: only fold a frame info or ack into a `Z` repeat
    /// when its player is the one the receiver will inherit.
    ///
    /// Retail's `isFrameRepeat` and `isAckRepeat` (NetPacket.cpp) never
    /// compare the player, yet `getCommandList` gives a `Z` command the
    /// previous command's player. A packet router relaying player A's
    /// empty frame info for frame N and player B's for frame N+1, whose
    /// IDs happen to be consecutive (every peer's generator advances about
    /// one ID a frame), sends B's as `Z` and the receiver books it as A's
    /// count for N+1. A's real commands for N+1 then exceed that count,
    /// `FrameData::allCommandsReady` asks for a resend nobody can answer,
    /// and the game waits out the disconnect screen. The decoder is
    /// unchanged, so such packets still read correctly on retail.
    pub fn set_strict_repeats(&mut self, strict: bool) {
        self.strict_repeats = strict;
    }

    /// `NetPacket::NetPacket(TransportMessage *)`.
    pub fn from_transport(message: &TransportMessage) -> Self {
        let mut packet = Self::new();
        let length = message.data.len().min(MAX_PACKET_SIZE);
        packet.packet.extend_from_slice(&message.data[..length]);
        packet.num_commands = -1;
        packet.addr = message.addr;
        packet.port = message.port;
        packet
    }

    /// A packet over raw bytes, as received (clipped like
    /// [`Self::from_transport`]).
    pub fn from_bytes(data: &[u8]) -> Self {
        Self::from_transport(&TransportMessage {
            data: data.to_vec(),
            addr: 0,
            port: 0,
        })
    }

    /// `reset`.
    pub fn reset(&mut self) {
        let strict = self.strict_repeats;
        *self = Self::new();
        self.strict_repeats = strict;
    }

    /// `setAddress`.
    pub fn set_address(&mut self, addr: u32, port: u16) {
        self.addr = addr;
        self.port = port;
    }

    /// `getAddr`.
    pub fn addr(&self) -> u32 {
        self.addr
    }

    /// `getPort`.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// `getData`.
    pub fn data(&self) -> &[u8] {
        &self.packet
    }

    /// `getLength`.
    pub fn len(&self) -> usize {
        self.packet.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packet.is_empty()
    }

    /// `getNumCommands`.
    pub fn num_commands(&self) -> i32 {
        self.num_commands
    }

    fn changed(&self, field: Field, msg: &NetCommandMsg, relay: u8) -> bool {
        match field {
            Field::Type => i32::from(self.last_command_type) != msg.command_type().value(),
            Field::Frame => self.last_frame != msg.execution_frame,
            Field::Relay => self.last_relay != relay,
            Field::Player => u32::from(self.last_player_id) != msg.player_id,
            // Decided separately from the player change.
            Field::CommandId => false,
        }
    }

    /// The `C` test every `add*Command` shares: the ID is not the previous
    /// plus one (in `int`, so 65535 + 1 never matches 0) or the player
    /// changed.
    fn needs_command_id(&self, msg: &NetCommandMsg, player_changed: bool) -> bool {
        i32::from(self.last_command_id) + 1 != i32::from(msg.id) || player_changed
    }

    /// The header bytes `fields` would add now.
    fn header_len(&self, fields: &[Field], msg: &NetCommandMsg, relay: u8) -> usize {
        let player_changed = self.changed(Field::Player, msg, relay);
        fields
            .iter()
            .filter(|&&field| match field {
                Field::CommandId => self.needs_command_id(msg, player_changed),
                other => self.changed(other, msg, relay),
            })
            .map(|field| field.size())
            .sum()
    }

    /// `NetPacket::addCommand`: appends the command if it fits, returning
    /// false when it does not. Types retail cannot packetize are accepted
    /// without writing anything, as retail's default case does.
    pub fn add_command(&mut self, command: &NetCommandRef) -> bool {
        let msg = command.command();
        let relay = command.relay;
        let command_type = msg.command_type();
        let Some(fields) = compressed_fields(command_type) else {
            return true;
        };
        match command_type {
            NetCommandType::FrameInfo if self.is_frame_repeat(command) => {
                if self.packet.len() >= MAX_PACKET_SIZE {
                    return false;
                }
                self.packet.push(b'Z');
                self.last_command_id = msg.id;
                self.last_command = Some(Self::remembered(command));
                self.last_frame = self.last_frame.wrapping_add(1);
                self.num_commands += 1;
                return true;
            }
            NetCommandType::AckBoth | NetCommandType::AckStage1 | NetCommandType::AckStage2
                if self.is_ack_repeat(command) =>
            {
                if self.packet.len() >= MAX_PACKET_SIZE {
                    return false;
                }
                self.packet.push(b'Z');
                self.num_commands += 1;
                self.last_command = Some(Self::remembered(command));
                return true;
            }
            _ => {}
        }

        let payload = payload_len(&msg.body);
        let room_fields = room_fields(command_type).unwrap_or(fields);
        let room = self.header_len(room_fields, msg, relay) + 1 + payload;
        if room + self.packet.len() > MAX_PACKET_SIZE {
            return false;
        }
        if self.header_len(fields, msg, relay) + 1 + payload + self.packet.len() > MAX_PACKET_SIZE {
            return false;
        }

        let mut need_new_command_id = false;
        for &field in fields {
            match field {
                Field::CommandId => {
                    if self.needs_command_id(msg, need_new_command_id) {
                        write_field(&mut self.packet, field, msg, relay);
                    }
                    self.last_command_id = msg.id;
                }
                other => {
                    if !self.changed(other, msg, relay) {
                        continue;
                    }
                    write_field(&mut self.packet, other, msg, relay);
                    match other {
                        Field::Type => self.last_command_type = command_type.value() as u8,
                        Field::Frame => self.last_frame = msg.execution_frame,
                        Field::Relay => self.last_relay = relay,
                        Field::Player => {
                            self.last_player_id = msg.player_id as u8;
                            need_new_command_id = true;
                        }
                        Field::CommandId => {}
                    }
                }
            }
        }
        self.packet.push(b'D');
        write_payload(&msg.body, &mut self.packet);
        self.num_commands += 1;
        self.last_command = Some(Self::remembered(command));
        true
    }

    /// `m_lastCommand = NEW_NETCOMMANDREF(msg->getCommand());
    /// m_lastCommand->setRelay(msg->getRelay());`
    fn remembered(command: &NetCommandRef) -> NetCommandRef {
        let mut copy = NetCommandRef::new(command.command.clone());
        copy.relay = command.relay;
        copy
    }

    /// `NetPacket::isFrameRepeat`: an empty frame info for the frame after
    /// the previous frame info, with the next ID and the same relay. The
    /// player is not compared, except with [`Self::set_strict_repeats`].
    fn is_frame_repeat(&self, command: &NetCommandRef) -> bool {
        let Some(last) = &self.last_command else {
            return false;
        };
        if self.strict_repeats && u32::from(self.last_player_id) != command.command.player_id {
            return false;
        }
        let NetCommandBody::FrameInfo { .. } = last.command.body else {
            return false;
        };
        let NetCommandBody::FrameInfo { command_count } = command.command.body else {
            return false;
        };
        command_count == 0
            && command.command.execution_frame == last.command.execution_frame.wrapping_add(1)
            && command.relay == last.relay
            && i32::from(command.command.id) == i32::from(last.command.id) + 1
    }

    /// `NetPacket::isAckRepeat`: same ack type as the previous command,
    /// acking the next command ID of the same original player, with the
    /// same relay. The acking player is not compared, except with
    /// [`Self::set_strict_repeats`].
    fn is_ack_repeat(&self, command: &NetCommandRef) -> bool {
        let Some(last) = &self.last_command else {
            return false;
        };
        if self.strict_repeats && u32::from(self.last_player_id) != command.command.player_id {
            return false;
        }
        if last.command.command_type() != command.command.command_type() {
            return false;
        }
        let (Some(last_ack), Some(ack)) = (last.command.body.ack(), command.command.body.ack())
        else {
            return false;
        };
        i32::from(last_ack.command_id) == i32::from(ack.command_id) - 1
            && last_ack.original_player_id == ack.original_player_id
            && command.relay == last.relay
    }

    /// `NetPacket::getCommandList`: parses every command, inserting each
    /// into a sorted [`NetCommandList`] with the relay it was sent with.
    pub fn get_command_list(&self) -> NetCommandList {
        let mut list = NetCommandList::new();
        let mut player_id: u8 = 0;
        let mut frame: u32 = 0;
        let mut command_id: u16 = 1;
        let mut command_type: u8 = 0;
        let mut relay: u8 = 0;
        let mut last_command: Option<SharedCommand> = None;
        let mut reader = Reader {
            data: &self.packet,
            i: 0,
        };

        while reader.i < self.packet.len() {
            match reader.byte() {
                b'T' => command_type = reader.byte(),
                b'F' => frame = reader.u32(),
                b'P' => player_id = reader.byte(),
                b'R' => relay = reader.byte(),
                b'C' => command_id = reader.u16(),
                b'D' => {
                    let Some(kind) = NetCommandType::from_u8(command_type) else {
                        continue;
                    };
                    let Some(body) = reader.body(kind) else {
                        continue;
                    };
                    let msg = NetCommandMsg {
                        timestamp: 0,
                        execution_frame: frame,
                        player_id: u32::from(player_id),
                        id: command_id,
                        body,
                    }
                    .shared();
                    if kind.requires_command_id() {
                        command_id = command_id.wrapping_add(1);
                    }
                    list.add_message_with_relay(msg.clone(), relay);
                    last_command = Some(msg);
                }
                b'Z' => {
                    let kind = NetCommandType::from_u8(command_type);
                    let body = match kind {
                        Some(
                            NetCommandType::AckStage1
                            | NetCommandType::AckStage2
                            | NetCommandType::AckBoth,
                        ) => {
                            let Some(last) = last_command.as_ref().and_then(|last| last.body.ack())
                            else {
                                continue;
                            };
                            let ack = AckData {
                                command_id: last.command_id.wrapping_add(1),
                                original_player_id: last.original_player_id,
                            };
                            match kind {
                                Some(NetCommandType::AckStage1) => NetCommandBody::AckStage1(ack),
                                Some(NetCommandType::AckStage2) => NetCommandBody::AckStage2(ack),
                                _ => NetCommandBody::AckBoth(ack),
                            }
                        }
                        Some(NetCommandType::FrameInfo) => {
                            frame = frame.wrapping_add(1);
                            NetCommandBody::FrameInfo { command_count: 0 }
                        }
                        _ => continue,
                    };
                    let kind = body.command_type();
                    let msg = NetCommandMsg {
                        timestamp: 0,
                        execution_frame: frame,
                        player_id: u32::from(player_id),
                        id: command_id,
                        body,
                    }
                    .shared();
                    if kind.requires_command_id() {
                        command_id = command_id.wrapping_add(1);
                    }
                    list.add_message_with_relay(msg.clone(), relay);
                    last_command = Some(msg);
                }
                // Unrecognised entry: skip the byte, as retail does.
                _ => {}
            }
        }
        list
    }

    /// `NetPacket::ConstructBigCommandPacketList`: splits a command that
    /// does not fit one packet into wrapper commands, one per packet.
    ///
    /// The command is serialised in full form, padded or cut to
    /// [`buffer_size_needed_for_command`] bytes (retail's buffer size), and
    /// chunked `MAX_PACKET_SIZE - 32` bytes at a time. Each wrapper takes a
    /// fresh ID from `ids` and the wrapped command's player and frame.
    /// Retail leaves each wrapper reference's relay uninitialised
    /// (`ref->setRelay(ref->getRelay())` on the new ref); its only caller,
    /// `Connection::sendNetCommandMsg`, re-parses the packets and sets the
    /// relay itself, so the port uses 0. Commands without IDs cannot be
    /// wrapped and give no packets.
    pub fn construct_big_command_packet_list(
        command: &NetCommandRef,
        ids: &mut CommandIdGenerator,
    ) -> Vec<NetPacket> {
        let msg = command.command();
        if !msg.command_type().requires_command_id() {
            return Vec::new();
        }
        let buffer_size = buffer_size_needed_for_command(msg) as usize;
        let mut big = fill_buffer_with_command(command);
        big.resize(buffer_size, 0);

        let wrapper_size = buffer_size_needed_for_command(&NetCommandMsg::new(
            NetCommandBody::Wrapper(WrapperData::default()),
        )) as usize;
        let per_packet = MAX_PACKET_SIZE - wrapper_size;
        let mut num_chunks = buffer_size / per_packet;
        if !buffer_size.is_multiple_of(per_packet) {
            num_chunks += 1;
        }

        let mut packets = Vec::with_capacity(num_chunks);
        let mut offset = 0usize;
        for chunk in 0..num_chunks {
            let size = per_packet.min(buffer_size - offset);
            let mut wrapper = NetCommandMsg::new(NetCommandBody::Wrapper(WrapperData {
                wrapped_command_id: msg.id,
                chunk_number: chunk as u32,
                num_chunks: num_chunks as u32,
                total_data_length: buffer_size as u32,
                data_offset: offset as u32,
                data: big[offset..offset + size].to_vec(),
            }));
            wrapper.id = ids.next_id();
            wrapper.player_id = msg.player_id;
            wrapper.execution_frame = msg.execution_frame;
            offset += size;

            let mut packet = NetPacket::new();
            packet.add_command(&NetCommandRef::new(wrapper.shared()));
            packets.push(packet);
        }
        packets
    }
}
