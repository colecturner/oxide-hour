// Based on EA's INIMapCache.cpp, MapUtil.cpp and .h, and
// QuotedPrintable.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MapCache` blocks, as `Maps\MapCache.ini` lists the stock maps, and the
//! scan `MapCache::loadUserMaps` makes from loose `*.map` files.
use crate::fields::{parse_coord3d, Coord3D};
use crate::game_text::GameText;
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_formats::chunk::{ChunkInfo, ChunkInput};
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult};
use oxide_hour_formats::vfs::USER_MAP_DIR;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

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

/// `CRC::computeCRC` and `get` (community `Common/crc.cpp:33-79`): one byte
/// per step, no final byte swap. `MapCache::calcCRC` returns this value.
fn map_crc(data: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &byte in data {
        let hibit = crc >> 31;
        crc = (crc << 1).wrapping_add(u32::from(byte)).wrapping_add(hibit);
    }
    crc
}

/// A user map's waypoints as they come out of the map's `ObjectsList`.
#[derive(Default)]
struct UserMapScan {
    width: i32,
    height: i32,
    map_name: Option<Vec<u8>>,
    waypoints: Vec<(Vec<u8>, Coord3D)>,
    /// The other objects: their template names and locations.
    objects: Vec<(Vec<u8>, Coord3D)>,
    name_keys: NameKeyGenerator,
}

const K_HEIGHT_MAP_VERSION_1: u16 = 1;
const K_HEIGHT_MAP_VERSION_3: u16 = 3;
const K_HEIGHT_MAP_VERSION_4: u16 = 4;
const K_OBJECTS_VERSION_2: u16 = 2;
/// `MAP_XY_FACTOR`.
const MAP_XY_FACTOR: f32 = 10.0;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// `ParseSizeOnlyInChunk`: the dimensions and boundary list are enough for
/// `getExtent`; the height bytes are skipped.
fn parse_size_only(
    file: &mut ChunkInput<'_, UserMapScan>,
    info: &ChunkInfo,
    scan: &mut UserMapScan,
) -> io::Result<bool> {
    let (mut width, mut height) = (file.read_int()?, file.read_int()?);
    let border = if info.version >= K_HEIGHT_MAP_VERSION_3 {
        file.read_int()?
    } else {
        0
    };
    if info.version >= K_HEIGHT_MAP_VERSION_4 {
        let borders = file.read_int()?;
        for _ in 0..borders.max(0) {
            file.read_int()?;
            file.read_int()?;
        }
    } else {
        let _ = (width, height, border);
    }
    let data_size = file.read_int()?;
    if data_size <= 0 || data_size != width.wrapping_mul(height) {
        return Err(invalid(format!("{data_size} heights for {width}x{height}")));
    }
    file.read_array_of_bytes(data_size as usize)?;
    if info.version == K_HEIGHT_MAP_VERSION_1 {
        width = (width + 1) / 2;
        height = (height + 1) / 2;
    }
    scan.width = width;
    scan.height = height;
    Ok(true)
}

/// `ParseWorldDictDataChunk`, keeping `mapName` for the lookup tag.
fn parse_world_dict(
    file: &mut ChunkInput<'_, UserMapScan>,
    _: &ChunkInfo,
    scan: &mut UserMapScan,
) -> io::Result<bool> {
    let dict: Dict = file.read_dict(&mut scan.name_keys)?;
    let key = scan.name_keys.name_to_key(b"mapName");
    scan.map_name = match dict.get(key) {
        Some(DictValue::AsciiString(name)) if !name.is_empty() => Some(name.clone()),
        _ => None,
    };
    Ok(true)
}

/// `ParseObjectDataChunk`, keeping only waypoints that name themselves.
fn parse_object(
    file: &mut ChunkInput<'_, UserMapScan>,
    info: &ChunkInfo,
    scan: &mut UserMapScan,
) -> io::Result<bool> {
    let mut location = [0.0f32; 3];
    for value in &mut location {
        *value = file.read_real()?;
    }
    if info.version <= K_OBJECTS_VERSION_2 {
        location[2] = 0.0;
    }
    file.read_real()?;
    file.read_int()?;
    let template = file.read_ascii_string()?;
    let dict = if info.version >= K_OBJECTS_VERSION_2 {
        file.read_dict(&mut scan.name_keys)?
    } else {
        Dict::default()
    };
    let id_key = scan.name_keys.name_to_key(b"waypointID");
    if !matches!(dict.get(id_key), Some(DictValue::Int(_))) {
        scan.objects.push((
            template.to_vec(),
            Coord3D {
                x: location[0],
                y: location[1],
                z: location[2],
            },
        ));
        return Ok(true);
    }
    let name_key = scan.name_keys.name_to_key(b"waypointName");
    if let Some(DictValue::AsciiString(name)) = dict.get(name_key) {
        scan.waypoints.push((
            name.clone(),
            Coord3D {
                x: location[0],
                y: location[1],
                z: location[2],
            },
        ));
    }
    Ok(true)
}

