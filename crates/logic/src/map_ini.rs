// Based on EA's GameLogic.cpp; see reference/ea-GameLogic.cpp:2420-2448.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameLogic::loadMapINI`: the per-map `map.ini`, `solo.ini` and `map.str`
//! beside a map file, loaded before the map itself.
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::{IniError, IniErrorKind, LoadType};
use iron_dunes_formats::vfs::FileSystem;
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
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadedMapIni {
    pub map_ini: bool,
    pub solo_ini: bool,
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
/// [`iron_dunes_formats::vfs::portable_map_path_to_real_map_path`]. A path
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

    let string_file = path_join(dir, b"map.str");
    if fs.resolve(&string_file)?.is_some() {
        // `GameTextManager::initMapStringFile` is not ported; loading the
        // string file would silently drop every label it defines.
        return Err(MapIniError::Unsupported {
            what: format!(
                "map string file {} (GameText::initMapStringFile)",
                String::from_utf8_lossy(&string_file)
            ),
            line: 0,
        });
    }
    Ok(loaded)
}
