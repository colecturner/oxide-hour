// Based on EA's GameNetwork/LANAPI.h (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `LANMessage` wire struct (`LANAPI.h:293-420`).
//!
//! Retail declares the struct under `#pragma pack(push, 1)` and always sends
//! `sizeof(LANMessage)` bytes, whatever the message type
//! (`LANAPI::sendMessage`). The payload is a C union, so every handler reads
//! whichever member it wants from the same bytes. [`LanMessage`] therefore
//! keeps the union as raw bytes and offers one typed view per member; reading
//! a view of a message sent as another type is as legal here as in retail.
//!
//! Layout (little-endian, `WideChar` is the 2-byte Windows `wchar_t`, `Bool`
//! is a 1-byte `bool`, the enums are 4-byte `int`s):
//!
//! | offset | size | field |
//! |-------:|-----:|-------|
//! | 0 | 4 | `LANMessageType` |
//! | 4 | 26 | `name[g_lanPlayerNameLength+1]` |
//! | 30 | 2 | `userName[g_lanLoginNameLength+1]` |
//! | 32 | 2 | `hostName[g_lanHostNameLength+1]` |
//! | 34 | 437 | the union (its largest member is `GameInfo`) |
//!
//! Deviation: retail builds each message in an uninitialised stack variable,
//! so the bytes a message type does not set are whatever was on the stack.
//! [`LanMessage::new`] zero-fills them. No retail handler reads those bytes
//! for a meaningful decision, but captures of retail traffic will differ there.

/// `MAX_PACKET_SIZE` from `NetworkDefs.h:57`.
pub const MAX_PACKET_SIZE: usize = 476;
/// `g_lanPlayerNameLength` (`LANAPI.h:41`), "reduced length because of game
/// option length".
pub const LAN_PLAYER_NAME_LENGTH: usize = 12;
/// `g_lanLoginNameLength` (`LANAPI.h:44`).
pub const LAN_LOGIN_NAME_LENGTH: usize = 1;
/// `g_lanHostNameLength` (`LANAPI.h:45`).
pub const LAN_HOST_NAME_LENGTH: usize = 1;
/// `g_lanGameNameLength` (`LANAPI.h:47`).
pub const LAN_GAME_NAME_LENGTH: usize = 16;
/// `g_lanGameNameReservedLength` (`LANAPI.h:48`).
pub const LAN_GAME_NAME_RESERVED_LENGTH: usize = 16;
/// `g_lanMaxChatLength` (`LANAPI.h:49`).
pub const LAN_MAX_CHAT_LENGTH: usize = 100;
/// `m_lanMaxOptionsLength` (`LANAPI.h:50-51`):
/// `MAX_PACKET_SIZE - (8 + (16+1)*2 + 4 + (12+1)*2 + (1+1) + (1+1))` = 400.
pub const LAN_MAX_OPTIONS_LENGTH: usize = MAX_PACKET_SIZE
    - (8 + (LAN_GAME_NAME_LENGTH + 1) * 2
        + 4
        + (LAN_PLAYER_NAME_LENGTH + 1) * 2
        + (LAN_LOGIN_NAME_LENGTH + 1)
        + (LAN_HOST_NAME_LENGTH + 1));
/// `g_maxSerialLength` (`LANAPI.h:52`), including the trailing NUL.
pub const MAX_SERIAL_LENGTH: usize = 23;

/// Offset of the union within the struct.
pub const LAN_MESSAGE_HEADER_SIZE: usize =
    4 + (LAN_PLAYER_NAME_LENGTH + 1) * 2 + (LAN_LOGIN_NAME_LENGTH + 1) + (LAN_HOST_NAME_LENGTH + 1);
/// Size of the union: its largest member, `GameInfo`
/// (`gameName` + `inProgress` + `options` + `isDirectConnect`).
pub const LAN_MESSAGE_BODY_SIZE: usize =
    (LAN_GAME_NAME_LENGTH + 1) * 2 + 1 + (LAN_MAX_OPTIONS_LENGTH + 1) + 1;