fn parse_objects(
    file: &mut ChunkInput<'_, UserMapScan>,
    info: &ChunkInfo,
    scan: &mut UserMapScan,
) -> io::Result<bool> {
    file.register_parser(b"Object", &info.label, parse_object);
    file.parse(scan)
}

/// `MapCache::loadMap`'s data for one loose user map: its waypoints,
/// `numPlayers` (`WaypointMap::update`: contiguous `Player_<n>_Start`,
/// at least one), extent and `mapName`, from the map's own chunks.
fn scan_map_data(data: &[u8]) -> io::Result<UserMapScan> {
    let mut scan = UserMapScan::default();
    let mut file = ChunkInput::new(data)?;
    if !file.is_valid_file_type() {
        return Err(invalid("not a map file"));
    }
    file.register_parser(b"HeightMapData", b"", parse_size_only);
    file.register_parser(b"WorldInfo", b"", parse_world_dict);
    file.register_parser(b"ObjectsList", b"", parse_objects);
    if !file.parse(&mut scan)? {
        return Err(invalid("the map failed to parse"));
    }
    Ok(scan)
}

/// `Win32LocalFileSystem::getFileListInDirectory` for `*.map`: only
/// directories without a '.', names lowercased later.
fn list_map_files(dir: &Path, prefix: &[u8], out: &mut Vec<(Vec<u8>, PathBuf)>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let bytes = name.as_encoded_bytes();
        let mut relative = prefix.to_vec();
        relative.extend_from_slice(bytes);
        if entry.file_type()?.is_dir() {
            if !bytes.contains(&b'.') {
                relative.push(b'\\');
                list_map_files(&entry.path(), &relative, out)?;
            }
        } else if bytes.len() >= 4
            && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b".map")
            && entry.path().is_file()
        {
            out.push((relative, entry.path()));
        }
    }
    Ok(())
}

/// The `FileInfo` a user map's timestamp gives, as Windows `FILETIME`.
fn file_timestamp(path: &Path) -> io::Result<(u32, u32)> {
    let modified = std::fs::metadata(path)?.modified()?;
    let unix = modified
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| invalid("a map timestamp before 1970"))?;
    let filetime =
        (unix.as_secs() + 11_644_473_600) * 10_000_000 + u64::from(unix.subsec_nanos() / 100);
    Ok(((filetime >> 32) as u32, filetime as u32))
}

/// `MapCache::addMap` for a loose user map (`isOfficial` false): the key is
/// the lowercased real filename `<UserData>\Maps\<dir>\<leaf>.map`, and
/// `numPlayers` comes from the map's start waypoints. Returns `false` when
/// the cache already had a matching, CRC-checked entry. The display name is
/// the `mapName` lookup tag; map string files are not ported.
/// What a map object's template is to the map preview: a tech building
/// (`KINDOF_TECH_BUILDING`) or a supply source shown on it
/// (`KINDOF_SUPPLY_SOURCE_ON_PREVIEW`).
pub type PreviewKinds<'a> = &'a dyn Fn(&[u8]) -> (bool, bool);

/// [`PreviewKinds`] from the loaded templates, as `MapObject`'s
/// `getThingTemplate` finds them.
pub fn preview_kinds(things: &crate::thing::ThingFactory) -> impl Fn(&[u8]) -> (bool, bool) + '_ {
    let tech = crate::thing::kind_of_bit("TECH_BUILDING");
    let supply = crate::thing::kind_of_bit("SUPPLY_SOURCE_ON_PREVIEW");
    move |name| match things.find(name) {
        Some(t) => (t.kind_of & tech != 0, t.kind_of & supply != 0),
        None => (false, false),
    }
}

