// Based on EA's GameLogic.cpp; see reference/ea-GameLogic.cpp:2420-2448.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameLogic::loadMapINI`: the per-map `map.ini`, `solo.ini` and `map.str`
//! beside a map file, loaded before the map itself.
use oxide_hour_data::game_text::MapStringTable;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniError, IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::io;

/// What `loadMapINI` stopped on. A block whose `INI_LOAD_CREATE_OVERRIDES`
/// behavior is not ported is [`Self::Unsupported`], never silently skipped.
#[derive(Debug)]
pub enum MapIniError {
    Io(io::Error),
    Ini(IniError),
    /// A file retail loads that this port cannot: the missing loader's name.
    Unsupported {
        what: String,
        line: u32,
    },
}

impl std::fmt::Display for MapIniError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MapIniError::Io(error) => write!(f, "{error}"),
            MapIniError::Ini(error) => write!(f, "{error}"),
            MapIniError::Unsupported { what, line } => {
                write!(f, "unsupported map INI part at line {line}: {what}")
            }
        }
    }
}

impl std::error::Error for MapIniError {}

impl From<io::Error> for MapIniError {
    fn from(error: io::Error) -> Self {
        MapIniError::Io(error)
    }
}

/// Which optional per-map files existed and were loaded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadedMapIni {
    pub map_ini: bool,
    pub solo_ini: bool,
    /// `TheGameText->initMapStringFile`'s table for `map.str`
    /// (`reference/ea-GameLogic.cpp:2443-2449`), `None` when the file does
    /// not exist. Retail keeps it in the game text manager; this port has
    /// no live `GameText` in the replay path, so a later consumer can hand
    /// it to [`oxide_hour_data::game_text::GameText::set_map_strings`].
    pub map_strings: Option<MapStringTable>,
}

fn path_join(dir: &[u8], leaf: &[u8]) -> Vec<u8> {
    let mut path = dir.to_vec();
    path.push(b'\\');
    path.extend_from_slice(leaf);
    path
}

fn load_ini_file(
    fs: &mut FileSystem,
    data: &mut GameData,
    path: &[u8],
) -> Result<bool, MapIniError> {
    let mut bytes = Vec::new();
    if fs.copy(path, &mut bytes)?.is_none() {
        return Ok(false);
    }
    data.load_ini(&bytes, LoadType::CreateOverrides, None)
        .map_err(|error| match error.kind {
            IniErrorKind::NotPorted => MapIniError::Unsupported {
                what: error.detail,
                line: error.line,
            },
            _ => MapIniError::Ini(error),
        })?;
    Ok(true)
}

/// `GameLogic::loadMapINI` (`reference/ea-GameLogic.cpp:2420-2448`): back up
/// over the `.map` extension to the directory, then load `map.ini` and
/// `solo.ini` with `INI_LOAD_CREATE_OVERRIDES` and `map.str`. The original
/// also calls `TheDisplay->doSmartAssetPurgeAndPreload`, which needs the
/// display and assets this port does not have.
///
/// `real_map_path` is a resolved real path (`Maps\...` or
/// `UserData\Maps\...`) as produced by
/// [`oxide_hour_formats::vfs::portable_map_path_to_real_map_path`]. A path
/// shorter than four characters returns immediately, as retail does.
pub fn load_map_ini(
    fs: &mut FileSystem,
    data: &mut GameData,
    real_map_path: &[u8],
) -> Result<LoadedMapIni, MapIniError> {
    let end = real_map_path
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(real_map_path.len());
    let path = &real_map_path[..end];
    let mut loaded = LoadedMapIni::default();
    if path.len() < 4 {
        return Ok(loaded);
    }
    let mut directory = path.len() - 4;
    while directory > 0 && path[directory] != b'\\' && path[directory] != b'/' {
        directory -= 1;
    }
    let dir = &path[..directory];

    loaded.map_ini = load_ini_file(fs, data, &path_join(dir, b"map.ini"))?;
    loaded.solo_ini = load_ini_file(fs, data, &path_join(dir, b"solo.ini"))?;

    // `TheGameText->initMapStringFile` is called only when the file
    // exists; its parse result is ignored, so a truncated file keeps the
    // strings before the truncation.
    let string_file = path_join(dir, b"map.str");
    let mut bytes = Vec::new();
    if fs.copy(&string_file, &mut bytes)?.is_some() {
        loaded.map_strings = Some(MapStringTable::parse(&bytes));
    }
    Ok(loaded)
}
