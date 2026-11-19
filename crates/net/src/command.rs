//! Net commands, retail `NetCommandMsg.cpp/.h`, the `NetCommandType` enum
//! and constants of `NetworkDefs.h`, and the command predicates of
//! `NetworkUtil.cpp`.
//!
//! Retail has one class per command type deriving from `NetCommandMsg`.
//! Here a [`NetCommandMsg`] carries the shared header (execution frame,
//! player, command ID, timestamp) and a [`NetCommandBody`] whose variant
//! fixes the `NetCommandType`. Retail shares a message between lists by
//! reference counting (`attach`/`detach`); this port shares it as an
//! [`Arc`] ([`SharedCommand`]).

use std::sync::Arc;

pub use iron_dunes_formats::replay::{ReplayArgument, ReplayCommand};

/// A message shared between command lists, as retail's ref-counted
/// `NetCommandMsg *`.
pub type SharedCommand = Arc<NetCommandMsg>;

/// `MAX_COMMANDS`: commands per frame.
pub const MAX_COMMANDS: usize = 256;
/// `MAX_PLAYER`: the highest player index (0-based).
pub const MAX_PLAYER: usize = 7;
/// `MAX_SLOTS` (`MAX_PLAYER + 1`).
pub const MAX_SLOTS: usize = MAX_PLAYER + 1;
/// `NUM_CONNECTIONS` (`MAX_PLAYER + 1` in `ConnectionNumbers`).
pub const NUM_CONNECTIONS: usize = MAX_PLAYER + 1;

/// `NetMessageFlag` values.
pub const MSG_ACK: u8 = 1;
pub const MSG_NEEDACK: u8 = 2;
pub const MSG_SEQUENCED: u8 = 4;
pub const MSG_SUPERCEDING: u8 = 8;

/// `GameMessageArgumentDataType` values (`Common/MessageStream.h`).
pub const ARGUMENTDATATYPE_INTEGER: u8 = 0;
pub const ARGUMENTDATATYPE_REAL: u8 = 1;
pub const ARGUMENTDATATYPE_BOOLEAN: u8 = 2;
pub const ARGUMENTDATATYPE_OBJECTID: u8 = 3;
pub const ARGUMENTDATATYPE_DRAWABLEID: u8 = 4;
pub const ARGUMENTDATATYPE_TEAMID: u8 = 5;
pub const ARGUMENTDATATYPE_LOCATION: u8 = 6;
pub const ARGUMENTDATATYPE_PIXEL: u8 = 7;
pub const ARGUMENTDATATYPE_PIXELREGION: u8 = 8;
pub const ARGUMENTDATATYPE_TIMESTAMP: u8 = 9;
pub const ARGUMENTDATATYPE_WIDECHAR: u8 = 10;
pub const ARGUMENTDATATYPE_UNKNOWN: u8 = 11;

/// The wire size of one argument of a `GameMessageArgumentDataType`
/// (`sizeof` of the union member as MSVC lays it out: `Bool` is one byte,
/// `WideChar` two). Unknown types take no bytes, as retail's readers and
/// writers skip them.
pub fn argument_data_size(data_type: u8) -> usize {
    match data_type {
        ARGUMENTDATATYPE_INTEGER
        | ARGUMENTDATATYPE_REAL
        | ARGUMENTDATATYPE_OBJECTID
        | ARGUMENTDATATYPE_DRAWABLEID
        | ARGUMENTDATATYPE_TEAMID
        | ARGUMENTDATATYPE_TIMESTAMP => 4,
        ARGUMENTDATATYPE_BOOLEAN => 1,
        ARGUMENTDATATYPE_LOCATION => 12,
        ARGUMENTDATATYPE_PIXEL => 8,
        ARGUMENTDATATYPE_PIXELREGION => 16,
        ARGUMENTDATATYPE_WIDECHAR => 2,
        _ => 0,
    }
}

/// `NetCommandType`, values exactly as `NetworkDefs.h` numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum NetCommandType {
    Unknown = -1,
    AckBoth = 0,
    AckStage1 = 1,
    AckStage2 = 2,
    FrameInfo = 3,
    GameCommand = 4,
    PlayerLeave = 5,
    RunAheadMetrics = 6,
    RunAhead = 7,
    DestroyPlayer = 8,
    KeepAlive = 9,
    DisconnectChat = 10,
    Chat = 11,
    ManglerQuery = 12,
    ManglerResponse = 13,
    Progress = 14,
    LoadComplete = 15,
    TimeoutStart = 16,
    Wrapper = 17,
    File = 18,
    FileAnnounce = 19,
    FileProgress = 20,
    FrameResendRequest = 21,
    DisconnectStart = 22,
    DisconnectKeepAlive = 23,
    DisconnectPlayer = 24,
    PacketRouterQuery = 25,
    PacketRouterAck = 26,
    DisconnectVote = 27,
    DisconnectFrame = 28,
    DisconnectScreenOff = 29,
    DisconnectEnd = 30,
    Max = 31,
}