/// `sizeof(LANMessage)`, the length of every LAN lobby datagram (471).
pub const LAN_MESSAGE_SIZE: usize = LAN_MESSAGE_HEADER_SIZE + LAN_MESSAGE_BODY_SIZE;
// `Transport::queueSend` rejects payloads over `MAX_PACKET_SIZE`.
const _: () = assert!(LAN_MESSAGE_SIZE <= MAX_PACKET_SIZE);

const GAME_NAME_CHARS: usize = LAN_GAME_NAME_LENGTH + 1;
const GAME_NAME_BYTES: usize = GAME_NAME_CHARS * 2;
const PLAYER_NAME_CHARS: usize = LAN_PLAYER_NAME_LENGTH + 1;
const OPTIONS_BYTES: usize = LAN_MAX_OPTIONS_LENGTH + 1;
const CHAT_CHARS: usize = LAN_MAX_CHAT_LENGTH + 1;

/// The anonymous `LANMessageType` enum (`LANAPI.h:296-324`), in declaration
/// order. The values are on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum LanMessageType {
    RequestLocations = 0,
    GameAnnounce = 1,
    LobbyAnnounce = 2,
    RequestJoin = 3,
    JoinAccept = 4,
    JoinDeny = 5,
    RequestGameLeave = 6,
    RequestLobbyLeave = 7,
    SetAccept = 8,
    MapAvailability = 9,
    Chat = 10,
    GameStart = 11,
    GameStartTimer = 12,
    GameOptions = 13,
    Inactive = 14,
    RequestGameInfo = 15,
}

impl LanMessageType {
    /// `MSG_MAX`.
    pub const MAX: u32 = 16;

    pub fn from_u32(value: u32) -> Option<Self> {
        use LanMessageType::*;
        Some(match value {
            0 => RequestLocations,
            1 => GameAnnounce,
            2 => LobbyAnnounce,
            3 => RequestJoin,
            4 => JoinAccept,
            5 => JoinDeny,
            6 => RequestGameLeave,
            7 => RequestLobbyLeave,
            8 => SetAccept,
            9 => MapAvailability,
            10 => Chat,
            11 => GameStart,
            12 => GameStartTimer,
            13 => GameOptions,
            14 => Inactive,
            15 => RequestGameInfo,
            _ => return None,
        })
    }
}

/// `LANAPIInterface::ReturnType` (`LANAPI.h:100-114`). Sent as a 4-byte
/// `int` in `GameNotJoined.reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ReturnType {
    Ok = 0,
    Timeout = 1,
    GameFull = 2,
    DuplicateName = 3,
    CrcMismatch = 4,
    SerialDupe = 5,
    GameStarted = 6,
    GameExists = 7,
    GameGone = 8,
    Busy = 9,
    Unknown = 10,
}

impl ReturnType {
    /// `RET_MAX`.
    pub const MAX: u32 = 11;

    /// Values outside the enum map to [`ReturnType::Unknown`], which is what
    /// `getErrorStringFromReturnType`'s `default` shows for them.
    pub fn from_u32(value: u32) -> Self {
        use ReturnType::*;
        match value {
            0 => Ok,
            1 => Timeout,
            2 => GameFull,
            3 => DuplicateName,
            4 => CrcMismatch,
            5 => SerialDupe,
            6 => GameStarted,
            7 => GameExists,
            8 => GameGone,
            9 => Busy,
            _ => Unknown,
        }
    }
}

/// `LANAPIInterface::ChatType` (`LANAPI.h:73-79`). Sent as a 4-byte `int`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ChatType {
    Normal = 0,
    Emote = 1,
    System = 2,
}

impl ChatType {
    /// `LANCHAT_MAX`.
    pub const MAX: u32 = 3;

    /// `OnChat` treats any value other than system and emote as normal chat
    /// (its `default:` label).
    pub fn from_u32(value: u32) -> Self {
        match value {
            1 => ChatType::Emote,
            2 => ChatType::System,
            _ => ChatType::Normal,
        }
    }
}

