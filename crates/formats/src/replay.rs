// Based on EA's Recorder.cpp, MessageStream.h and NetworkDefs.h (Zero Hour
// 1.04), plus TheSuperHackers' 32-bit replay-time compatibility fix.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `RecorderClass` replay (`.rep`) headers and command streams.
//!
//! The layout is the retail Win32 one, so this reader pins the C++ widths
//! instead of using the host's: `time_t` is four bytes, `Bool` is one byte,
//! `WideChar`/`wchar_t` is two bytes, and `Int`, `Real`, `UnsignedInt`,
//! `ObjectID` and `DrawableID` are four bytes. All fields are little-endian.
//!
//! `RecorderClass::startRecording` writes the header
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/Recorder.cpp`
//! lines 553-696) and `readReplayHeader` reads it (lines 826-902). Commands
//! are written by `writeToFile` and read by `appendNextCommand` (lines
//! 724-800 and 1236-1325); argument values by `readArgument` (lines
//! 1342-1455). The parser returns every command, including
//! `MSG_BEGIN_NETWORK_MESSAGES` (1000) and `MSG_CLEAR_GAME_DATA` (27):
//! filtering those is playback's job, not the file reader's.
//!
//! Two malformed-input behaviours are deliberately safer than the original:
//! `readUnicodeString` and `readAsciiString` store at most 1,023 units before
//! their NUL and then overwrite `str[1023]`; a longer string can write past
//! their 1,024-element buffers. This reader bounds the string and returns
//! [`std::io::ErrorKind::InvalidData`] instead. It also returns an error for
//! a truncated record where the original would leave a partially filled
//! value. Valid retail files are unaffected.
use crate::game_info::GameInfo;
use std::io;

/// `MAX_SLOTS` from `GameNetwork/NetworkDefs.h`: `MAX_PLAYER` is 7 and slots
/// are zero-based, so a replay header has eight disconnect flags.
///
/// The same header's "1-8 are for players, 9 is a broadcast con" comment
/// counts connection numbers, not slot-array entries.
pub const MAX_SLOTS: usize = 8;

/// The original readers use 1,024-element string buffers including their NUL.
const MAX_STRING_UNITS: usize = 1023;

/// `ARGUMENTDATATYPE_*` values from `Common/MessageStream.h`.
const ARGUMENTDATATYPE_INTEGER: u8 = 0;
const ARGUMENTDATATYPE_REAL: u8 = 1;
const ARGUMENTDATATYPE_BOOLEAN: u8 = 2;
const ARGUMENTDATATYPE_OBJECTID: u8 = 3;
const ARGUMENTDATATYPE_DRAWABLEID: u8 = 4;
const ARGUMENTDATATYPE_TEAMID: u8 = 5;
const ARGUMENTDATATYPE_LOCATION: u8 = 6;
const ARGUMENTDATATYPE_PIXEL: u8 = 7;
const ARGUMENTDATATYPE_PIXELREGION: u8 = 8;
const ARGUMENTDATATYPE_TIMESTAMP: u8 = 9;
const ARGUMENTDATATYPE_WIDECHAR: u8 = 10;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// One decoded `.rep` file.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayFile {
    pub header: ReplayHeader,
    /// Commands in file order. Marker messages are retained.
    pub commands: Vec<ReplayCommand>,
}

/// The fixed `ReplayHeader` fields plus the four values `playbackFile` reads
/// immediately after the header (difficulty, original mode, rank points and
/// maximum FPS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayHeader {
    /// `time_t` on the retail Win32 target: a signed 32-bit value.
    pub start_time: i32,
    /// `time_t` on the retail Win32 target: a signed 32-bit value.
    pub end_time: i32,
    /// `frameDuration`/`frameCount`: the recorded game's length in frames.
    pub frame_duration: u32,
    pub desync_game: bool,
    pub quit_early: bool,
    /// `playerDiscons[MAX_SLOTS]`, in slot order.
    pub player_disconnections: [bool; MAX_SLOTS],
    /// `UnicodeString` units exactly as stored, without the terminating NUL.
    /// Surrogate pairs remain two raw `u16` units.
    pub replay_name: Vec<u16>,
    pub system_time: ReplaySystemTime,
    /// Version string units, without the terminating NUL.
    pub version_string: Vec<u16>,
    /// Build-time string units, without the terminating NUL.
    pub version_time_string: Vec<u16>,
    pub version_number: u32,
    pub exe_crc: u32,
    pub ini_crc: u32,
    /// The slot-list `AsciiString`, without its terminating NUL.
    pub game_options: Vec<u8>,
    /// `ParseAsciiStringToGameInfo` over `game_options` with the stock
    /// multiplayer/template limits. Retail's `readReplayHeader` rejects the
    /// whole file when this parser fails; this reader keeps the failure as
    /// `None` so the raw header can still be inspected.
    pub game_info: Option<GameInfo>,
    /// `atoi(readAsciiString())`, validated against `MAX_SLOTS`.
    pub local_player_index: i32,
    pub difficulty: i32,
    pub original_game_mode: i32,
    pub rank_points: i32,
    pub max_fps: i32,
}

/// The eight `WORD` fields of Win32 `SYSTEMTIME`, in file order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReplaySystemTime {
    pub year: u16,
    pub month: u16,
    pub day_of_week: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub milliseconds: u16,
}

impl ReplaySystemTime {
    /// `sizeof(SYSTEMTIME)`.
    pub const BYTE_LEN: usize = 16;

    pub fn from_le_bytes(bytes: [u8; Self::BYTE_LEN]) -> Self {
        let mut words = [0u16; 8];
        let (chunks, _) = bytes.as_chunks::<2>();
        for (word, chunk) in words.iter_mut().zip(chunks) {
            *word = u16::from_le_bytes(*chunk);
        }
        Self {
            year: words[0],
            month: words[1],
            day_of_week: words[2],
            day: words[3],
            hour: words[4],
            minute: words[5],
            second: words[6],
            milliseconds: words[7],
        }
    }

    pub fn to_le_bytes(self) -> [u8; Self::BYTE_LEN] {
        let words = [
            self.year,
            self.month,
            self.day_of_week,
            self.day,
            self.hour,
            self.minute,
            self.second,
            self.milliseconds,
        ];
        let mut bytes = [0; Self::BYTE_LEN];
        let (chunks, _) = bytes.as_chunks_mut::<2>();
        for (chunk, word) in chunks.iter_mut().zip(words) {
            *chunk = word.to_le_bytes();
        }
        bytes
    }
}

impl ReplayHeader {
    /// The replay name with replacement characters for malformed UTF-16.
    pub fn replay_name_text(&self) -> String {
        String::from_utf16_lossy(&self.replay_name)
    }

    /// The recorded game version with replacement characters for malformed
    /// UTF-16.
    pub fn version_text(&self) -> String {
        String::from_utf16_lossy(&self.version_string)
    }

    /// The recorded build time with replacement characters for malformed
    /// UTF-16.
    pub fn version_time_text(&self) -> String {
        String::from_utf16_lossy(&self.version_time_string)
    }

    /// Source name for `system_time`.
    pub fn time_val(&self) -> &ReplaySystemTime {
        &self.system_time
    }

    /// Source name for `player_disconnections`.
    pub fn player_discons(&self) -> &[bool; MAX_SLOTS] {
        &self.player_disconnections
    }
}

/// One command and its decoded arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayCommand {
    pub frame: u32,
    /// `GameMessage::Type`, a 32-bit enum.
    pub message_type: i32,
    pub player_index: i32,
    /// The `(GameMessageArgumentDataType, count)` descriptors in file order.
    /// The parser keeps them even though [`Self::arguments`] is already flat.
    pub argument_types: Vec<(u8, u8)>,
    /// Argument values in encoded order, spanning every descriptor.
    pub arguments: Vec<ReplayArgument>,
}

/// A `GameMessageArgumentType` value, tagged with its `GameMessageArgumentDataType`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReplayArgument {
    Integer(i32),
    Real(f32),
    Boolean(bool),
    /// `ObjectID` is a 32-bit enum.
    ObjectId(i32),
    /// `DrawableID` is a 32-bit enum.
    DrawableId(i32),
    /// `TeamID` is an `UnsignedInt`.
    TeamId(u32),
    /// `Coord3D` (`Real x, y, z`).
    Location {
        x: f32,
        y: f32,
        z: f32,
    },
    /// `ICoord2D` (`Int x, y`).
    Pixel {
        x: i32,
        y: i32,
    },
    /// `IRegion2D` (`ICoord2D lo, hi`).
    PixelRegion {
        lo_x: i32,
        lo_y: i32,
        hi_x: i32,
        hi_y: i32,
    },
    /// `UnsignedInt timestamp`.
    Timestamp(u32),
    /// `WideChar` (`wchar_t`, two bytes).
    WideChar(u16),
}

impl ReplayArgument {
    /// The `GameMessageArgumentDataType` tag that encodes this value.
    pub fn data_type(self) -> u8 {
        match self {
            Self::Integer(_) => ARGUMENTDATATYPE_INTEGER,
            Self::Real(_) => ARGUMENTDATATYPE_REAL,
            Self::Boolean(_) => ARGUMENTDATATYPE_BOOLEAN,
            Self::ObjectId(_) => ARGUMENTDATATYPE_OBJECTID,
            Self::DrawableId(_) => ARGUMENTDATATYPE_DRAWABLEID,
            Self::TeamId(_) => ARGUMENTDATATYPE_TEAMID,
            Self::Location { .. } => ARGUMENTDATATYPE_LOCATION,
            Self::Pixel { .. } => ARGUMENTDATATYPE_PIXEL,
            Self::PixelRegion { .. } => ARGUMENTDATATYPE_PIXELREGION,
            Self::Timestamp(_) => ARGUMENTDATATYPE_TIMESTAMP,
            Self::WideChar(_) => ARGUMENTDATATYPE_WIDECHAR,
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.position
    }

    fn take(&mut self, length: usize, what: &str) -> io::Result<&'a [u8]> {
        let end = self.position.checked_add(length).ok_or_else(|| {
            io::Error::new(io::ErrorKind::UnexpectedEof, format!("{what} overflows"))
        })?;
        if end > self.data.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!(
                    "{what} needs {length} bytes at offset {}, but only {} remain",
                    self.position,
                    self.remaining()
                ),
            ));
        }
        let bytes = &self.data[self.position..end];
        self.position = end;
        Ok(bytes)
    }

    fn u8(&mut self, what: &str) -> io::Result<u8> {
        Ok(self.take(1, what)?[0])
    }

    fn u16(&mut self, what: &str) -> io::Result<u16> {
        let bytes = self.take(2, what)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self, what: &str) -> io::Result<u32> {
        let bytes = self.take(4, what)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i32(&mut self, what: &str) -> io::Result<i32> {
        Ok(self.u32(what)? as i32)
    }

    fn f32(&mut self, what: &str) -> io::Result<f32> {
        Ok(f32::from_bits(self.u32(what)?))
    }

    fn bool(&mut self, what: &str) -> io::Result<bool> {
        // The original writes the one-byte C++ bool as 0 or 1. Reading any
        // other representation into bool is undefined in C++; treating a
        // non-zero byte as true is the useful, panic-free interpretation.
        Ok(self.u8(what)? != 0)
    }
}

fn read_utf16_string(reader: &mut Reader<'_>, what: &str) -> io::Result<Vec<u16>> {
    let mut units = Vec::new();
    loop {
        let unit = reader.u16(what)?;
        if unit == 0 {
            return Ok(units);
        }
        if units.len() == MAX_STRING_UNITS {
            return Err(invalid(format!(
                "{what} exceeds {MAX_STRING_UNITS} UTF-16 code units before its NUL"
            )));
        }
        units.push(unit);
    }
}

fn read_ascii_string(reader: &mut Reader<'_>, what: &str) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    loop {
        let byte = reader.u8(what)?;
        if byte == 0 {
            return Ok(bytes);
        }
        if bytes.len() == MAX_STRING_UNITS {
            return Err(invalid(format!(
                "{what} exceeds {MAX_STRING_UNITS} bytes before its NUL"
            )));
        }
        bytes.push(byte);
    }
}

/// C `atoi` as used by `RecorderClass::readReplayHeader`: skip C whitespace,
/// take an optional sign, then decimal digits until the first other byte.
/// Every other byte is ignored, and no digits gives zero.
fn c_atoi(bytes: &[u8]) -> i32 {
    let mut index = 0;
    while index < bytes.len() && matches!(bytes[index], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
    {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let mut value = 0i32;
    while let Some(&byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add(i32::from(byte - b'0'));
        index += 1;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

fn read_header(reader: &mut Reader<'_>) -> io::Result<ReplayHeader> {
    let magic = reader.take(6, "GENREP signature")?;
    if magic != b"GENREP" {
        return Err(invalid("replay signature is not GENREP"));
    }

    let start_time = reader.i32("start time")?;
    let end_time = reader.i32("end time")?;
    let frame_duration = reader.u32("frame duration")?;
    let desync_game = reader.bool("desync flag")?;
    let quit_early = reader.bool("quit-early flag")?;
    let mut player_disconnections = [false; MAX_SLOTS];
    for slot in &mut player_disconnections {
        *slot = reader.bool("player-disconnect flag")?;
    }

    let replay_name = read_utf16_string(reader, "replay name")?;

    let time_bytes = reader.take(ReplaySystemTime::BYTE_LEN, "SYSTEMTIME (date and time)")?;
    let time_bytes: [u8; ReplaySystemTime::BYTE_LEN] = time_bytes
        .try_into()
        .map_err(|_| invalid("SYSTEMTIME is not sixteen bytes"))?;
    let system_time = ReplaySystemTime::from_le_bytes(time_bytes);

    let version_string = read_utf16_string(reader, "version string")?;
    let version_time_string = read_utf16_string(reader, "version build-time string")?;
    let version_number = reader.u32("version number")?;
    let exe_crc = reader.u32("executable CRC")?;
    let ini_crc = reader.u32("INI CRC")?;

    let game_options = read_ascii_string(reader, "game-options string")?;
    let game_info = crate::game_info::parse_ascii_string_to_game_info(&game_options);
    let local_player_text = read_ascii_string(reader, "local player index")?;
    let local_player_index = c_atoi(&local_player_text);
    if !(-1..MAX_SLOTS as i32).contains(&local_player_index) {
        return Err(invalid(format!(
            "local player index {local_player_index} is outside -1..={}",
            MAX_SLOTS - 1
        )));
    }

    let difficulty = reader.i32("difficulty")?;
    let original_game_mode = reader.i32("original game mode")?;
    let rank_points = reader.i32("rank points")?;
    let max_fps = reader.i32("maximum FPS")?;

    Ok(ReplayHeader {
        start_time,
        end_time,
        frame_duration,
        desync_game,
        quit_early,
        player_disconnections,
        replay_name,
        system_time,
        version_string,
        version_time_string,
        version_number,
        exe_crc,
        ini_crc,
        game_options,
        game_info,
        local_player_index,
        difficulty,
        original_game_mode,
        rank_points,
        max_fps,
    })
}

fn read_argument(reader: &mut Reader<'_>, data_type: u8) -> io::Result<ReplayArgument> {
    match data_type {
        ARGUMENTDATATYPE_INTEGER => Ok(ReplayArgument::Integer(reader.i32("integer argument")?)),
        ARGUMENTDATATYPE_REAL => Ok(ReplayArgument::Real(reader.f32("real argument")?)),
        ARGUMENTDATATYPE_BOOLEAN => Ok(ReplayArgument::Boolean(reader.bool("boolean argument")?)),
        ARGUMENTDATATYPE_OBJECTID => {
            Ok(ReplayArgument::ObjectId(reader.i32("object ID argument")?))
        }
        ARGUMENTDATATYPE_DRAWABLEID => Ok(ReplayArgument::DrawableId(
            reader.i32("drawable ID argument")?,
        )),
        ARGUMENTDATATYPE_TEAMID => Ok(ReplayArgument::TeamId(reader.u32("team ID argument")?)),
        ARGUMENTDATATYPE_LOCATION => Ok(ReplayArgument::Location {
            x: reader.f32("location x")?,
            y: reader.f32("location y")?,
            z: reader.f32("location z")?,
        }),
        ARGUMENTDATATYPE_PIXEL => Ok(ReplayArgument::Pixel {
            x: reader.i32("pixel x")?,
            y: reader.i32("pixel y")?,
        }),
        ARGUMENTDATATYPE_PIXELREGION => Ok(ReplayArgument::PixelRegion {
            lo_x: reader.i32("pixel-region lo x")?,
            lo_y: reader.i32("pixel-region lo y")?,
            hi_x: reader.i32("pixel-region hi x")?,
            hi_y: reader.i32("pixel-region hi y")?,
        }),
        ARGUMENTDATATYPE_TIMESTAMP => {
            Ok(ReplayArgument::Timestamp(reader.u32("timestamp argument")?))
        }
        ARGUMENTDATATYPE_WIDECHAR => Ok(ReplayArgument::WideChar(
            reader.u16("wide-character argument")?,
        )),
        other => Err(invalid(format!(
            "unknown GameMessageArgumentDataType {other}"
        ))),
    }
}

fn read_command(reader: &mut Reader<'_>) -> io::Result<ReplayCommand> {
    let frame = reader.u32("command frame")?;
    let message_type = reader.i32("command message type")?;
    let player_index = reader.i32("command player index")?;
    let num_types = reader.u8("command argument-type count")?;

    let mut argument_types = Vec::with_capacity(usize::from(num_types));
    let mut total_args = 0usize;
    for _ in 0..num_types {
        let data_type = reader.u8("argument data type")?;
        let count = reader.u8("argument count")?;
        argument_types.push((data_type, count));
        total_args += usize::from(count);
    }

    let mut arguments = Vec::with_capacity(total_args);
    for &(data_type, count) in &argument_types {
        for _ in 0..count {
            arguments.push(read_argument(reader, data_type)?);
        }
    }

    Ok(ReplayCommand {
        frame,
        message_type,
        player_index,
        argument_types,
        arguments,
    })
}

/// Parse a retail Zero Hour `.rep` file from its complete bytes.
///
/// A header with no commands is valid (the original writes one for a game
/// stopped before its first recorded command). Any trailing bytes must form a
/// complete command; a partial command returns
/// [`std::io::ErrorKind::UnexpectedEof`].
pub fn parse_replay(data: &[u8]) -> io::Result<ReplayFile> {
    let mut reader = Reader::new(data);
    let header = read_header(&mut reader)?;
    let mut commands = Vec::new();
    while reader.remaining() != 0 {
        commands.push(read_command(&mut reader)?);
    }
    Ok(ReplayFile { header, commands })
}

/// `readReplayHeader` alone (`forPlayback` FALSE): the header of a `.rep`
/// file, its commands unread, as the replay menu lists it.
pub fn parse_replay_header(data: &[u8]) -> io::Result<ReplayHeader> {
    read_header(&mut Reader::new(data))
}

impl ReplayCommand {
    /// A command whose descriptors group consecutive arguments of one type,
    /// as `GameMessageParser`'s constructor does before
    /// `RecorderClass::writeToFile` writes them (`Recorder.cpp:724-800`).
    pub fn new(
        frame: u32,
        message_type: i32,
        player_index: i32,
        arguments: Vec<ReplayArgument>,
    ) -> Self {
        let mut argument_types: Vec<(u8, u8)> = Vec::new();
        for argument in &arguments {
            let data_type = argument.data_type();
            match argument_types.last_mut() {
                Some((last, count)) if *last == data_type && *count < u8::MAX => *count += 1,
                _ => argument_types.push((data_type, 1)),
            }
        }
        Self {
            frame,
            message_type,
            player_index,
            argument_types,
            arguments,
        }
    }
}

fn write_utf16_string(out: &mut Vec<u8>, units: &[u16]) {
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
}

fn write_argument(out: &mut Vec<u8>, argument: &ReplayArgument) {
    match *argument {
        ReplayArgument::Integer(value)
        | ReplayArgument::ObjectId(value)
        | ReplayArgument::DrawableId(value) => out.extend_from_slice(&value.to_le_bytes()),
        ReplayArgument::Real(value) => out.extend_from_slice(&value.to_bits().to_le_bytes()),
        ReplayArgument::Boolean(value) => out.push(u8::from(value)),
        ReplayArgument::TeamId(value) | ReplayArgument::Timestamp(value) => {
            out.extend_from_slice(&value.to_le_bytes())
        }
        ReplayArgument::Location { x, y, z } => {
            for part in [x, y, z] {
                out.extend_from_slice(&part.to_bits().to_le_bytes());
            }
        }
        ReplayArgument::Pixel { x, y } => {
            for part in [x, y] {
                out.extend_from_slice(&part.to_le_bytes());
            }
        }
        ReplayArgument::PixelRegion {
            lo_x,
            lo_y,
            hi_x,
            hi_y,
        } => {
            for part in [lo_x, lo_y, hi_x, hi_y] {
                out.extend_from_slice(&part.to_le_bytes());
            }
        }
        ReplayArgument::WideChar(value) => out.extend_from_slice(&value.to_le_bytes()),
    }
}

/// Encode a replay in the layout [`parse_replay`] reads:
/// `RecorderClass::startRecording`'s header (`Recorder.cpp:553-696`), then
/// each command as `writeToFile` writes it. `local_player_index` is written
/// with `fprintf("%d")` and a NUL, as the original does. The descriptors in
/// each command are written as stored; [`ReplayCommand::new`] builds them.
pub fn write_replay(file: &ReplayFile) -> Vec<u8> {
    let header = &file.header;
    let mut out = Vec::new();
    out.extend_from_slice(b"GENREP");
    out.extend_from_slice(&header.start_time.to_le_bytes());
    out.extend_from_slice(&header.end_time.to_le_bytes());
    out.extend_from_slice(&header.frame_duration.to_le_bytes());
    out.push(u8::from(header.desync_game));
    out.push(u8::from(header.quit_early));
    for &flag in &header.player_disconnections {
        out.push(u8::from(flag));
    }
    write_utf16_string(&mut out, &header.replay_name);
    out.extend_from_slice(&header.system_time.to_le_bytes());
    write_utf16_string(&mut out, &header.version_string);
    write_utf16_string(&mut out, &header.version_time_string);
    out.extend_from_slice(&header.version_number.to_le_bytes());
    out.extend_from_slice(&header.exe_crc.to_le_bytes());
    out.extend_from_slice(&header.ini_crc.to_le_bytes());
    out.extend_from_slice(&header.game_options);
    out.push(0);
    out.extend_from_slice(header.local_player_index.to_string().as_bytes());
    out.push(0);
    out.extend_from_slice(&header.difficulty.to_le_bytes());
    out.extend_from_slice(&header.original_game_mode.to_le_bytes());
    out.extend_from_slice(&header.rank_points.to_le_bytes());
    out.extend_from_slice(&header.max_fps.to_le_bytes());
    for command in &file.commands {
        out.extend_from_slice(&command.frame.to_le_bytes());
        out.extend_from_slice(&command.message_type.to_le_bytes());
        out.extend_from_slice(&command.player_index.to_le_bytes());
        out.push(command.argument_types.len() as u8);
        for &(data_type, count) in &command.argument_types {
            out.push(data_type);
            out.push(count);
        }
        for argument in &command.arguments {
            write_argument(&mut out, argument);
        }
    }
    out
}

/// [`parse_replay`], followed by the validity check retail's
/// `RecorderClass::readReplayHeader` applies: `ParseAsciiStringToGameInfo`
/// must accept the game-options string (`Recorder.cpp:870-878`).
///
/// Use this for playback. [`parse_replay`] stays permissive so a header with
/// an unrecognised setup string can still be inspected.
pub fn parse_replay_strict(data: &[u8]) -> io::Result<ReplayFile> {
    parse_replay_strict_with(data, crate::game_info::GameInfoLimits::default())
}

/// [`parse_replay_strict`] against the loaded stores' sizes (a mod's
/// player templates and colors), as retail's check reads them.
pub fn parse_replay_strict_with(
    data: &[u8],
    limits: crate::game_info::GameInfoLimits,
) -> io::Result<ReplayFile> {
    let mut file = parse_replay(data)?;
    if limits != crate::game_info::GameInfoLimits::default() {
        file.header.game_info = crate::game_info::parse_ascii_string_to_game_info_with(
            &file.header.game_options,
            limits,
            &crate::game_info::GameInfoPaths::default(),
        );
    }
    if file.header.game_info.is_none() {
        return Err(invalid(
            "game-options string is not a valid ParseAsciiStringToGameInfo setup",
        ));
    }
    Ok(file)
}