impl NetCommandType {
    /// The enum value as retail stores it in an `Int`.
    pub fn value(self) -> i32 {
        self as i32
    }

    /// The type for a byte read from a packet's `'T'` field, or `None` for
    /// a value retail has no case for.
    pub fn from_u8(value: u8) -> Option<Self> {
        Self::from_i32(i32::from(value))
    }

    /// The type for an `Int` value.
    pub fn from_i32(value: i32) -> Option<Self> {
        use NetCommandType::*;
        Some(match value {
            -1 => Unknown,
            0 => AckBoth,
            1 => AckStage1,
            2 => AckStage2,
            3 => FrameInfo,
            4 => GameCommand,
            5 => PlayerLeave,
            6 => RunAheadMetrics,
            7 => RunAhead,
            8 => DestroyPlayer,
            9 => KeepAlive,
            10 => DisconnectChat,
            11 => Chat,
            12 => ManglerQuery,
            13 => ManglerResponse,
            14 => Progress,
            15 => LoadComplete,
            16 => TimeoutStart,
            17 => Wrapper,
            18 => File,
            19 => FileAnnounce,
            20 => FileProgress,
            21 => FrameResendRequest,
            22 => DisconnectStart,
            23 => DisconnectKeepAlive,
            24 => DisconnectPlayer,
            25 => PacketRouterQuery,
            26 => PacketRouterAck,
            27 => DisconnectVote,
            28 => DisconnectFrame,
            29 => DisconnectScreenOff,
            30 => DisconnectEnd,
            31 => Max,
            _ => return None,
        })
    }

    /// `GetAsciiNetCommandType`.
    pub fn ascii_name(self) -> &'static str {
        use NetCommandType::*;
        match self {
            FrameInfo => "NETCOMMANDTYPE_FRAMEINFO",
            GameCommand => "NETCOMMANDTYPE_GAMECOMMAND",
            PlayerLeave => "NETCOMMANDTYPE_PLAYERLEAVE",
            RunAheadMetrics => "NETCOMMANDTYPE_RUNAHEADMETRICS",
            RunAhead => "NETCOMMANDTYPE_RUNAHEAD",
            DestroyPlayer => "NETCOMMANDTYPE_DESTROYPLAYER",
            AckBoth => "NETCOMMANDTYPE_ACKBOTH",
            AckStage1 => "NETCOMMANDTYPE_ACKSTAGE1",
            AckStage2 => "NETCOMMANDTYPE_ACKSTAGE2",
            KeepAlive => "NETCOMMANDTYPE_KEEPALIVE",
            DisconnectChat => "NETCOMMANDTYPE_DISCONNECTCHAT",
            Chat => "NETCOMMANDTYPE_CHAT",
            ManglerQuery => "NETCOMMANDTYPE_MANGLERQUERY",
            ManglerResponse => "NETCOMMANDTYPE_MANGLERRESPONSE",
            DisconnectKeepAlive => "NETCOMMANDTYPE_DISCONNECTKEEPALIVE",
            DisconnectPlayer => "NETCOMMANDTYPE_DISCONNECTPLAYER",
            PacketRouterQuery => "NETCOMMANDTYPE_PACKETROUTERQUERY",
            PacketRouterAck => "NETCOMMANDTYPE_PACKETROUTERACK",
            DisconnectVote => "NETCOMMANDTYPE_DISCONNECTVOTE",
            Progress => "NETCOMMANDTYPE_PROGRESS",
            LoadComplete => "NETCOMMANDTYPE_LOADCOMPLETE",
            TimeoutStart => "NETCOMMANDTYPE_TIMEOUTSTART",
            Wrapper => "NETCOMMANDTYPE_WRAPPER",
            File => "NETCOMMANDTYPE_FILE",
            FileAnnounce => "NETCOMMANDTYPE_FILEANNOUNCE",
            FileProgress => "NETCOMMANDTYPE_FILEPROGRESS",
            DisconnectFrame => "NETCOMMANDTYPE_DISCONNECTFRAME",
            DisconnectScreenOff => "NETCOMMANDTYPE_DISCONNECTSCREENOFF",
            FrameResendRequest => "NETCOMMANDTYPE_FRAMERESENDREQUEST",
            _ => "UNKNOWN",
        }
    }

    /// `DoesCommandRequireACommandID`.
    pub fn requires_command_id(self) -> bool {
        use NetCommandType::*;
        matches!(
            self,
            GameCommand
                | FrameInfo
                | PlayerLeave
                | DestroyPlayer
                | RunAheadMetrics
                | RunAhead
                | Chat
                | DisconnectVote
                | LoadComplete
                | TimeoutStart
                | Wrapper
                | File
                | FileAnnounce
                | FileProgress
                | DisconnectPlayer
                | DisconnectFrame
                | DisconnectScreenOff
                | FrameResendRequest
        )
    }

    /// `CommandRequiresAck` (by type; retail asks the message).
    pub fn requires_ack(self) -> bool {
        // Retail's list is the same set as DoesCommandRequireACommandID.
        self.requires_command_id()
    }

    /// `IsCommandSynchronized`.
    pub fn is_synchronized(self) -> bool {
        use NetCommandType::*;
        matches!(
            self,
            GameCommand | FrameInfo | PlayerLeave | DestroyPlayer | RunAhead
        )
    }

    /// `CommandRequiresDirectSend` (by type).
    pub fn requires_direct_send(self) -> bool {
        use NetCommandType::*;
        matches!(
            self,
            DisconnectVote
                | DisconnectPlayer
                | LoadComplete
                | TimeoutStart
                | File
                | FileAnnounce
                | FileProgress
                | DisconnectFrame
                | DisconnectScreenOff
                | FrameResendRequest
        )
    }
}

