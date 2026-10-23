// Based on EA's INIMapCache.cpp, MapUtil.cpp and .h, and
// QuotedPrintable.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MapCache` blocks, as `Maps\MapCache.ini` lists the stock maps.
use crate::fields::{parse_coord3d, Coord3D};
use crate::game_text::GameText;
use iron_dunes_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult};
use std::collections::BTreeMap;

/// `MAX_SLOTS`.
pub const MAX_SLOTS: usize = 8;

/// `QuotedPrintableToAsciiString`: `_` and up to two hex digits (any
/// other character counting as 0) give one byte; a lone `_` at the end
/// ends the string, as does a decoded zero byte. The original decodes
/// into a 1,024 byte buffer without checking its length.
pub fn quoted_printable_to_ascii(original: &[u8]) -> Vec<u8> {
    fn digit(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => 0,
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < original.len() {
        if original[i] == b'_' {
            let Some(&high) = original.get(i + 1) else {
                break;
            };
            let mut c = digit(high);
            i += 1;
            if let Some(&low) = original.get(i + 1) {
                c = (c << 4) | digit(low);
                i += 1;
            }
            out.push(c);
        } else {
            out.push(original[i]);
        }
        i += 1;
    }
    if let Some(end) = out.iter().position(|&c| c == 0) {
        out.truncate(end);
    }
    out
}

/// Where `parseMapCacheDefinition` takes the display name from. The game
/// text it fetches for a lookup tag is not ported.
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayName {
    /// The game text of this decoded lookup tag.
    Lookup(Vec<u8>),
    /// The file name after the last `\`, widened.
    FileName(Vec<u8>),
}

/// `MapMetaData`.
#[derive(Debug, Clone, PartialEq)]
pub struct MapMetaData {
    pub display_name: DisplayName,
    /// With at least two players, ` (<players>)` follows the display name.
    pub num_players: i32,
    pub is_multiplayer: bool,
    pub is_official: bool,
    pub extent: (Coord3D, Coord3D),
    pub file_size: u32,
    pub crc: u32,
    pub timestamp: (u32, u32),
    /// `InitialCameraPosition` and the players' `Player_<n>_Start`.
    pub waypoints: BTreeMap<Vec<u8>, Coord3D>,
    pub supply_positions: Vec<Coord3D>,
    pub tech_positions: Vec<Coord3D>,
    /// The decoded name, lowercased.
    pub file_name: Vec<u8>,
}

impl MapMetaData {
    /// The display name `parseMapCacheDefinition` makes: the fetched or
    /// widened name, with ` (<players>)` for two players or more.
    pub fn display_text(&self, text: &GameText) -> Vec<u16> {
        let mut name = match &self.display_name {
            DisplayName::Lookup(tag) => text.fetch(tag).0,
            DisplayName::FileName(name) => name.iter().map(|&c| u16::from(c)).collect(),
        };
        if self.num_players >= 2 {
            name.extend(format!(" ({})", self.num_players).encode_utf16());
        }
        name
    }
}

/// `MapCache`: by the decoded, lowercased map file name.
pub type MapCache = BTreeMap<Vec<u8>, MapMetaData>;

/// `MapMetaDataReader`. The original's lives on the stack without a
/// constructor, so a field a block leaves out is whatever was there;
/// here it is zero.
#[derive(Default)]
struct Reader {
    extent: (Coord3D, Coord3D),
    num_players: i32,
    is_multiplayer: bool,
    name_lookup_tag: Vec<u8>,
    is_official: bool,
    timestamp: (u32, u32),
    file_size: u32,
    crc: u32,
    waypoints: [Coord3D; MAX_SLOTS],
    initial_camera_position: Coord3D,
    supply_positions: Vec<Coord3D>,
    tech_positions: Vec<Coord3D>,
}

macro_rules! fields {
    ($(($name:literal, $field:ident $(. $part:tt)? $([$index:literal])?, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut Reader) -> IniResult<()> {
                target.$field $(. $part)? $([$index])? = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

/// `INI::parseInt` into an unsigned field.
fn int_bits(ini: &mut Ini<'_>) -> IniResult<u32> {
    Ok(ini.parse_int()? as u32)
}

fn unsigned(ini: &mut Ini<'_>) -> IniResult<u32> {
    ini.parse_unsigned_int()
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

/// `displayName` is read and not used.
fn display_name(ini: &mut Ini<'_>, _: &mut Reader) -> IniResult<()> {
    ini.ascii_string();
    Ok(())
}

/// Supply and tech positions go to the front of the reader's lists and
/// then again to the front of the cache's, so they keep their order.
fn supply_position(ini: &mut Ini<'_>, reader: &mut Reader) -> IniResult<()> {
    reader.supply_positions.push(parse_coord3d(ini)?);
    Ok(())
}

fn tech_position(ini: &mut Ini<'_>, reader: &mut Reader) -> IniResult<()> {
    reader.tech_positions.push(parse_coord3d(ini)?);
    Ok(())
}

/// `INI::parseMapCacheDefinition`: `MapCache <quoted printable name>`,
/// replacing the map of that name. A map whose display name is empty is
/// left out: here only one without a lookup tag whose name ends in `\`,
/// with fewer than two players. A name without `\` makes the original
/// read from address 1, and is invalid data here, as is a player count
/// above 8, which reads past the original's start positions.
pub fn parse_map_cache_definition(ini: &mut Ini<'_>, cache: &mut MapCache) -> IniResult<()> {
    let name = quoted_printable_to_ascii(ini.token(b" \n\r\t")?);
    let fields: &[(&[u8], FieldParser<Reader>)] = fields!(
        (b"isOfficial", is_official, boolean),
        (b"isMultiplayer", is_multiplayer, boolean),
        (b"extentMin", extent.0, parse_coord3d),
        (b"extentMax", extent.1, parse_coord3d),
        (b"numPlayers", num_players, int),
        (b"fileSize", file_size, unsigned),
        (b"fileCRC", crc, unsigned),
        (b"timestampLo", timestamp.0, int_bits),
        (b"timestampHi", timestamp.1, int_bits),
        (b"nameLookupTag", name_lookup_tag, ascii),
        (b"Player_1_Start", waypoints[0], parse_coord3d),
        (b"Player_2_Start", waypoints[1], parse_coord3d),
        (b"Player_3_Start", waypoints[2], parse_coord3d),
        (b"Player_4_Start", waypoints[3], parse_coord3d),
        (b"Player_5_Start", waypoints[4], parse_coord3d),
        (b"Player_6_Start", waypoints[5], parse_coord3d),
        (b"Player_7_Start", waypoints[6], parse_coord3d),
        (b"Player_8_Start", waypoints[7], parse_coord3d),
        (
            b"InitialCameraPosition",
            initial_camera_position,
            parse_coord3d
        ),
    );
    let mut fields = fields.to_vec();
    fields.extend([
        (&b"displayName"[..], display_name as FieldParser<Reader>),
        (b"supplyPosition", supply_position),
        (b"techPosition", tech_position),
    ]);
    let mut reader = Reader::default();
    ini.init_from_ini(&mut reader, &fields)?;

    let players = usize::try_from(reader.num_players).unwrap_or(0);
    if players > MAX_SLOTS {
        return Err(ini.error(IniErrorKind::InvalidData, "more than 8 players"));
    }
    let tag = quoted_printable_to_ascii(&reader.name_lookup_tag);
    let display_name = if tag.is_empty() {
        let Some(slash) = name.iter().rposition(|&c| c == b'\\') else {
            return Err(ini.error(IniErrorKind::InvalidData, "a map name without '\\'"));
        };
        let file_name = name[slash + 1..].to_vec();
        if file_name.is_empty() && reader.num_players < 2 {
            return Ok(());
        }
        DisplayName::FileName(file_name)
    } else {
        DisplayName::Lookup(tag)
    };
    let mut waypoints = BTreeMap::new();
    waypoints.insert(
        b"InitialCameraPosition".to_vec(),
        reader.initial_camera_position,
    );
    for (i, position) in reader.waypoints[..players].iter().enumerate() {
        waypoints.insert(format!("Player_{}_Start", i + 1).into_bytes(), *position);
    }
    let file_name = name.to_ascii_lowercase();
    let data = MapMetaData {
        display_name,
        num_players: reader.num_players,
        is_multiplayer: reader.is_multiplayer,
        is_official: reader.is_official,
        extent: reader.extent,
        file_size: reader.file_size,
        crc: reader.crc,
        timestamp: reader.timestamp,
        waypoints,
        supply_positions: reader.supply_positions,
        tech_positions: reader.tech_positions,
        file_name: file_name.clone(),
    };
    cache.insert(file_name, data);
    Ok(())
}
