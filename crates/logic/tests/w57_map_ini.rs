// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MapCache::loadUserMaps` (`reference/ea-MapUtil.cpp:532-742`) and
//! `GameLogic::loadMapINI` (`reference/ea-GameLogic.cpp:2420-2448`) against
//! the retail replay corpus. Skips when the corpus is not present.
use iron_dunes_data::map_cache::{scan_user_maps, DisplayName, MapCache};
use iron_dunes_data::GameData;
use iron_dunes_formats::vfs::{
    portable_map_path_to_real_map_path, replay_value_to_portable_map_path, FileSystem, USER_MAP_DIR,
};
use iron_dunes_logic::map_ini::{load_map_ini, MapIniError};
use std::path::{Path, PathBuf};

fn corpus() -> Option<PathBuf> {
    let root = std::env::var_os("IRON_DUNES_REPLAY_CORPUS")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                "/var/home/cole/Documents/Projects/iron-dunes/reference/checkouts/\
                 GeneralsReplays-src/GeneralsZH/1.04",
            )
        });
    root.join("Maps").is_dir().then_some(root)
}

fn temp_root(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("w57-map-ini-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Maps").join("tiny")).unwrap();
    root
}

fn find(cache: &MapCache, fragment: &str) -> Vec<u8> {
    cache
        .keys()
        .find(|key| String::from_utf8_lossy(key).contains(fragment))
        .unwrap_or_else(|| panic!("no user map containing {fragment:?}"))
        .clone()
}

#[test]
fn user_map_scan_derives_retail_metadata() {
    let Some(root) = corpus() else {
        return;
    };
    let mut cache = MapCache::new();
    let added = scan_user_maps(&root, &mut cache).unwrap();
    assert_eq!(added, 2, "the corpus holds two user maps");
    let arctic = find(&cache, "arctic arena");
    let tansooo = find(&cache, "tansooo");
    assert_eq!(
        arctic,
        b"userdata\\maps\\[rank] arctic arena zh v1\\[rank] arctic arena zh v1.map"
    );
    assert_eq!(tansooo, b"userdata\\maps\\tansooo\\tansooo.map");
    // The replay's `M=` value resolves to exactly the cache key.
    let resolved = portable_map_path_to_real_map_path(
        &replay_value_to_portable_map_path(b"00userdata/maps/tansooo").unwrap(),
        USER_MAP_DIR,
    )
    .unwrap();
    assert_eq!(resolved, tansooo);
    let resolved = portable_map_path_to_real_map_path(
        &replay_value_to_portable_map_path(b"00userdata/maps/[RANK] Arctic Arena ZH v1").unwrap(),
        USER_MAP_DIR,
    )
    .unwrap();
    assert_eq!(resolved, arctic);

    let arctic_meta = &cache[&arctic];
    let tansooo_meta = &cache[&tansooo];
    assert!(!arctic_meta.is_official);
    assert!(!tansooo_meta.is_official);
    assert_eq!(arctic_meta.file_size, 162_490);
    assert_eq!(tansooo_meta.file_size, 106_110);
    assert_eq!(arctic_meta.file_name, arctic);
    assert_eq!(tansooo_meta.file_name, tansooo);
    assert_eq!(
        arctic_meta.display_name,
        DisplayName::FileName(b"[RANK] Arctic Arena ZH v1.map".to_vec())
    );
    assert_eq!(
        tansooo_meta.display_name,
        DisplayName::FileName(b"tansooo.map".to_vec())
    );
    assert_eq!(arctic_meta.num_players, 2);
    assert_eq!(tansooo_meta.num_players, 6);
    assert!(arctic_meta.is_multiplayer);
    assert!(tansooo_meta.is_multiplayer);
    assert_eq!(
        arctic_meta.extent,
        (
            iron_dunes_data::fields::Coord3D {
                x: 0.0,
                y: 0.0,
                z: 0.0
            },
            iron_dunes_data::fields::Coord3D {
                x: 2200.0,
                y: 3000.0,
                z: 0.0
            }
        )
    );
    assert_eq!(
        tansooo_meta.extent,
        (
            iron_dunes_data::fields::Coord3D {
                x: 0.0,
                y: 0.0,
                z: 0.0
            },
            iron_dunes_data::fields::Coord3D {
                x: 4600.0,
                y: 4600.0,
                z: 0.0
            }
        )
    );
    // `CRC::computeCRC` over the stored (still compressed) file bytes.
    assert_eq!(arctic_meta.crc, 0x4339_6dd8);
    assert_eq!(tansooo_meta.crc, 0x6314_f5fd);

    // There are no loose maps with a directory/leaf mismatch.
    let mut again = MapCache::new();
    assert_eq!(scan_user_maps(&root, &mut again).unwrap(), 2);
}

#[test]
fn arctic_map_ini_stops_at_the_first_unported_override() {
    let Some(root) = corpus() else {
        return;
    };
    let mut fs = FileSystem::open(&root, None).unwrap();
    fs.set_user_data_root(&root);
    let mut data = GameData::default();
    let key = find(
        &{
            let mut cache = MapCache::new();
            scan_user_maps(&root, &mut cache).unwrap();
            cache
        },
        "arctic arena",
    );
    let error = load_map_ini(&mut fs, &mut data, &key).unwrap_err();
    match error {
        MapIniError::Unsupported { what, line } => {
            assert!(what.contains("object overrides"), "{what}");
            assert_eq!(line, 28);
        }
        other => panic!("expected an unsupported stop, got {other:?}"),
    }
    // The Weather and WaterTransparency blocks before it were applied.
    assert!(data.water.weather.is_some());
    assert!(data.water.transparency.is_some());
}

#[test]
fn tansooo_has_no_map_ini_or_string_file() {
    let Some(root) = corpus() else {
        return;
    };
    let mut fs = FileSystem::open(&root, None).unwrap();
    fs.set_user_data_root(&root);
    let mut data = GameData::default();
    let key = b"userdata\\maps\\tansooo\\tansooo.map";
    let loaded = load_map_ini(&mut fs, &mut data, key).unwrap();
    assert_eq!(loaded, Default::default());
}

#[test]
fn supported_override_block_loads_and_map_str_is_an_explicit_stop() {
    let root = temp_root("supported");
    let mut fs = FileSystem::open(&root, None).unwrap();
    fs.set_user_data_root(&root);
    let map = b"userdata\\maps\\tiny\\tiny.map";
    std::fs::write(
        root.join("Maps").join("tiny").join("map.ini"),
        b"Weather\nSnowEnabled = yes\nEnd\n",
    )
    .unwrap();
    let mut data = GameData::default();
    let loaded = load_map_ini(&mut fs, &mut data, map).unwrap();
    assert!(loaded.map_ini);
    assert!(!loaded.solo_ini);
    assert!(data
        .water
        .weather
        .as_ref()
        .is_some_and(|weather| weather.snow_enabled));

    std::fs::remove_file(root.join("Maps").join("tiny").join("map.ini")).unwrap();
    std::fs::write(
        root.join("Maps").join("tiny").join("map.str"),
        b"Intro\nHello\nEnd\n",
    )
    .unwrap();
    let error = load_map_ini(&mut fs, &mut data, map).unwrap_err();
    match error {
        MapIniError::Unsupported { what, line } => {
            assert!(what.contains("map string file"), "{what}");
            assert_eq!(line, 0);
        }
        other => panic!("expected an unsupported stop, got {other:?}"),
    }
    let _ = temp_root("cleanup");
}