/// `DoesCommandRequireACommandID`.
pub fn does_command_require_a_command_id(command_type: NetCommandType) -> bool {
    command_type.requires_command_id()
}

/// `CommandRequiresAck`.
pub fn command_requires_ack(msg: &NetCommandMsg) -> bool {
    msg.command_type().requires_ack()
}

/// `CommandRequiresDirectSend`.
pub fn command_requires_direct_send(msg: &NetCommandMsg) -> bool {
    msg.command_type().requires_direct_send()
}

/// `IsCommandSynchronized`.
pub fn is_command_synchronized(command_type: NetCommandType) -> bool {
    command_type.is_synchronized()
}

/// `GenerateNextCommandID`: retail keeps one process-wide
/// `static UnsignedShort commandID = 64000` and pre-increments it, so the
/// first ID handed out is 64001 and the counter wraps at 65535. The port
/// makes that state explicit; a peer should own exactly one generator and
/// pass it wherever retail calls the global.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandIdGenerator {
    command_id: u16,
}

impl Default for CommandIdGenerator {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandIdGenerator {
    /// The counter as retail initialises it.
    pub fn new() -> Self {
        Self { command_id: 64000 }
    }

    /// The last ID handed out.
    pub fn last_id(&self) -> u16 {
        self.command_id
    }

    /// `GenerateNextCommandID`.
    pub fn next_id(&mut self) -> u16 {
        self.command_id = self.command_id.wrapping_add(1);
        self.command_id
    }
}

/// `NetLocalStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum NetLocalStatus {
    Pregame = 0,
    Ingame = 1,
    Leaving = 2,
    Left = 3,
    Postgame = 4,
}

/// `PlayerLeaveCode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum PlayerLeaveCode {
    Client = 0,
    Local = 1,
    PacketRouter = 2,
    Unknown = 3,
}

/// The `GameMessage` a `NetGameCommandMsg` carries: its type and its
/// arguments in order, as `NetGameCommandMsg::addArgument` collects them.
///
/// `player_index` is not on the wire. Retail's
/// `NetGameCommandMsg::constructGameMessage` resolves it from the net
/// player ID through `ThePlayerList` (`"player%d"`); packet parsing here
/// leaves it at -1 and the game side fills it in.
#[derive(Debug, Clone, PartialEq)]
pub struct GameMessage {
    /// `GameMessage::Type`, a 32-bit enum.
    pub message_type: i32,
    pub player_index: i32,
    pub arguments: Vec<ReplayArgument>,
}

impl GameMessage {
    pub fn new(message_type: i32) -> Self {
        Self {
            message_type,
            player_index: -1,
            arguments: Vec::new(),
        }
    }

