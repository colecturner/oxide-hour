// Based on EA's MessageStream.h, MessageStream.cpp and Recorder.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The command queue and the replay command scheduler.
//!
//! `GameMessage` is the owning Rust form of `GameMessage` and its argument
//! list. `CommandList` keeps the FIFO order of `GameMessageList` (and
//! `CommandList::reset` empties it), while [`append_frame_commands`] is
//! `RecorderClass::updatePlayback`'s per-frame advance: only records whose
//! frame equals the current frame are appended, so a late record stays
//! queued rather than catching up. [`cull_bad_commands`] is
//! `RecorderClass::cullBadCommands`, which keeps player input from injecting
//! network commands during playback.
//!
//! The message numbers below are the fixed values of the original's
//! `MSG_BEGIN_NETWORK_MESSAGES` block
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Include/Common/MessageStream.h:486-608`).
//! Counting the enumerators from the `= 1000` marker gives 1068, 1074, 1092
//! and 1095 for the move, stop, replay camera and logic CRC.
use crate::object::ObjectId;
use iron_dunes_formats::ini::XferCrc;
use std::collections::VecDeque;

/// `MSG_CLEAR_GAME_DATA`.
pub const MSG_CLEAR_GAME_DATA: i32 = 27;
/// `MSG_NEW_GAME`.
pub const MSG_NEW_GAME: i32 = 28;
/// `MSG_BEGIN_NETWORK_MESSAGES`.
pub const MSG_BEGIN_NETWORK_MESSAGES: i32 = 1000;
/// `MSG_DO_MOVETO`.
pub const MSG_DO_MOVETO: i32 = 1068;
/// `MSG_DO_STOP`.
pub const MSG_DO_STOP: i32 = 1074;
/// `MSG_SET_REPLAY_CAMERA`.
pub const MSG_SET_REPLAY_CAMERA: i32 = 1092;
/// `MSG_LOGIC_CRC`.
pub const MSG_LOGIC_CRC: i32 = 1095;
/// `GameMessage::MSG_ENABLE_RETALIATION_MODE`.
pub const MSG_ENABLE_RETALIATION_MODE: i32 = 1097;
/// `MSG_END_NETWORK_MESSAGES`.
pub const MSG_END_NETWORK_MESSAGES: i32 = 1999;

/// `GameMessageArgumentDataType`'s values, in the original's order.
const ARGUMENTDATATYPE_INTEGER: u32 = 0;
const ARGUMENTDATATYPE_REAL: u32 = 1;
const ARGUMENTDATATYPE_BOOLEAN: u32 = 2;
const ARGUMENTDATATYPE_OBJECTID: u32 = 3;
const ARGUMENTDATATYPE_DRAWABLEID: u32 = 4;
const ARGUMENTDATATYPE_TEAMID: u32 = 5;
const ARGUMENTDATATYPE_LOCATION: u32 = 6;
const ARGUMENTDATATYPE_PIXEL: u32 = 7;
const ARGUMENTDATATYPE_PIXELREGION: u32 = 8;
const ARGUMENTDATATYPE_TIMESTAMP: u32 = 9;
const ARGUMENTDATATYPE_WIDECHAR: u32 = 10;

/// One `GameMessageArgument`: the data type and the data of `m_data`.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageArgument {
    /// `ARGUMENTDATATYPE_INTEGER`.
    Integer(i32),
    /// `ARGUMENTDATATYPE_REAL`.
    Real(f32),
    /// `ARGUMENTDATATYPE_BOOLEAN` (`Bool` is one byte in the original).
    Boolean(bool),
    /// `ARGUMENTDATATYPE_OBJECTID`.
    ObjectId(ObjectId),
    /// `ARGUMENTDATATYPE_DRAWABLEID`.
    DrawableId(u32),
    /// `ARGUMENTDATATYPE_TEAMID`.
    TeamId(u32),
    /// `ARGUMENTDATATYPE_LOCATION`: a `Coord3D`.
    Location([f32; 3]),
    /// `ARGUMENTDATATYPE_PIXEL`: an `ICoord2D`.
    Pixel([i32; 2]),
    /// `ARGUMENTDATATYPE_PIXELREGION`: an `IRegion2D`, low then high.
    PixelRegion([i32; 4]),
    /// `ARGUMENTDATATYPE_TIMESTAMP`.
    Timestamp(u32),
    /// `ARGUMENTDATATYPE_WIDECHAR`.
    WideChar(u16),
}

impl MessageArgument {
    /// The original's argument data type.
    fn data_type(&self) -> u32 {
        match self {
            Self::Integer(_) => ARGUMENTDATATYPE_INTEGER,
            Self::Real(_) => ARGUMENTDATATYPE_REAL,
            Self::Boolean(_) => ARGUMENTDATATYPE_BOOLEAN,
            Self::ObjectId(_) => ARGUMENTDATATYPE_OBJECTID,
            Self::DrawableId(_) => ARGUMENTDATATYPE_DRAWABLEID,
            Self::TeamId(_) => ARGUMENTDATATYPE_TEAMID,
            Self::Location(_) => ARGUMENTDATATYPE_LOCATION,
            Self::Pixel(_) => ARGUMENTDATATYPE_PIXEL,
            Self::PixelRegion(_) => ARGUMENTDATATYPE_PIXELREGION,
            Self::Timestamp(_) => ARGUMENTDATATYPE_TIMESTAMP,
            Self::WideChar(_) => ARGUMENTDATATYPE_WIDECHAR,
        }
    }

    /// Add the argument's type and its replay-native little-endian value to
    /// a CRC. The value widths match `RecorderClass::writeArgument`
    /// (`Recorder.cpp:786-808`), whose `Bool` is one byte
    /// (`BaseType.h:132`); the type tag keeps equal payloads of different
    /// types distinct.
    fn xfer(&self, crc: &mut XferCrc) {
        crc.xfer(&self.data_type().to_le_bytes());
        match self {
            Self::Integer(value) => crc.xfer(&value.to_le_bytes()),
            Self::Real(value) => crc.xfer(&value.to_bits().to_le_bytes()),
            Self::Boolean(value) => crc.xfer(&[u8::from(*value)]),
            Self::ObjectId(value) | Self::TeamId(value) | Self::Timestamp(value) => {
                crc.xfer(&value.to_le_bytes())
            }
            Self::DrawableId(value) => crc.xfer(&value.to_le_bytes()),
            Self::Location(value) => {
                for part in value {
                    crc.xfer(&part.to_bits().to_le_bytes());
                }
            }
            Self::Pixel(value) => {
                for part in value {
                    crc.xfer(&part.to_le_bytes());
                }
            }
            Self::PixelRegion(value) => {
                for part in value {
                    crc.xfer(&part.to_le_bytes());
                }
            }
            Self::WideChar(value) => crc.xfer(&value.to_le_bytes()),
        }
    }
}

/// `GameMessage`: a message type, the player that issued it and its
/// arguments in append order.
#[derive(Debug, Clone, PartialEq)]
pub struct GameMessage {
    pub kind: i32,
    pub player: i32,
    pub arguments: Vec<MessageArgument>,
}

impl GameMessage {
    /// An empty message of `kind` from `player`.
    pub fn new(kind: i32, player: i32) -> Self {
        Self {
            kind,
            player,
            arguments: Vec::new(),
        }
    }

    /// `GameMessage::appendIntegerArgument`.
    pub fn append_integer_argument(&mut self, value: i32) -> &mut Self {
        self.arguments.push(MessageArgument::Integer(value));
        self
    }

    /// `GameMessage::appendRealArgument`.
    pub fn append_real_argument(&mut self, value: f32) -> &mut Self {
        self.arguments.push(MessageArgument::Real(value));
        self
    }

    /// `GameMessage::appendBooleanArgument`.
    pub fn append_boolean_argument(&mut self, value: bool) -> &mut Self {
        self.arguments.push(MessageArgument::Boolean(value));
        self
    }

    /// `GameMessage::appendObjectIDArgument`.
    pub fn append_object_id_argument(&mut self, value: ObjectId) -> &mut Self {
        self.arguments.push(MessageArgument::ObjectId(value));
        self
    }

    /// `GameMessage::appendLocationArgument`.
    pub fn append_location_argument(&mut self, value: [f32; 3]) -> &mut Self {
        self.arguments.push(MessageArgument::Location(value));
        self
    }

    /// Add this message to a CRC in its `CommandList` order.
    fn xfer(&self, crc: &mut XferCrc) {
        crc.xfer(&self.kind.to_le_bytes());
        crc.xfer(&self.player.to_le_bytes());
        crc.xfer(&(self.arguments.len() as u32).to_le_bytes());
        for argument in &self.arguments {
            argument.xfer(crc);
        }
    }
}

/// One command read from a replay, with the frame it executes on.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledCommand {
    pub frame: u32,
    pub message: GameMessage,
}

impl ScheduledCommand {
    pub fn new(frame: u32, message: GameMessage) -> Self {
        Self { frame, message }
    }
}

/// `CommandList`: the messages awaiting execution, oldest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandList {
    messages: VecDeque<GameMessage>,
}

impl CommandList {
    /// Append at the tail, as `GameMessageList::appendMessage` does.
    pub fn append(&mut self, message: GameMessage) {
        self.messages.push_back(message);
    }

    /// The original's method name, kept for callers that mirror it.
    pub fn append_message(&mut self, message: GameMessage) {
        self.append(message);
    }

    /// The messages in append order.
    pub fn iter(&self) -> impl Iterator<Item = &GameMessage> {
        self.messages.iter()
    }

    /// `CommandList::reset` / `destroyAllMessages`: drop every message.
    pub fn reset(&mut self) {
        self.messages.clear();
    }

    /// `GameMessageList::containsMessageOfType`.
    pub fn contains_message_of_type(&self, kind: i32) -> bool {
        self.messages.iter().any(|message| message.kind == kind)
    }

    /// A deterministic `XferCRC` digest of the messages, in list order.
    /// The original has no command-list digest; this lets a test or a
    /// replay trace compare two command streams exactly.
    pub fn signature(&self) -> u32 {
        let mut crc = XferCrc::new();
        for message in &self.messages {
            message.xfer(&mut crc);
        }
        crc.crc()
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}

/// `RecorderClass::cullBadCommands`: remove a message whose type is strictly
/// between the network markers and is not the logic CRC, so the local user
/// cannot inject commands during playback. `MSG_BEGIN_NETWORK_MESSAGES` and
/// `MSG_END_NETWORK_MESSAGES` themselves stay, as do messages outside the
/// range. The replay camera message is inside the range and is culled.
pub fn cull_bad_commands(list: &mut CommandList) {
    list.messages.retain(|message| {
        !(message.kind > MSG_BEGIN_NETWORK_MESSAGES
            && message.kind < MSG_END_NETWORK_MESSAGES
            && message.kind != MSG_LOGIC_CRC)
    });
}

/// `RecorderClass::updatePlayback`'s command advance: while the next record
/// is for `current_frame`, append it unless it is the network-start marker
/// or clear-game-data, then advance. A record for a later frame stays
/// queued; a record for an earlier frame is deliberately not replayed.
/// Returns the next queued frame, or `None` at the end of the input.
pub fn append_frame_commands(
    list: &mut CommandList,
    commands: &mut VecDeque<ScheduledCommand>,
    current_frame: u32,
) -> Option<u32> {
    while commands
        .front()
        .is_some_and(|command| command.frame == current_frame)
    {
        let command = commands.pop_front().expect("a queued command");
        if command.message.kind != MSG_BEGIN_NETWORK_MESSAGES
            && command.message.kind != MSG_CLEAR_GAME_DATA
        {
            list.append(command.message);
        }
    }
    commands.front().map(|command| command.frame)
}