/// C `wcsncpy(dst, src, n)`: copies up to `n` units of `src` up to its first
/// NUL and pads the rest of the first `n` units with zeros. Like the C
/// function it does not terminate a source of `n` or more units.
pub fn wcsncpy(dst: &mut [u16], src: &[u16], n: usize) {
    let n = n.min(dst.len());
    let len = c_len(src).min(n);
    dst[..len].copy_from_slice(&src[..len]);
    dst[len..n].fill(0);
}

/// C `strncpy(dst, src, n)`, the byte version of [`wcsncpy`].
pub fn strncpy(dst: &mut [u8], src: &[u8], n: usize) {
    let n = n.min(dst.len());
    let len = c_len(src).min(n);
    dst[..len].copy_from_slice(&src[..len]);
    dst[len..n].fill(0);
}

/// The units of a NUL-terminated array up to its NUL.
///
/// Deviation: an array without a NUL ends at its last element here, where
/// retail's `UnicodeString(msg->name)` would read on into the next field.
pub fn c_str<T: Copy + Default + PartialEq>(units: &[T]) -> &[T] {
    &units[..c_len(units)]
}

fn c_len<T: Copy + Default + PartialEq>(units: &[T]) -> usize {
    let zero = T::default();
    units
        .iter()
        .position(|unit| *unit == zero)
        .unwrap_or(units.len())
}

fn get_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("4 bytes"))
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn get_wide<const N: usize>(bytes: &[u8], offset: usize) -> [u16; N] {
    std::array::from_fn(|index| {
        let at = offset + index * 2;
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    })
}

fn put_wide(bytes: &mut [u8], offset: usize, units: &[u16]) {
    for (index, unit) in units.iter().enumerate() {
        let at = offset + index * 2;
        bytes[at..at + 2].copy_from_slice(&unit.to_le_bytes());
    }
}

fn get_bytes<const N: usize>(bytes: &[u8], offset: usize) -> [u8; N] {
    bytes[offset..offset + N].try_into().expect("N bytes")
}

/// `StartTimer`, sent with `MSG_GAME_START_TIMER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartTimer {
    pub seconds: i32,
}

/// `GameToLeave`, sent with `MSG_REQUEST_GAME_LEAVE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameToLeave {
    pub game_name: [u16; GAME_NAME_CHARS],
}

/// `GameInfo`, sent with `MSG_GAME_ANNOUNCE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfoBody {
    pub game_name: [u16; GAME_NAME_CHARS],
    pub in_progress: bool,
    pub options: [u8; OPTIONS_BYTES],
    pub is_direct_connect: bool,
}

/// `PlayerInfo`, sent with `MSG_REQUEST_GAME_INFO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerInfo {
    pub ip: u32,
    pub player_name: [u16; PLAYER_NAME_CHARS],
}

/// `GameToJoin`, sent with `MSG_REQUEST_JOIN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameToJoin {
    pub game_ip: u32,
    pub exe_crc: u32,
    pub ini_crc: u32,
    pub serial: [u8; MAX_SERIAL_LENGTH],
}

/// `GameJoined`, sent with `MSG_JOIN_ACCEPT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameJoined {
    pub game_name: [u16; GAME_NAME_CHARS],
    pub game_ip: u32,
    pub player_ip: u32,
    pub slot_position: i32,
}

/// `GameNotJoined`, sent with `MSG_JOIN_DENY`. `reason` is the raw
/// `ReturnType` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameNotJoined {
    pub game_name: [u16; GAME_NAME_CHARS],
    pub game_ip: u32,
    pub player_ip: u32,
    pub reason: u32,
}

/// `Accept`, sent with `MSG_SET_ACCEPT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Accept {
    pub game_name: [u16; GAME_NAME_CHARS],
    pub is_accepted: bool,
}

/// `MapStatus`, sent with `MSG_MAP_AVAILABILITY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapStatus {
    pub game_name: [u16; GAME_NAME_CHARS],
    pub map_crc: u32,
    pub has_map: bool,
}