    /// The arguments retail actually carries. `GameMessage::m_argCount` is
    /// an `UnsignedByte` (`MessageStream.h`), so every consumer that loops
    /// over `getArgumentCount()` (`NetGameCommandMsg(GameMessage *)`, the
    /// `GameMessageParser`, the packet writers and size checks) sees only
    /// the first `len % 256` arguments.
    pub fn wire_arguments(&self) -> &[ReplayArgument] {
        &self.arguments[..self.arguments.len() % 256]
    }

    /// `GameMessageParser::GameMessageParser(GameMessage *)`: runs of
    /// consecutive arguments with the same data type, as `(type, count)`,
    /// over [`Self::wire_arguments`].
    pub fn argument_type_runs(&self) -> Vec<(u8, usize)> {
        let mut runs: Vec<(u8, usize)> = Vec::new();
        for argument in self.wire_arguments() {
            let data_type = argument.data_type();
            match runs.last_mut() {
                Some((last, count)) if *last == data_type => *count += 1,
                _ => runs.push((data_type, 1)),
            }
        }
        runs
    }

    /// The command a replay would record for this message on `frame`.
    pub fn to_replay_command(&self, frame: u32) -> ReplayCommand {
        ReplayCommand {
            frame,
            message_type: self.message_type,
            player_index: self.player_index,
            argument_types: self
                .argument_type_runs()
                .into_iter()
                .map(|(data_type, count)| (data_type, count as u8))
                .collect(),
            arguments: self.wire_arguments().to_vec(),
        }
    }
}

impl From<&ReplayCommand> for GameMessage {
    fn from(command: &ReplayCommand) -> Self {
        Self {
            message_type: command.message_type,
            player_index: command.player_index,
            arguments: command.arguments.clone(),
        }
    }
}

/// The `m_commandID` / `m_originalPlayerID` pair of the three ack classes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AckData {
    /// The ID of the command being acked.
    pub command_id: u16,
    /// The player who originally sent that command.
    pub original_player_id: u8,
}

/// `NetWrapperCommandMsg`: one chunk of a command too big for a packet.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WrapperData {
    pub wrapped_command_id: u16,
    pub chunk_number: u32,
    pub num_chunks: u32,
    pub total_data_length: u32,
    pub data_offset: u32,
    /// `m_data`; `m_dataLength` is its length.
    pub data: Vec<u8>,
}

/// The type-specific part of each `NetCommandMsg` subclass.
#[derive(Debug, Clone, PartialEq)]
pub enum NetCommandBody {
    /// `NetGameCommandMsg`.
    GameCommand(GameMessage),
    /// `NetAckBothCommandMsg`.
    AckBoth(AckData),
    /// `NetAckStage1CommandMsg`.
    AckStage1(AckData),
    /// `NetAckStage2CommandMsg`.
    AckStage2(AckData),
    /// `NetFrameCommandMsg`.
    FrameInfo { command_count: u16 },
    /// `NetPlayerLeaveCommandMsg`.
    PlayerLeave { leaving_player_id: u8 },
    /// `NetRunAheadMetricsCommandMsg`.
    RunAheadMetrics {
        average_latency: f32,
        average_fps: i32,
    },
    /// `NetRunAheadCommandMsg`.
    RunAhead { run_ahead: u16, frame_rate: u8 },
    /// `NetDestroyPlayerCommandMsg`.
    DestroyPlayer { player_index: u32 },
    /// `NetKeepAliveCommandMsg`.
    KeepAlive,
    /// `NetDisconnectChatCommandMsg`: UTF-16 text.
    DisconnectChat { text: Vec<u16> },
    /// `NetChatCommandMsg`: UTF-16 text and the recipients' mask.
    Chat { text: Vec<u16>, player_mask: i32 },
    /// Declared but never packetized by retail.
    ManglerQuery,
    /// Declared but never packetized by retail.
    ManglerResponse,
    /// `NetProgressCommandMsg`.
    Progress { percentage: u8 },
    /// A plain `NetCommandMsg` of type `NETCOMMANDTYPE_LOADCOMPLETE`.
    LoadComplete,
    /// A plain `NetCommandMsg` of type `NETCOMMANDTYPE_TIMEOUTSTART`.
    TimeoutStart,
    /// `NetWrapperCommandMsg`.
    Wrapper(WrapperData),
    /// `NetFileCommandMsg`: portable filename (no NUL) and file bytes.
    File {
        portable_filename: Vec<u8>,
        data: Vec<u8>,
    },
    /// `NetFileAnnounceCommandMsg`.
    FileAnnounce {
        portable_filename: Vec<u8>,
        file_id: u16,
        player_mask: u8,
    },
    /// `NetFileProgressCommandMsg`.
    FileProgress { file_id: u16, progress: i32 },
    /// `NetFrameResendRequestCommandMsg`.
    FrameResendRequest { frame_to_resend: u32 },
    /// Declared but never packetized by retail.
    DisconnectStart,
    /// `NetDisconnectKeepAliveCommandMsg`.
    DisconnectKeepAlive,
    /// `NetDisconnectPlayerCommandMsg`.
    DisconnectPlayer {
        disconnect_slot: u8,
        disconnect_frame: u32,
    },
    /// `NetPacketRouterQueryCommandMsg`.
    PacketRouterQuery,
    /// `NetPacketRouterAckCommandMsg`.
    PacketRouterAck,
    /// `NetDisconnectVoteCommandMsg`.
    DisconnectVote { slot: u8, vote_frame: u32 },
    /// `NetDisconnectFrameCommandMsg`.
    DisconnectFrame { disconnect_frame: u32 },
    /// `NetDisconnectScreenOffCommandMsg`.
    DisconnectScreenOff { new_frame: u32 },
    /// Declared but never packetized by retail.
    DisconnectEnd,
}

