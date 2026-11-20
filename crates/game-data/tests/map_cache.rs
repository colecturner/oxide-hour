use oxide_hour_data::fields::Coord3D;
use oxide_hour_data::map_cache::{quoted_printable_to_ascii, DisplayName};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

#[test]
fn quoted_printable_follows_the_original() {
    assert_eq!(
        quoted_printable_to_ascii(b"maps_5CAlpine_20Assault"),
        b"maps\\Alpine Assault"
    );
    // Other characters count as 0, and a zero byte ends it; one digit at
    // the end is a byte.
    assert!(quoted_printable_to_ascii(b"_zz_41").is_empty());
    assert_eq!(quoted_printable_to_ascii(b"a_g1b_4"), b"a\x01b\x04");
    // A lone `_` at the end ends it.
    assert_eq!(quoted_printable_to_ascii(b"ab_"), b"ab");
}

const CACHE: &str = "\
MapCache maps_5Ctournament_20desert_5Ctournament_20desert_2Emap
  fileSize = 123
  fileCRC = 3000000000
  timestampLo = -1
  timestampHi = 7
  isOfficial = yes
  isMultiplayer = yes
  extentMin = X:-10.00 Y:-20.00 Z:0.00
  extentMax = X:100.00 Y:200.00 Z:30.00
  numPlayers = 2
  nameLookupTag = MAP_3ATournament
  displayName = ignored
  Player_1_Start = X:1.00 Y:2.00 Z:3.00
  Player_2_Start = X:4.00 Y:5.00 Z:6.00
  Player_3_Start = X:7.00 Y:8.00 Z:9.00
  InitialCameraPosition = X:5.00 Y:5.00 Z:0.00
  supplyPosition = X:1.00 Y:1.00 Z:0.00
  supplyPosition = X:2.00 Y:2.00 Z:0.00
  techPosition = X:3.00 Y:3.00 Z:0.00
END
MapCache maps_5CEmpty_5C
  numPlayers = 1
END
MapCache Maps_5CAlone_5CAlone_2Emap
  numPlayers = 1
END
";

#[test]
fn map_cache_follows_the_original() {
    let mut data = GameData::default();
    load(&mut data, CACHE).unwrap();
    let cache = &data.map_cache;
    // The map with no display name is left out.
    let names: Vec<_> = cache.keys().map(|k| String::from_utf8_lossy(k)).collect();
    assert_eq!(
        names,
        [
            "maps\\alone\\alone.map",
            "maps\\tournament desert\\tournament desert.map"
        ]
    );
    let map = &cache[&b"maps\\tournament desert\\tournament desert.map"[..]];
    assert_eq!(
        map.display_name,
        DisplayName::Lookup(b"MAP:Tournament".to_vec())
    );
    assert_eq!((map.file_size, map.crc), (123, 3_000_000_000));
    assert_eq!(map.timestamp, (u32::MAX, 7));
    assert!(map.is_official && map.is_multiplayer);
    assert_eq!(
        map.extent.1,
        Coord3D {
            x: 100.0,
            y: 200.0,
            z: 30.0
        }
    );
    // Only the players' start positions are kept.
    let keys: Vec<_> = map
        .waypoints
        .keys()
        .map(|k| String::from_utf8_lossy(k))
        .collect();
    assert_eq!(
        keys,
        ["InitialCameraPosition", "Player_1_Start", "Player_2_Start"]
    );
    let xs: Vec<_> = map.supply_positions.iter().map(|p| p.x).collect();
    assert_eq!(xs, [1.0, 2.0]);
    assert_eq!(map.tech_positions.len(), 1);
    let alone = &cache[&b"maps\\alone\\alone.map"[..]];
    assert_eq!(
        alone.display_name,
        DisplayName::FileName(b"Alone.map".to_vec())
    );
    assert_eq!(alone.file_name, b"maps\\alone\\alone.map");

    // A map defined again is replaced.
    load(
        &mut data,
        "MapCache Maps_5CAlone_5CAlone_2Emap\n  numPlayers = 3\nEND\n",
    )
    .unwrap();
    assert_eq!(
        data.map_cache[&b"maps\\alone\\alone.map"[..]].num_players,
        3
    );
    let bad = "MapCache NoSlash\nEND\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::InvalidData, 2)));
    let bad = "MapCache a_5Cb\n  numPlayers = 9\nEND\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::InvalidData, 3)));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads `Maps\MapCache.ini` as `MapCache::loadStandardMaps` does. Reads only.
#[test]
fn parses_the_stock_map_cache() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut bytes = Vec::new();
    fs.copy(b"Maps\\MapCache.ini", &mut bytes).unwrap().unwrap();
    let mut data = GameData::default();
    data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    let cache = &data.map_cache;
    let multiplayer = cache.values().filter(|m| m.is_multiplayer).count();
    let official = cache.values().filter(|m| m.is_official).count();
    let tagged = cache
        .values()
        .filter(|m| matches!(m.display_name, DisplayName::Lookup(_)))
        .count();
    let starts: usize = cache.values().map(|m| m.waypoints.len() - 1).sum();
    let supplies: usize = cache.values().map(|m| m.supply_positions.len()).sum();
    let techs: usize = cache.values().map(|m| m.tech_positions.len()).sum();
    assert_eq!(
        (cache.len(), multiplayer, official, tagged),
        (150, 64, 150, 68)
    );
    assert_eq!((starts, supplies, techs), (333, 1610, 867));
    let alpine = &cache[&b"maps\\alpine assault\\alpine assault.map"[..]];
    assert_eq!(
        alpine.display_name,
        DisplayName::Lookup(b"MAP:AlpineAssault".to_vec())
    );
}
