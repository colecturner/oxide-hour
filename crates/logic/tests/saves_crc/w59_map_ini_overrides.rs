// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `INI_LOAD_CREATE_OVERRIDES` for the user map `[RANK] Arctic Arena ZH v1`
//! (`reference/ea-ThingFactory.cpp:169-196`, `:372-436`,
//! `reference/ea-INIWater.cpp:89-109`, `reference/ea-Snow.cpp:126-146`).
//! Skips when the replay corpus is not present.
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::map_ini::load_map_ini;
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

fn arctic_map_ini() -> Option<Vec<u8>> {
    let root = corpus()?;
    let path = root
        .join("Maps")
        .join("[RANK] Arctic Arena ZH v1")
        .join("map.ini");
    Some(std::fs::read(path).expect("the Arctic map.ini"))
}

fn load(data: &mut GameData, text: &str, load_type: LoadType) -> Result<(), (IniErrorKind, u32)> {
    data.load_ini(text.as_bytes(), load_type, None)
        .map_err(|error| (error.kind, error.line))
}

/// Templates the real map.ini overrides, with the modules it removes.
const BASE: &str = "\
FXList FX_ToppleTree
End
FXList FX_OptTreeBounce
End
Object Crane
  RadarPriority = UNIT
End
Object TreePine2
  RadarPriority = UNIT
  Behavior = DestroyDie ModuleTag_01
  End
  Draw = W3DDefaultDraw ModuleTag_02
  End
End
";

#[test]
fn arctic_map_ini_overrides_objects_and_settings() {
    let Some(map_ini) = arctic_map_ini() else {
        return;
    };
    let mut data = GameData::default();
    load(&mut data, BASE, LoadType::Overwrite).unwrap();
    let crane_master = data.things.find_index(b"Crane").unwrap();
    let tree_master = data.things.find_index(b"TreePine2").unwrap();
    data.load_ini(&map_ini, LoadType::CreateOverrides, None)
        .unwrap();

    // `Object Crane`: only the radar priority changes; everything else is a
    // copy of the master (`newOverride`).
    let crane = data.things.find_index(b"Crane").unwrap();
    assert_ne!(crane, crane_master);
    assert_eq!(data.things.resolve(crane_master), crane);
    assert!(data.things.templates[crane].is_override);
    assert_eq!(data.things.templates[crane_master].radar_priority, 3);
    assert_eq!(data.things.templates[crane].radar_priority, 1);
    assert_eq!(data.things.templates[crane].build_cost, 0);

    // `Object TreePine2`: RemoveModule drops ModuleTag_01, AddModule adds
    // the W3DTreeDraw with the map's values. The master keeps both modules.
    let tree = data.things.find_index(b"TreePine2").unwrap();
    assert_ne!(tree, tree_master);
    assert_eq!(data.things.templates[tree_master].behavior_modules.len(), 1);
    assert_eq!(data.things.templates[tree_master].draw_modules.len(), 1);
    let template = &data.things.templates[tree];
    assert!(template.behavior_modules.is_empty());
    // AddModule keeps the copied default draw module and appends the map's.
    assert_eq!(template.draw_modules.len(), 2);
    let nugget = template
        .draw_modules
        .iter()
        .find(|nugget| nugget.tag == b"ModuleTag_Lyo01")
        .expect("the map's tree draw module");
    assert_eq!(nugget.name, b"W3DTreeDraw");
    let ModuleData::W3DTreeDraw(draw) = &data.things.module_data[nugget.data].data else {
        panic!("the added module is not W3DTreeDraw");
    };
    assert_eq!(draw.model_name, b"PTPine01_hi");
    assert_eq!(draw.texture_name, b"ptpine01_s.tga");
    assert!(draw.do_topple);
    assert!(draw.do_shadow);
    assert!(draw.kill_when_toppled);
    assert_eq!(draw.sink_distance, 10.0);
    assert_eq!(draw.sink_frames, 150);
    assert_eq!(
        draw.topple_fx
            .and_then(|key| data.name_keys.key_to_name(key)),
        Some(b"FX_ToppleTree".as_slice())
    );
    assert_eq!(
        draw.bounce_fx
            .and_then(|key| data.name_keys.key_to_name(key)),
        Some(b"FX_OptTreeBounce".as_slice())
    );

    // `Weather`: the whole block is an override copy of the master setting,
    // parsed over.
    let weather = data.water.weather.as_ref().unwrap();
    assert_eq!(weather.snow_texture, b"exavalanchecloud1.dds");
    assert_eq!(weather.snow_box_dimensions, 100.0);
    assert_eq!(weather.snow_box_density, 0.2);
    assert_eq!(weather.snow_frequency_scale_x, 0.0533);
    assert_eq!(weather.snow_frequency_scale_y, 0.03);
    assert_eq!(weather.snow_amplitude, 4.0);
    assert_eq!(weather.snow_velocity, 1.0);
    assert_eq!(weather.snow_point_size, 0.2);
    assert_eq!(weather.snow_quad_size, 0.3);
    assert!(weather.use_point_sprites);
    assert!(weather.snow_enabled);
    // With no earlier Weather block, this one creates the master itself, so
    // the base has the map's values; the fields it omits are constructor
    // defaults.
    let weather_base = data.water.weather_base.as_ref().unwrap();
    assert!(weather_base.snow_enabled);
    assert_eq!(weather_base.snow_max_point_size, 64.0);

    // `WaterTransparency`: likewise an override copy.
    let transparency = data.water.transparency.as_ref().unwrap();
    assert_eq!(transparency.min_water_opacity, 1.0);
    assert_eq!(transparency.transparent_water_depth, 1.0);
    assert_eq!(transparency.standing_water_texture, b"tsnoiseurb.tga");
    let color = transparency.standing_water_color;
    assert_eq!(
        (color.red, color.green, color.blue),
        (200.0 / 255.0, 240.0 / 255.0, 1.0)
    );
    let radar = transparency.radar_color;
    assert_eq!(
        (radar.red, radar.green, radar.blue),
        (200.0 / 255.0, 240.0 / 255.0, 1.0)
    );
    assert_eq!(transparency.skybox_texture_n, b"TSMorningN.tga");
    assert!(!transparency.additive_blend);
    assert_eq!(
        data.water
            .transparency_base
            .as_ref()
            .unwrap()
            .transparent_water_depth,
        1.0
    );
}