impl NetCommandBody {
    /// The `NetCommandType` each subclass constructor assigns.
    pub fn command_type(&self) -> NetCommandType {
        use NetCommandBody as B;
        use NetCommandType as T;
        match self {
            B::GameCommand(_) => T::GameCommand,
            B::AckBoth(_) => T::AckBoth,
            B::AckStage1(_) => T::AckStage1,
            B::AckStage2(_) => T::AckStage2,
            B::FrameInfo { .. } => T::FrameInfo,
            B::PlayerLeave { .. } => T::PlayerLeave,
            B::RunAheadMetrics { .. } => T::RunAheadMetrics,
            B::RunAhead { .. } => T::RunAhead,
            B::DestroyPlayer { .. } => T::DestroyPlayer,
            B::KeepAlive => T::KeepAlive,
            B::DisconnectChat { .. } => T::DisconnectChat,
            B::Chat { .. } => T::Chat,
            B::ManglerQuery => T::ManglerQuery,
            B::ManglerResponse => T::ManglerResponse,
            B::Progress { .. } => T::Progress,
            B::LoadComplete => T::LoadComplete,
            B::TimeoutStart => T::TimeoutStart,
            B::Wrapper(_) => T::Wrapper,
            B::File { .. } => T::File,
            B::FileAnnounce { .. } => T::FileAnnounce,
            B::FileProgress { .. } => T::FileProgress,
            B::FrameResendRequest { .. } => T::FrameResendRequest,
            B::DisconnectStart => T::DisconnectStart,
            B::DisconnectKeepAlive => T::DisconnectKeepAlive,
            B::DisconnectPlayer { .. } => T::DisconnectPlayer,
            B::PacketRouterQuery => T::PacketRouterQuery,
            B::PacketRouterAck => T::PacketRouterAck,
            B::DisconnectVote { .. } => T::DisconnectVote,
            B::DisconnectFrame { .. } => T::DisconnectFrame,
            B::DisconnectScreenOff { .. } => T::DisconnectScreenOff,
            B::DisconnectEnd => T::DisconnectEnd,
        }
    }

    /// `NetRunAheadCommandMsg::NetRunAheadCommandMsg`'s defaults:
    /// `min(max(20, MIN_RUNAHEAD), MAX_FRAMES_AHEAD/2)` frames at 30 fps.
    pub fn default_run_ahead() -> Self {
        let run_ahead = 20.clamp(
            crate::frame_data::MIN_RUNAHEAD,
            crate::frame_data::MAX_FRAMES_AHEAD / 2,
        );
        NetCommandBody::RunAhead {
            run_ahead: run_ahead as u16,
            frame_rate: 30,
        }
    }

    /// The ack payload of an ack body.
    pub fn ack(&self) -> Option<AckData> {
        match self {
            NetCommandBody::AckBoth(ack)
            | NetCommandBody::AckStage1(ack)
            | NetCommandBody::AckStage2(ack) => Some(*ack),
            _ => None,
        }
    }
}