fn add_user_map(
    cache: &mut MapCache,
    logical: &[u8],
    display_path: &[u8],
    path: &Path,
    kinds: PreviewKinds<'_>,
) -> io::Result<bool> {
    let metadata = std::fs::metadata(path)?;
    let file_size = metadata.len() as u32;
    let timestamp = file_timestamp(path)?;
    if let Some(existing) = cache.get(logical) {
        // MapUtil.cpp:672-713: an unchanged file keeps its cached metadata.
        if existing.file_size == file_size && existing.crc != 0 {
            return Ok(false);
        }
    }
    // `calcCRC` reads the stored file bytes, before any RefPack expansion.
    let raw = std::fs::read(path)?;
    let crc = map_crc(&raw);
    let bytes = read_chunk_file(raw)?;
    let scan = scan_map_data(&bytes)?;
    let mut waypoints = BTreeMap::new();
    let mut num_players = 0i32;
    for object in &scan.waypoints {
        if object.0 == b"InitialCameraPosition" {
            waypoints.insert(object.0.clone(), object.1);
        }
    }
    for start in 1..=MAX_SLOTS {
        let name = format!("Player_{start}_Start").into_bytes();
        if let Some((_, position)) = scan
            .waypoints
            .iter()
            .find(|(waypoint, _)| *waypoint == name)
        {
            waypoints.insert(name, *position);
            num_players += 1;
        } else {
            break;
        }
    }
    num_players = num_players.max(1);
    // `MapFileHandling`'s objects: the tech buildings and the supply
    // sources the preview marks, in the map's order.
    let (mut tech_positions, mut supply_positions) = (Vec::new(), Vec::new());
    for (template, at) in &scan.objects {
        match kinds(template) {
            (true, _) => tech_positions.push(*at),
            (false, true) => supply_positions.push(*at),
            _ => {}
        }
    }
    let display_name = match &scan.map_name {
        Some(tag) => DisplayName::Lookup(tag.clone()),
        None => {
            let slash = display_path
                .iter()
                .rposition(|&b| b == b'\\')
                .map_or(0, |i| i + 1);
            DisplayName::FileName(display_path[slash..].to_vec())
        }
    };
    let data = MapMetaData {
        display_name,
        num_players,
        is_multiplayer: num_players >= 2,
        is_official: false,
        extent: (
            Coord3D {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            Coord3D {
                x: scan.width as f32 * MAP_XY_FACTOR,
                y: scan.height as f32 * MAP_XY_FACTOR,
                z: 0.0,
            },
        ),
        file_size,
        crc,
        timestamp,
        waypoints,
        supply_positions,
        tech_positions,
        file_name: logical.to_vec(),
    };
    cache.insert(logical.to_vec(), data);
    Ok(true)
}

/// `MapCache::loadUserMaps` for the `!m_buildMapCache` path (`MapUtil.cpp:
/// 532-657`): list `*.map` below `<user_data_root>\Maps`, keep the maps named
/// `<dir>\<leaf>\<leaf>.map`, and add each by its lowercased real path.
/// Returns how many entries were added or refreshed.
pub fn scan_user_maps(user_data_root: &Path, cache: &mut MapCache) -> io::Result<usize> {
    scan_user_maps_with(user_data_root, cache, &|_| (false, false))
}

/// [`scan_user_maps`] with the templates that place the preview's tech
/// and supply icons.
pub fn scan_user_maps_with(
    user_data_root: &Path,
    cache: &mut MapCache,
    kinds: PreviewKinds<'_>,
) -> io::Result<usize> {
    let root = user_data_root.join("Maps");
    if !root.is_dir() {
        return Ok(0);
    }
    let mut files = Vec::new();
    list_map_files(&root, b"", &mut files)?;
    let mut added = 0;
    for (relative, path) in files {
        let lower = relative.to_ascii_lowercase();
        let Some(slash) = lower.iter().rposition(|&b| b == b'\\') else {
            continue;
        };
        let leaf = &lower[slash + 1..];
        let Some(stem) = leaf.strip_suffix(b".map") else {
            continue;
        };
        let mut ending = Vec::with_capacity(stem.len() * 2 + 5);
        ending.extend_from_slice(stem);
        ending.push(b'\\');
        ending.extend_from_slice(stem);
        ending.extend_from_slice(b".map");
        if !lower.ends_with(&ending) {
            continue;
        }
        let mut logical = USER_MAP_DIR.to_vec();
        logical.push(b'\\');
        logical.extend_from_slice(&lower);
        logical.make_ascii_lowercase();
        if add_user_map(cache, &logical, &relative, &path, kinds)? {
            added += 1;
        }
    }
    Ok(added)
}
