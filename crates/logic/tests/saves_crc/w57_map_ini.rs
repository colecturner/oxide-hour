// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MapCache::loadUserMaps` (`reference/ea-MapUtil.cpp:532-742`) and
//! `GameLogic::loadMapINI` (`reference/ea-GameLogic.cpp:2420-2448`) against
//! the retail replay corpus. Skips when the corpus is not present.
use oxide_hour_data::map_cache::{scan_user_maps, DisplayName, MapCache};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::{
    portable_map_path_to_real_map_path, replay_value_to_portable_map_path, FileSystem, USER_MAP_DIR,
};
use oxide_hour_logic::map_ini::load_map_ini;
use std::path::{Path, PathBuf};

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
            oxide_hour_data::fields::Coord3D {
                x: 0.0,
                y: 0.0,
                z: 0.0
            },
            oxide_hour_data::fields::Coord3D {
                x: 2200.0,
                y: 3000.0,
                z: 0.0
            }
        )
    );
    assert_eq!(
        tansooo_meta.extent,
        (
            oxide_hour_data::fields::Coord3D {
                x: 0.0,
                y: 0.0,
                z: 0.0
            },
            oxide_hour_data::fields::Coord3D {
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
fn arctic_map_ini_loads_overrides_and_map_string_table() {
    let Some(root) = corpus() else {
        return;
    };
    let mut fs = FileSystem::open(&root, None).unwrap();
    fs.set_user_data_root(&root);
    let mut data = GameData::default();
    // The masters the map overrides, as the stock INI files define them.
    data.load_ini(
        b"\
Weather
  SnowEnabled = no
  SnowMaxPointSize = 32
End
WaterTransparency
  TransparentWaterDepth = 3
End
Object Crane
  RadarPriority = UNIT
End
Object TreePine2
  Behavior = DestroyDie ModuleTag_01
  End
End
",
        LoadType::Overwrite,
        None,
    )
    .unwrap();
    let crane_master = data.things.find_index(b"Crane").unwrap();
    let tree_master = data.things.find_index(b"TreePine2").unwrap();
    let key = find(
        &{
            let mut cache = MapCache::new();
            scan_user_maps(&root, &mut cache).unwrap();
            cache
        },
        "arctic arena",
    );
    let loaded = load_map_ini(&mut fs, &mut data, &key).unwrap();
    // The map's own `map.str` is parsed into `LoadedMapIni.map_strings`,
    // which `GameText::fetch` consults after the CSF table
    // (`reference/ea-GameText.cpp:1129-1260`, `:1285-1290`).
    assert!(loaded.map_ini);
    assert!(!loaded.solo_ini);
    let map_str = loaded
        .map_strings
        .as_ref()
        .expect("the Arctic map.str was not parsed");
    assert_eq!(
        map_str.fetch(b"Intro - TKLyo & Domi").map(<[u16]>::to_vec),
        Some(
            "Arctic Arena, by DoMiNaToR & TKLyo"
                .encode_utf16()
                .collect()
        )
    );
    // The Weather and WaterTransparency overrides copied their masters and
    // were applied; fields the map omits keep the master values.
    let weather = data.water.weather.as_ref().unwrap();
    assert!(weather.snow_enabled);
    assert_eq!(weather.snow_max_point_size, 32.0);
    assert!(!data.water.weather_base.as_ref().unwrap().snow_enabled);
    let transparency = data.water.transparency.as_ref().unwrap();
    assert_eq!(transparency.transparent_water_depth, 1.0);
    assert_eq!(
        data.water
            .transparency_base
            .as_ref()
            .unwrap()
            .transparent_water_depth,
        3.0
    );
    // `Object Crane` overrides its master; `Object TreePine2` removes
    // ModuleTag_01 and adds the map's tree draw module.
    let crane = data.things.find_index(b"Crane").unwrap();
    assert_ne!(crane, crane_master);
    assert!(data.things.templates[crane].is_override);
    assert_eq!(data.things.templates[crane].radar_priority, 1);
    assert_eq!(data.things.templates[crane_master].radar_priority, 3);
    let tree = data.things.find_index(b"TreePine2").unwrap();
    assert_ne!(tree, tree_master);
    assert!(data.things.templates[tree].behavior_modules.is_empty());
    assert!(data.things.templates[tree]
        .draw_modules
        .iter()
        .any(|nugget| nugget.name == b"W3DTreeDraw" && nugget.tag == b"ModuleTag_Lyo01"));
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
fn supported_override_block_loads_and_map_str_table() {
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
        b"Intro\n\"Hello\"\nEnd\n",
    )
    .unwrap();
    let loaded = load_map_ini(&mut fs, &mut data, map).unwrap();
    assert!(!loaded.map_ini);
    let map_str = loaded.map_strings.as_ref().expect("map.str was not parsed");
    assert_eq!(
        map_str.fetch(b"intro").map(<[u16]>::to_vec),
        Some(String::from("Hello").encode_utf16().collect())
    );

    // Without a map.str the optional table is absent, not empty.
    std::fs::remove_file(root.join("Maps").join("tiny").join("map.str")).unwrap();
    let loaded = load_map_ini(&mut fs, &mut data, map).unwrap();
    assert_eq!(loaded.map_strings, None);
    let _ = temp_root("cleanup");
}