/// `Chat`, sent with `MSG_CHAT`. `chat_type` is the raw `ChatType` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chat {
    pub game_name: [u16; GAME_NAME_CHARS],
    pub chat_type: u32,
    pub message: [u16; CHAT_CHARS],
}

/// `GameOptions`, sent with `MSG_GAME_OPTIONS`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameOptions {
    pub options: [u8; OPTIONS_BYTES],
}

/// `struct LANMessage`. `message_type` stays a raw `u32` because retail's
/// `update` dispatches on it and logs unknown values instead of rejecting
/// the datagram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanMessage {
    pub message_type: u32,
    pub name: [u16; PLAYER_NAME_CHARS],
    pub user_name: [u8; LAN_LOGIN_NAME_LENGTH + 1],
    pub host_name: [u8; LAN_HOST_NAME_LENGTH + 1],
    /// The union, `LAN_MESSAGE_BODY_SIZE` bytes.
    pub body: [u8; LAN_MESSAGE_BODY_SIZE],
}

impl LanMessage {
    /// A zero-filled message of `message_type`.
    pub fn new(message_type: LanMessageType) -> Self {
        Self {
            message_type: message_type as u32,
            name: [0; PLAYER_NAME_CHARS],
            user_name: [0; LAN_LOGIN_NAME_LENGTH + 1],
            host_name: [0; LAN_HOST_NAME_LENGTH + 1],
            body: [0; LAN_MESSAGE_BODY_SIZE],
        }
    }

    pub fn kind(&self) -> Option<LanMessageType> {
        LanMessageType::from_u32(self.message_type)
    }

    /// The `sizeof(LANMessage)` bytes `sendMessage` hands to the transport.
    pub fn to_bytes(&self) -> [u8; LAN_MESSAGE_SIZE] {
        let mut out = [0u8; LAN_MESSAGE_SIZE];
        put_u32(&mut out, 0, self.message_type);
        put_wide(&mut out, 4, &self.name);
        out[30..32].copy_from_slice(&self.user_name);
        out[32..34].copy_from_slice(&self.host_name);
        out[LAN_MESSAGE_HEADER_SIZE..].copy_from_slice(&self.body);
        out
    }

    /// Reinterprets a received datagram the way `LANAPI::update` casts
    /// `m_inBuffer[i].data` to `LANMessage *`.
    ///
    /// Deviation: retail reads past a short datagram into stale buffer
    /// contents; here the missing bytes read as zero. Bytes beyond
    /// `sizeof(LANMessage)` are ignored, as in retail.
    pub fn from_bytes(data: &[u8]) -> Self {
        let mut raw = [0u8; LAN_MESSAGE_SIZE];
        let len = data.len().min(LAN_MESSAGE_SIZE);
        raw[..len].copy_from_slice(&data[..len]);
        Self {
            message_type: get_u32(&raw, 0),
            name: get_wide(&raw, 4),
            user_name: get_bytes(&raw, 30),
            host_name: get_bytes(&raw, 32),
            body: get_bytes(&raw, LAN_MESSAGE_HEADER_SIZE),
        }
    }

    /// The sender's name up to its NUL (`UnicodeString(msg->name)`).
    pub fn name_str(&self) -> &[u16] {
        c_str(&self.name)
    }

    pub fn start_timer(&self) -> StartTimer {
        StartTimer {
            seconds: get_u32(&self.body, 0) as i32,
        }
    }

    pub fn set_start_timer(&mut self, view: &StartTimer) {
        put_u32(&mut self.body, 0, view.seconds as u32);
    }

    pub fn game_to_leave(&self) -> GameToLeave {
        GameToLeave {
            game_name: get_wide(&self.body, 0),
        }
    }

    pub fn set_game_to_leave(&mut self, view: &GameToLeave) {
        put_wide(&mut self.body, 0, &view.game_name);
    }

    pub fn game_info(&self) -> GameInfoBody {
        GameInfoBody {
            game_name: get_wide(&self.body, 0),
            in_progress: self.body[GAME_NAME_BYTES] != 0,
            options: get_bytes(&self.body, GAME_NAME_BYTES + 1),
            is_direct_connect: self.body[GAME_NAME_BYTES + 1 + OPTIONS_BYTES] != 0,
        }
    }

