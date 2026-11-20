// Based on EA's MainMenu.cpp (the multiplayer drop-down), LanLobbyMenu.cpp,
// LanGameOptionsMenu.cpp, LANAPICallbacks.cpp and LANGameInfo.cpp
// (`LANDisplayGameList`), and the Menus/LanLobbyMenu.wnd and
// LanGameOptionsMenu.wnd layouts (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TheMapCache` for the lobby ([`LanMapCache`]): `Maps\MapCache.ini`'s
//! multiplayer maps, and the contents mask `GameInfo::setMap` probes.

use super::*;

/// `TheMapCache` for the lobby: `Maps\MapCache.ini`'s multiplayer maps, by
/// lowercased path, with the contents mask `GameInfo::setMap` probes.
#[derive(Debug, Clone, Default)]
pub struct LanMapCache {
    pub(super) maps: HashMap<Vec<u8>, MapMetaData>,
}

impl MapCache for LanMapCache {
    fn find_map(&self, map: &[u8]) -> Option<MapMetaData> {
        self.maps.get(&map.to_ascii_lowercase()).cloned()
    }
}

impl LanMapCache {
    pub(super) fn load(fs: &mut FileSystem) -> Self {
        let mut data = GameData::default();
        let mut bytes = Vec::new();
        if matches!(fs.copy(b"Maps\\MapCache.ini", &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
        let maps = data
            .map_cache
            .iter()
            .filter(|(_, meta)| meta.is_multiplayer)
            .map(|(key, meta)| {
                (
                    key.to_ascii_lowercase(),
                    MapMetaData {
                        crc: meta.crc,
                        file_size: meta.file_size,
                        num_players: meta.num_players,
                        is_official: meta.is_official,
                        contents_mask: contents_mask(fs, key),
                    },
                )
            })
            .collect();
        Self { maps }
    }
}

/// `GameInfo::setMap`'s probe of a known map's companion files: 1 the map,
/// 2 its `.tga`, then `map.ini`, `map.str`, `solo.ini`, `assetusage.txt`
/// and `readme.txt` beside it.
pub(super) fn contents_mask(fs: &FileSystem, map: &[u8]) -> i32 {
    let exists = |path: &[u8]| matches!(fs.resolve(path), Ok(Some(_)));
    let mut mask = 1;
    let mut tga = map[..map.len().saturating_sub(3)].to_vec();
    tga.extend_from_slice(b"tga");
    if exists(&tga) {
        mask |= 2;
    }
    let base = map
        .iter()
        .rposition(|&b| b == b'\\' || b == b'/')
        .map_or(&[][..], |end| &map[..end]);
    for (name, bit) in [
        (&b"map.ini"[..], 4),
        (b"map.str", 8),
        (b"solo.ini", 16),
        (b"assetusage.txt", 32),
        (b"readme.txt", 64),
    ] {
        let mut path = base.to_vec();
        path.push(b'\\');
        path.extend_from_slice(name);
        if exists(&path) {
            mask |= bit;
        }
    }
    mask
}