#[test]
fn arctic_load_map_ini_passes_overrides_and_map_string_table() {
    let Some(root) = corpus() else {
        return;
    };
    let mut fs = FileSystem::open(&root, None).unwrap();
    fs.set_user_data_root(&root);
    let mut data = GameData::default();
    load(&mut data, BASE, LoadType::Overwrite).unwrap();
    let key = b"userdata\\maps\\[rank] arctic arena zh v1\\[rank] arctic arena zh v1.map";
    let loaded = load_map_ini(&mut fs, &mut data, key).unwrap();
    // The map's `map.str` is kept in the same call that loads `map.ini`
    // (`reference/ea-GameLogic.cpp:2443-2449`, `reference/ea-GameText.cpp:1129-1260`).
    assert!(loaded.map_ini);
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
    assert_eq!(data.things.find(b"Crane").unwrap().radar_priority, 1);
    assert!(data
        .things
        .find(b"TreePine2")
        .unwrap()
        .behavior_modules
        .is_empty());
}

#[test]
fn override_chains_and_setting_copies_follow_retail() {
    let mut data = GameData::default();
    load(
        &mut data,
        "\
Object O
  RadarPriority = UNIT
  BuildCost = 10
  Behavior = DestroyDie ModuleTag_01
  End
End
Weather
  SnowEnabled = yes
  SnowAmplitude = 5
End
WaterTransparency
  TransparentWaterDepth = 3
  StandingWaterTexture = base.tga
End
",
        LoadType::Overwrite,
    )
    .unwrap();

    // The second override copies the first override's final values.
    load(
        &mut data,
        "Object O\n  BuildCost = 20\nEnd\n",
        LoadType::CreateOverrides,
    )
    .unwrap();
    load(
        &mut data,
        "Object O\n  RadarPriority = NOT_ON_RADAR\nEnd\n",
        LoadType::CreateOverrides,
    )
    .unwrap();
    let o = data.things.find(b"O").unwrap();
    assert_eq!((o.build_cost, o.radar_priority), (20, 1));
    assert_eq!(o.behavior_modules.len(), 1);

    // RemoveModule and AddModule in an override.
    load(
        &mut data,
        "\
Object O
  RemoveModule ModuleTag_01
  AddModule
    Behavior = DestroyDie ModuleTag_New
    End
  End
End
",
        LoadType::CreateOverrides,
    )
    .unwrap();
    let o = data.things.find(b"O").unwrap();
    assert_eq!(o.behavior_modules.len(), 1);
    assert_eq!(o.behavior_modules[0].tag, b"ModuleTag_New");

    // A module outside AddModule/ReplaceModule is invalid in an override.
    assert_eq!(
        load(
            &mut data,
            "Object O\n  Behavior = DestroyDie ModuleTag_X\nEnd\n",
            LoadType::CreateOverrides
        ),
        Err((IniErrorKind::InvalidData, 2))
    );

    // A name the master files do not define becomes a new template marked as
    // an override.
    load(
        &mut data,
        "Object Fresh\n  BuildCost = 7\nEnd\n",
        LoadType::CreateOverrides,
    )
    .unwrap();
    let fresh = data.things.find(b"Fresh").unwrap();
    assert_eq!(fresh.build_cost, 7);
    assert!(fresh.is_override);

    // Weather and WaterTransparency overrides copy the master, not the
    // previous override: fields the new block omits revert to the master.
    load(
        &mut data,
        "Weather\n  SnowAmplitude = 9\nEnd\n",
        LoadType::CreateOverrides,
    )
    .unwrap();
    let weather = data.water.weather.as_ref().unwrap();
    assert!(weather.snow_enabled);
    assert_eq!(weather.snow_amplitude, 9.0);
    load(
        &mut data,
        "Weather\n  SnowEnabled = no\nEnd\n",
        LoadType::CreateOverrides,
    )
    .unwrap();
    let weather = data.water.weather.as_ref().unwrap();
    assert!(!weather.snow_enabled);
    assert_eq!(weather.snow_amplitude, 5.0);

    load(
        &mut data,
        "WaterTransparency\n  TransparentWaterDepth = 1\nEnd\n",
        LoadType::CreateOverrides,
    )
    .unwrap();
    load(
        &mut data,
        "WaterTransparency\n  RadarWaterColor = R:1 G:2 B:3\nEnd\n",
        LoadType::CreateOverrides,
    )
    .unwrap();
    let transparency = data.water.transparency.as_ref().unwrap();
    assert_eq!(transparency.transparent_water_depth, 3.0);
    assert_eq!(transparency.standing_water_texture, b"base.tga");
    assert_eq!(transparency.radar_color.red, 1.0 / 255.0);
}