    pub fn set_game_info(&mut self, view: &GameInfoBody) {
        put_wide(&mut self.body, 0, &view.game_name);
        self.body[GAME_NAME_BYTES] = u8::from(view.in_progress);
        self.body[GAME_NAME_BYTES + 1..GAME_NAME_BYTES + 1 + OPTIONS_BYTES]
            .copy_from_slice(&view.options);
        self.body[GAME_NAME_BYTES + 1 + OPTIONS_BYTES] = u8::from(view.is_direct_connect);
    }

    pub fn player_info(&self) -> PlayerInfo {
        PlayerInfo {
            ip: get_u32(&self.body, 0),
            player_name: get_wide(&self.body, 4),
        }
    }

    pub fn set_player_info(&mut self, view: &PlayerInfo) {
        put_u32(&mut self.body, 0, view.ip);
        put_wide(&mut self.body, 4, &view.player_name);
    }

    pub fn game_to_join(&self) -> GameToJoin {
        GameToJoin {
            game_ip: get_u32(&self.body, 0),
            exe_crc: get_u32(&self.body, 4),
            ini_crc: get_u32(&self.body, 8),
            serial: get_bytes(&self.body, 12),
        }
    }

    pub fn set_game_to_join(&mut self, view: &GameToJoin) {
        put_u32(&mut self.body, 0, view.game_ip);
        put_u32(&mut self.body, 4, view.exe_crc);
        put_u32(&mut self.body, 8, view.ini_crc);
        self.body[12..12 + MAX_SERIAL_LENGTH].copy_from_slice(&view.serial);
    }

    pub fn game_joined(&self) -> GameJoined {
        GameJoined {
            game_name: get_wide(&self.body, 0),
            game_ip: get_u32(&self.body, GAME_NAME_BYTES),
            player_ip: get_u32(&self.body, GAME_NAME_BYTES + 4),
            slot_position: get_u32(&self.body, GAME_NAME_BYTES + 8) as i32,
        }
    }

    pub fn set_game_joined(&mut self, view: &GameJoined) {
        put_wide(&mut self.body, 0, &view.game_name);
        put_u32(&mut self.body, GAME_NAME_BYTES, view.game_ip);
        put_u32(&mut self.body, GAME_NAME_BYTES + 4, view.player_ip);
        put_u32(
            &mut self.body,
            GAME_NAME_BYTES + 8,
            view.slot_position as u32,
        );
    }

    pub fn game_not_joined(&self) -> GameNotJoined {
        GameNotJoined {
            game_name: get_wide(&self.body, 0),
            game_ip: get_u32(&self.body, GAME_NAME_BYTES),
            player_ip: get_u32(&self.body, GAME_NAME_BYTES + 4),
            reason: get_u32(&self.body, GAME_NAME_BYTES + 8),
        }
    }

    pub fn set_game_not_joined(&mut self, view: &GameNotJoined) {
        put_wide(&mut self.body, 0, &view.game_name);
        put_u32(&mut self.body, GAME_NAME_BYTES, view.game_ip);
        put_u32(&mut self.body, GAME_NAME_BYTES + 4, view.player_ip);
        put_u32(&mut self.body, GAME_NAME_BYTES + 8, view.reason);
    }

    pub fn accept(&self) -> Accept {
        Accept {
            game_name: get_wide(&self.body, 0),
            is_accepted: self.body[GAME_NAME_BYTES] != 0,
        }
    }

    pub fn set_accept(&mut self, view: &Accept) {
        put_wide(&mut self.body, 0, &view.game_name);
        self.body[GAME_NAME_BYTES] = u8::from(view.is_accepted);
    }

    pub fn map_status(&self) -> MapStatus {
        MapStatus {
            game_name: get_wide(&self.body, 0),
            map_crc: get_u32(&self.body, GAME_NAME_BYTES),
            has_map: self.body[GAME_NAME_BYTES + 4] != 0,
        }
    }

