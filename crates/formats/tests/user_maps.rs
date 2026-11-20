// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Retail user-map path resolution (`SaveGame/GameState.cpp:867-930`) over
//! the read-only replay corpus. Skips when the corpus is not present.
use oxide_hour_formats::vfs::{
    portable_map_path_to_real_map_path, replay_value_to_portable_map_path, FileSystem, Source,
    USER_MAP_DIR,
};
use std::path::PathBuf;

fn corpus() -> Option<PathBuf> {
    let root = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                "/var/home/cole/Documents/Projects/iron-dunes/reference/checkouts/\
                 GeneralsReplays-src/GeneralsZH/1.04",
            )
        });
    root.join("Maps").is_dir().then_some(root)
}

#[test]
fn replay_map_value_builds_portable_path() {
    // `GameInfo.cpp:1067-1083`: skip the contents-mask digits, then the last
    // token names both the directory and the map file.
    assert_eq!(
        replay_value_to_portable_map_path(b"00userdata/maps/tansooo").unwrap(),
        b"userdata\\maps\\tansooo\\tansooo.map"
    );
    assert_eq!(
        replay_value_to_portable_map_path(b"00maps/Twilight Flame").unwrap(),
        b"maps\\Twilight Flame\\Twilight Flame.map"
    );
    assert_eq!(replay_value_to_portable_map_path(b"00"), None);
    assert_eq!(replay_value_to_portable_map_path(b"0"), None);
}

#[test]
fn portable_paths_match_game_state() {
    assert_eq!(
        portable_map_path_to_real_map_path(b"userdata\\maps\\tansooo\\tansooo.map", USER_MAP_DIR)
            .unwrap(),
        b"userdata\\maps\\tansooo\\tansooo.map"
    );
    assert_eq!(
        portable_map_path_to_real_map_path(
            b"UserData\\Maps\\[RANK] Arctic Arena ZH v1\\[RANK] Arctic Arena ZH v1.map",
            USER_MAP_DIR
        )
        .unwrap(),
        b"userdata\\maps\\[rank] arctic arena zh v1\\[rank] arctic arena zh v1.map"
    );
    assert_eq!(
        portable_map_path_to_real_map_path(b"maps\\floodedplains\\floodedplains.map", USER_MAP_DIR)
            .unwrap(),
        b"maps\\floodedplains\\floodedplains.map"
    );
    // `getMapLeafAndDirName` keeps only the last two path components.
    assert_eq!(
        portable_map_path_to_real_map_path(b"maps\\foo\\sub\\sub.map", USER_MAP_DIR).unwrap(),
        b"maps\\sub\\sub.map"
    );
    // The save directory is not ported.
    assert_eq!(
        portable_map_path_to_real_map_path(b"Save\\slot.map", USER_MAP_DIR),
        None
    );
}

#[test]
fn user_maps_resolve_only_after_opt_in() {
    let Some(root) = corpus() else {
        return;
    };
    let mut fs = FileSystem::open(&root, None).unwrap();
    assert_eq!(
        fs.resolve_replay_map(b"00userdata/maps/tansooo").unwrap(),
        None,
        "without a user data root the map must stay unresolved"
    );

    fs.set_user_data_root(&root);
    let arctic = fs
        .resolve_replay_map(b"00userdata/maps/[RANK] Arctic Arena ZH v1")
        .unwrap();
    let Some(Source::Loose(path)) = arctic else {
        panic!("Arctic Arena did not resolve to a loose user map");
    };
    assert!(path.ends_with("[RANK] Arctic Arena ZH v1/[RANK] Arctic Arena ZH v1.map"));
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 162_490);
    let mut bytes = Vec::new();
    assert_eq!(
        fs.copy_replay_map(b"00userdata/maps/[RANK] Arctic Arena ZH v1", &mut bytes)
            .unwrap(),
        Some(162_490)
    );

    let tansooo = fs.resolve_replay_map(b"00userdata/maps/tansooo").unwrap();
    let Some(Source::Loose(path)) = tansooo else {
        panic!("tansooo did not resolve to a loose user map");
    };
    assert!(path.ends_with("tansooo/tansooo.map"));
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 106_110);

    // A stock portable path still goes through the game directory/archives.
    assert_eq!(
        fs.resolve_portable_map(b"maps\\final crusade\\final crusade.map")
            .unwrap(),
        None
    );
}