/// `NetCommandMsg`: the header every command shares, plus its body.
#[derive(Debug, Clone, PartialEq)]
pub struct NetCommandMsg {
    /// `m_timestamp`.
    pub timestamp: u32,
    /// `m_executionFrame`.
    pub execution_frame: u32,
    /// `m_playerID` (an `UnsignedInt` in retail, a byte on the wire).
    pub player_id: u32,
    /// `m_id`: the command ID, meaningful for types that
    /// [`NetCommandType::requires_command_id`].
    pub id: u16,
    pub body: NetCommandBody,
}

impl NetCommandMsg {
    /// A message with retail's constructor defaults (all header fields 0).
    pub fn new(body: NetCommandBody) -> Self {
        Self {
            timestamp: 0,
            execution_frame: 0,
            player_id: 0,
            id: 0,
            body,
        }
    }

    /// `NetGameCommandMsg::NetGameCommandMsg(GameMessage *)`: copies only
    /// the arguments retail's byte-wide count reaches
    /// ([`GameMessage::wire_arguments`]).
    pub fn game_command(mut message: GameMessage) -> Self {
        message.arguments.truncate(message.arguments.len() % 256);
        Self::new(NetCommandBody::GameCommand(message))
    }

    /// `NetAck*CommandMsg(NetCommandMsg *msg)`: acks `msg`, taking its ID
    /// and player as the acked command and original player.
    pub fn ack_for(command_type: NetCommandType, msg: &NetCommandMsg) -> Option<Self> {
        let ack = AckData {
            command_id: msg.id,
            original_player_id: msg.player_id as u8,
        };
        let body = match command_type {
            NetCommandType::AckBoth => NetCommandBody::AckBoth(ack),
            NetCommandType::AckStage1 => NetCommandBody::AckStage1(ack),
            NetCommandType::AckStage2 => NetCommandBody::AckStage2(ack),
            _ => return None,
        };
        Some(Self::new(body))
    }

    /// `getNetCommandType`.
    pub fn command_type(&self) -> NetCommandType {
        self.body.command_type()
    }

    /// `getSortNumber`: the acked command ID for acks, else `m_id`.
    pub fn sort_number(&self) -> i32 {
        match self.body.ack() {
            Some(ack) => i32::from(ack.command_id),
            None => i32::from(self.id),
        }
    }

    /// Wraps the message for sharing between lists.
    pub fn shared(self) -> SharedCommand {
        Arc::new(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enum_values_match_network_defs() {
        assert_eq!(NetCommandType::AckBoth.value(), 0);
        assert_eq!(NetCommandType::GameCommand.value(), 4);
        assert_eq!(NetCommandType::Wrapper.value(), 17);
        assert_eq!(NetCommandType::FrameResendRequest.value(), 21);
        assert_eq!(NetCommandType::DisconnectEnd.value(), 30);
        assert_eq!(NetCommandType::Max.value(), 31);
        for value in -1..=31 {
            assert_eq!(NetCommandType::from_i32(value).unwrap().value(), value);
        }
        assert_eq!(NetCommandType::from_u8(32), None);
    }

    #[test]
    fn command_ids_start_after_64000_and_wrap() {
        let mut ids = CommandIdGenerator::new();
        assert_eq!(ids.next_id(), 64001);
        let mut ids = CommandIdGenerator { command_id: 65535 };
        assert_eq!(ids.next_id(), 0);
    }

    #[test]
    fn argument_runs_group_consecutive_types() {
        let mut message = GameMessage::new(1);
        message.arguments = vec![
            ReplayArgument::Integer(1),
            ReplayArgument::Integer(2),
            ReplayArgument::Boolean(true),
            ReplayArgument::Integer(3),
        ];
        assert_eq!(
            message.argument_type_runs(),
            vec![
                (ARGUMENTDATATYPE_INTEGER, 2),
                (ARGUMENTDATATYPE_BOOLEAN, 1),
                (ARGUMENTDATATYPE_INTEGER, 1)
            ]
        );
    }

    #[test]
    fn sort_number_uses_acked_id_for_acks() {
        let mut msg = NetCommandMsg::new(NetCommandBody::AckStage1(AckData {
            command_id: 9,
            original_player_id: 1,
        }));
        msg.id = 3;
        assert_eq!(msg.sort_number(), 9);
        let mut frame = NetCommandMsg::new(NetCommandBody::FrameInfo { command_count: 0 });
        frame.id = 3;
        assert_eq!(frame.sort_number(), 3);
    }

    #[test]
    fn default_run_ahead_matches_constructor() {
        assert_eq!(
            NetCommandBody::default_run_ahead(),
            NetCommandBody::RunAhead {
                run_ahead: 20,
                frame_rate: 30
            }
        );
    }
}