    pub fn set_map_status(&mut self, view: &MapStatus) {
        put_wide(&mut self.body, 0, &view.game_name);
        put_u32(&mut self.body, GAME_NAME_BYTES, view.map_crc);
        self.body[GAME_NAME_BYTES + 4] = u8::from(view.has_map);
    }

    pub fn chat(&self) -> Chat {
        Chat {
            game_name: get_wide(&self.body, 0),
            chat_type: get_u32(&self.body, GAME_NAME_BYTES),
            message: get_wide(&self.body, GAME_NAME_BYTES + 4),
        }
    }

    pub fn set_chat(&mut self, view: &Chat) {
        put_wide(&mut self.body, 0, &view.game_name);
        put_u32(&mut self.body, GAME_NAME_BYTES, view.chat_type);
        put_wide(&mut self.body, GAME_NAME_BYTES + 4, &view.message);
    }

    pub fn game_options(&self) -> GameOptions {
        GameOptions {
            options: get_bytes(&self.body, 0),
        }
    }

    pub fn set_game_options(&mut self, view: &GameOptions) {
        self.body[..OPTIONS_BYTES].copy_from_slice(&view.options);
    }
}

impl GameInfoBody {
    pub fn zeroed() -> Self {
        Self {
            game_name: [0; GAME_NAME_CHARS],
            in_progress: false,
            options: [0; OPTIONS_BYTES],
            is_direct_connect: false,
        }
    }
}

impl GameOptions {
    pub fn zeroed() -> Self {
        Self {
            options: [0; OPTIONS_BYTES],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn sizes_match_the_packed_header() {
        // Derived by hand from LANAPI.h under pack(1); no retail capture.
        assert_eq!(LAN_MAX_OPTIONS_LENGTH, 400);
        assert_eq!(LAN_MESSAGE_HEADER_SIZE, 34);
        assert_eq!(LAN_MESSAGE_BODY_SIZE, 34 + 1 + 401 + 1);
        assert_eq!(LAN_MESSAGE_SIZE, 471);
    }

    #[test]
    fn message_type_values() {
        assert_eq!(LanMessageType::RequestLocations as u32, 0);
        assert_eq!(LanMessageType::JoinDeny as u32, 5);
        assert_eq!(LanMessageType::Chat as u32, 10);
        assert_eq!(LanMessageType::Inactive as u32, 14);
        assert_eq!(LanMessageType::RequestGameInfo as u32, 15);
        assert_eq!(LanMessageType::from_u32(16), None);
        for value in 0..LanMessageType::MAX {
            assert_eq!(LanMessageType::from_u32(value).unwrap() as u32, value);
        }
    }

    #[test]
    fn golden_join_accept() {
        // Hand-derived from the packed layout: type 4 at 0, "Bob" at 4,
        // userName "u" at 30, hostName "h" at 32, then GameJoined at 34:
        // gameName (34 bytes), gameIP, playerIP, slotPosition.
        let mut msg = LanMessage::new(LanMessageType::JoinAccept);
        wcsncpy(&mut msg.name, &wide("Bob"), LAN_PLAYER_NAME_LENGTH);
        strncpy(&mut msg.user_name, b"u", LAN_LOGIN_NAME_LENGTH);
        strncpy(&mut msg.host_name, b"h", LAN_HOST_NAME_LENGTH);
        let mut game_name = [0u16; 17];
        wcsncpy(&mut game_name, &wide("G1"), LAN_GAME_NAME_LENGTH);
        msg.set_game_joined(&GameJoined {
            game_name,
            game_ip: 0xC0A8_0001,
            player_ip: 0xC0A8_0002,
            slot_position: 3,
        });
        let bytes = msg.to_bytes();
        let mut expected = vec![0u8; LAN_MESSAGE_SIZE];
        expected[0] = 4;
        expected[4..10].copy_from_slice(&[b'B', 0, b'o', 0, b'b', 0]);
        expected[30] = b'u';
        expected[32] = b'h';
        expected[34..38].copy_from_slice(&[b'G', 0, b'1', 0]);
        expected[68..72].copy_from_slice(&[0x01, 0x00, 0xA8, 0xC0]);
        expected[72..76].copy_from_slice(&[0x02, 0x00, 0xA8, 0xC0]);
        expected[76..80].copy_from_slice(&[3, 0, 0, 0]);
        assert_eq!(bytes.to_vec(), expected);
        assert_eq!(LanMessage::from_bytes(&bytes), msg);
        // The JOIN_DENY view shares gameIP/playerIP with GameJoined.
        assert_eq!(msg.game_not_joined().player_ip, 0xC0A8_0002);
        assert_eq!(msg.game_not_joined().reason, 3);
    }

    #[test]
    fn golden_game_announce_offsets() {
        let mut msg = LanMessage::new(LanMessageType::GameAnnounce);
        let mut body = GameInfoBody::zeroed();
        body.game_name[0] = u16::from(b'X');
        body.in_progress = true;
        strncpy(&mut body.options, b"US=1;", LAN_MAX_OPTIONS_LENGTH);
        body.is_direct_connect = true;
        msg.set_game_info(&body);
        let bytes = msg.to_bytes();
        assert_eq!(bytes[0], 1);
        assert_eq!(bytes[34], b'X');
        assert_eq!(bytes[34 + 34], 1, "inProgress");
        assert_eq!(&bytes[69..74], b"US=1;");
        assert_eq!(bytes[69 + 401], 1, "isDirectConnect is the last byte");
        assert_eq!(LanMessage::from_bytes(&bytes).game_info(), body);
        // GameOptions.options overlaps gameName, not GameInfo.options.
        assert_eq!(msg.game_options().options[0], b'X');
    }

    #[test]
    fn golden_chat_and_small_members() {
        let mut msg = LanMessage::new(LanMessageType::Chat);
        let mut message = [0u16; 101];
        wcsncpy(&mut message, &wide("hi"), LAN_MAX_CHAT_LENGTH);
        msg.set_chat(&Chat {
            game_name: [0; 17],
            chat_type: ChatType::Emote as u32,
            message,
        });
        let bytes = msg.to_bytes();
        assert_eq!(&bytes[68..72], &[1, 0, 0, 0]);
        assert_eq!(&bytes[72..76], &[b'h', 0, b'i', 0]);

        let mut msg = LanMessage::new(LanMessageType::RequestJoin);
        let mut serial = [0u8; MAX_SERIAL_LENGTH];
        strncpy(&mut serial, b"ABC", MAX_SERIAL_LENGTH);
        msg.set_game_to_join(&GameToJoin {
            game_ip: 1,
            exe_crc: 2,
            ini_crc: 3,
            serial,
        });
        let bytes = msg.to_bytes();
        assert_eq!(&bytes[34..46], &[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
        assert_eq!(&bytes[46..49], b"ABC");

        let mut msg = LanMessage::new(LanMessageType::MapAvailability);
        msg.set_map_status(&MapStatus {
            game_name: [0; 17],
            map_crc: 0xDEAD_BEEF,
            has_map: true,
        });
        let bytes = msg.to_bytes();
        assert_eq!(&bytes[68..73], &[0xEF, 0xBE, 0xAD, 0xDE, 1]);

        let mut msg = LanMessage::new(LanMessageType::GameStartTimer);
        msg.set_start_timer(&StartTimer { seconds: -2 });
        assert_eq!(&msg.to_bytes()[34..38], &[0xFE, 0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn short_datagrams_read_as_zero() {
        let msg = LanMessage::from_bytes(&[2, 0, 0, 0, b'A', 0]);
        assert_eq!(msg.kind(), Some(LanMessageType::LobbyAnnounce));
        assert_eq!(msg.name_str(), &[u16::from(b'A')]);
    }

    #[test]
    fn c_string_copies() {
        let mut dst = [7u16; 5];
        wcsncpy(&mut dst, &wide("abcdef"), 4);
        assert_eq!(dst, [97, 98, 99, 100, 7]);
        wcsncpy(&mut dst, &wide("a"), 4);
        assert_eq!(dst, [97, 0, 0, 0, 7]);
    }
}
