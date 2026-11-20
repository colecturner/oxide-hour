use oxide_hour_data::ai_data::{AiData, BuildListInfo, MAX_AI_UPGRADES};
use oxide_hour_data::armor::{damage_type_from_name, DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::color::{make_color, RgbColor};
use oxide_hour_data::coverage::object_coverage;
use oxide_hour_data::crate_data::{CrateCreationEntry, CrateTemplate};
use oxide_hour_data::damage_fx::Dfx;
use oxide_hour_data::fields::{self, Coord2D, Coord3D, RandomVariable, UNIFORM};
use oxide_hour_data::fx_list::{FxNugget, SoundFx, TerrainScorchFx, ViewShakeFx};
use oxide_hour_data::locomotor::{LocomotorTemplate, BIGNUM};
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::multiplayer::OnlineChatColors;
use oxide_hour_data::ocl::{FireWeaponNugget, OclNugget, Payload};
use oxide_hour_data::science::SCIENCE_INVALID;
use oxide_hour_data::special_power::SpecialPowerTemplate;
use oxide_hour_data::thing::{ModuleParseMode, ThingTemplate, KIND_OF_NAMES};
use oxide_hour_data::upgrade::{UpgradeTemplate, UPGRADE_MAX_COUNT};
use oxide_hour_data::weapon::{WeaponTemplate, OBJECT_STATUS_NAMES, WEAPON_ANTI_AIRBORNE_VEHICLE};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType, XferCrc};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

const SCIENCES: &str = "\
; comment
Science SCIENCE_A
  SciencePurchasePointCost = 0
  IsGrantable = No
  DisplayName = SCIENCE:A
END

Science SCIENCE_B
  PrerequisiteSciences = SCIENCE_A
  SciencePurchasePointCost = 1
  DisplayName = SCIENCE:B
  Description = CONTROLBAR:B
End
Science SCIENCE_C
  PrerequisiteSciences = None
end
Science SCIENCE_D
  PrerequisiteSciences = SCIENCE_B SCIENCE_C SCIENCE_A
End
";

#[test]
fn sciences_key_names_in_order_and_compute_roots() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let sciences = &data.sciences.sciences;
    assert_eq!(sciences.len(), 4);
    let a = &sciences[0];
    assert_eq!(a.science, 1);
    assert!(!a.grantable);
    assert_eq!(a.name.as_deref(), Some(b"SCIENCE:A".as_slice()));
    assert_eq!(a.root_sciences, [1]);
    let b = &sciences[1];
    assert_eq!(
        (b.science, b.purchase_point_cost, b.grantable),
        (2, 1, true)
    );
    assert_eq!(b.prerequisite_sciences, [1]);
    assert_eq!(b.root_sciences, [1]);
    assert_eq!(b.description.as_deref(), Some(b"CONTROLBAR:B".as_slice()));
    assert!(sciences[2].prerequisite_sciences.is_empty());
    assert_eq!(sciences[2].root_sciences, [3]);
    assert_eq!(sciences[3].prerequisite_sciences, [2, 3, 1]);
    assert_eq!(sciences[3].root_sciences, [1, 3]);
    assert_eq!(data.name_keys.key_to_name(4), Some(b"SCIENCE_D".as_slice()));
    assert_ne!(sciences[0].science, SCIENCE_INVALID);
}

#[test]
fn map_ini_sciences_override_in_place_or_add() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let map_ini = "\
Science SCIENCE_C
  PrerequisiteSciences = SCIENCE_A
  SciencePurchasePointCost = 3
End
Science SCIENCE_E
  PrerequisiteSciences = SCIENCE_C
End
";
    data.load_ini(map_ini.as_bytes(), LoadType::CreateOverrides, None)
        .unwrap();
    let sciences = &data.sciences.sciences;
    assert_eq!(sciences.len(), 5);
    // The override starts as a copy of SCIENCE_C: its own root stays and
    // the new prerequisite's root joins it.
    let c = &sciences[2];
    assert_eq!(c.science, 3);
    assert_eq!(c.prerequisite_sciences, [1]);
    assert_eq!(c.purchase_point_cost, 3);
    assert_eq!(c.root_sciences, [3, 1]);
    // A new science is added after the others; its roots follow the
    // override's prerequisites.
    assert_eq!(sciences[4].science, 5);
    assert_eq!(sciences[4].root_sciences, [1]);
    // Startup loading still rejects a second definition.
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    assert_eq!(
        load(&mut data, "Science SCIENCE_C\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
}

#[test]
fn science_errors_follow_the_original() {
    let mut data = GameData::default();
    let duplicate = "Science S\nEnd\nScience S\nEnd\n";
    assert_eq!(
        load(&mut data, duplicate),
        Err((IniErrorKind::InvalidData, 3))
    );

    // An unknown prerequisite still allocates its name key first.
    let mut data = GameData::default();
    let unknown = "Science S\n  PrerequisiteSciences = MISSING\nEnd\n";
    assert_eq!(
        load(&mut data, unknown),
        Err((IniErrorKind::InvalidData, 2))
    );
    assert_eq!(data.name_keys.next_id(), 3);

    // A science cannot require itself: it is not yet known while parsing.
    let mut data = GameData::default();
    let own = "Science S\n  PrerequisiteSciences = S\nEnd\n";
    assert_eq!(load(&mut data, own), Err((IniErrorKind::InvalidData, 2)));

    let mut data = GameData::default();
    let field = "Science S\n  Prerequisitesciences = None\nEnd\n";
    assert_eq!(load(&mut data, field), Err((IniErrorKind::UnknownToken, 2)));
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "Science S\n  IsGrantable = 1\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "Science S\n  IsGrantable = YES\n"),
        Err((IniErrorKind::MissingEndToken, 3))
    );

    // A map's override of an unknown science adds it.
    let mut data = GameData::default();
    data.load_ini(b"Science S\nEnd\n", LoadType::CreateOverrides, None)
        .unwrap();
    assert_eq!(data.sciences.sciences.len(), 1);
}

#[test]
fn ranks_must_be_defined_in_order() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let ranks = "\
Rank 1
  RankName = RANK:1
  SkillPointsNeeded = 0
  SciencesGranted = SCIENCE_A SCIENCE_B
  SciencePurchasePointsGranted = 1
End
Rank 2
  SkillPointsNeeded = 200
  SciencesGranted = SCIENCE_C None SCIENCE_D
  SciencePurchasePointsGranted = -1
End
";
    load(&mut data, ranks).unwrap();
    let ranks = &data.ranks.ranks;
    assert_eq!(ranks.len(), 2);
    assert_eq!(ranks[0].name.as_deref(), Some(b"RANK:1".as_slice()));
    assert_eq!(ranks[0].sciences_granted, [1, 2]);
    assert_eq!(ranks[0].science_purchase_points_granted, 1);
    assert_eq!(ranks[1].skill_points_needed, 200);
    assert!(ranks[1].sciences_granted.is_empty());
    // %u wraps "-1"; the field is a signed Int.
    assert_eq!(ranks[1].science_purchase_points_granted, -1);

    assert_eq!(
        load(&mut data, "Rank 4\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        load(&mut data, "Rank x\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(load(&mut data, "Rank 3\nEnd\n"), Ok(()));
}

#[test]
fn armor_coefficients_are_percentages_and_redefinition_starts_over() {
    assert_eq!(DAMAGE_TYPE_NAMES.len(), 38);
    assert_eq!(damage_type_from_name(b"armor_piercing"), Some(2));
    assert_eq!(damage_type_from_name(b"FLESHY_SNIPER"), None);

    let mut data = GameData::default();
    let text = "\
Armor Tank
  Armor = Default 50%
  Armor = CRUSH 200%
  Armor = small_arms 12.5
End
Armor Infantry
  Armor = SNIPER 0%
End
";
    load(&mut data, text).unwrap();
    let tank = &data.armor.templates[&1];
    assert_eq!(tank.damage_coefficient[0], 0.5);
    assert_eq!(tank.damage_coefficient[1], 2.0);
    assert_eq!(tank.damage_coefficient[3], 0.125);
    assert_eq!(data.armor.templates[&2].damage_coefficient[8], 0.0);
    assert_eq!(data.armor.templates[&2].damage_coefficient[0], 1.0);

    load(&mut data, "Armor Tank\n  Armor = LASER 10%\nEnd\n").unwrap();
    let tank = &data.armor.templates[&1];
    assert_eq!(tank.damage_coefficient[0], 1.0);
    assert_eq!(tank.damage_coefficient[7], 10.0 * 0.01);

    let unknown = "Armor X\n  Armor = FLESHY_SNIPER 10%\nEnd\n";
    assert_eq!(
        load(&mut data, unknown),
        Err((IniErrorKind::InvalidData, 2))
    );
    let missing = "Armor X\n  Armor = LASER\nEnd\n";
    assert_eq!(
        load(&mut data, missing),
        Err((IniErrorKind::InvalidData, 2))
    );
}

#[test]
fn control_bar_resizer_reads_nothing() {
    let mut data = GameData::default();
    load(&mut data, "ControlBarResizer Name extra tokens\n").unwrap();
    let text = "ControlBarResizer Name\n  AltPosition = X:1 Y:2\nEnd\n";
    assert_eq!(load(&mut data, text).map_err(|e| e.1), Err(2));
}

#[test]
fn block_types_are_matched_case_sensitively() {
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "\n\narmor X\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 3))
    );
    assert_eq!(
        load(&mut data, "WebpageURL X\nEnd\n"),
        Err((IniErrorKind::NotPorted, 1))
    );
    // The particle systems are the client's: their blocks are read past.
    assert_eq!(
        load(
            &mut data,
            "ParticleSystem X\n  Priority = WEAPON_EXPLOSION\nEnd\n"
        ),
        Ok(())
    );
}

#[test]
fn loading_feeds_the_ini_crc_like_the_line_reader() {
    let mut crc = XferCrc::new();
    let mut data = GameData::default();
    data.load_ini(SCIENCES.as_bytes(), LoadType::Overwrite, Some(&mut crc))
        .unwrap();
    let mut whole = XferCrc::new();
    oxide_hour_formats::ini::crc_file(&mut whole, SCIENCES.as_bytes());
    assert_eq!(crc.crc(), whole.crc());
}

#[test]
fn multiplayer_settings_colors_and_money() {
    let mut data = GameData::default();
    assert_eq!(data.multiplayer.max_beacons_per_player, 3);
    let text = "\
MultiplayerSettings
  StartCountdownTimer = 5
  UseShroud = No
End
MultiplayerColor ColorGold
  RGBColor = R:221 G:226 B:13
  RGBNightColor = r:1 g:2 b:3
  TooltipName = Color:Gold
End
MultiplayerColor Color:Gold
  TooltipName = Renamed
End
MultiplayerColor Renamed
  RGBColor = R:0 G:0 B:255
End
MultiplayerStartingMoneyChoice
  Value = 5000
End
MultiplayerStartingMoneyChoice
  Value = 10000
  Default = Yes
End
OnlineChatColors
  Default = R:1 G:2 B:3
  MOTDHeading = R:1 G:2 B:3 A:4
End
";
    load(&mut data, text).unwrap();
    let settings = &data.multiplayer;
    assert_eq!(settings.start_countdown_timer_seconds, 5);
    assert!(!settings.shroud_in_multiplayer);
    assert!(settings.show_random_color);
    // Blocks are found by tooltip, not by block name.
    assert_eq!(settings.colors.len(), 1);
    let gold = &settings.colors[0];
    assert_eq!(gold.tooltip_name, b"Renamed");
    assert_eq!(gold.rgb.blue, 1.0);
    assert_eq!(gold.color, 0xFF00_00FF);
    assert_eq!(gold.color_night, 0xFF01_0203);
    assert_eq!(settings.starting_money, [5000, 10000]);
    assert_eq!(settings.default_starting_money, Some(10000));
    let mut expected = OnlineChatColors::default();
    expected.0[0] = make_color(1, 2, 3, 255);
    expected.0[26] = make_color(1, 2, 3, 4);
    assert_eq!(data.chat_colors, expected);

    for bad in [
        "MultiplayerColor X\n  RGBColor = R:256 G:0 B:0\nEnd\n",
        "MultiplayerColor X\n  RGBColor = G:0 R:0 B:0\nEnd\n",
        "MultiplayerColor X\n  RGBColor = R:0 G:0\nEnd\n",
        "OnlineChatColors\n  Game = R:0 G:0 B:0 X:0\nEnd\n",
        "OnlineChatColors\n  Game = R:-1 G:0 B:0\nEnd\n",
    ] {
        assert_eq!(
            load(&mut data, bad),
            Err((IniErrorKind::InvalidData, 2)),
            "{bad}"
        );
    }
}

#[test]
fn packed_colors_survive_the_float_round_trip() {
    for value in 0..=255u32 {
        let packed = (value << 16) | ((255 - value) << 8) | (value / 2);
        assert_eq!(RgbColor::from_int(packed).as_int(), packed, "{value}");
    }
}

#[test]
fn terrain_types_start_from_the_default_and_redefinitions_continue() {
    let mut data = GameData::default();
    let text = "\
Terrain First
  Texture = first.tga
End
Terrain DefaultTerrain
  Texture = NoTexture.tga
  BlendEdges = Yes
  Class = blend_edge
End
Terrain Grass
  Class = GRASS
End
Terrain Grass
  RestrictConstruction = Yes
End
";
    load(&mut data, text).unwrap();
    let terrain = &data.terrain;
    assert_eq!(terrain.types.len(), 3);
    let first = terrain.find(b"First").unwrap();
    assert_eq!((first.class, first.blend_edge_texture), (0, false));
    let grass = terrain.find(b"Grass").unwrap();
    assert_eq!(grass.texture, b"NoTexture.tga");
    assert!(grass.blend_edge_texture && grass.restrict_construction);
    assert_eq!(grass.class, 14);
    assert_eq!(terrain.find(b"DefaultTerrain").unwrap().class, 20);
    assert!(terrain.find(b"grass").is_none());
    let bad = "Terrain X\n  Class = MARS\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::InvalidData, 2)));
}

#[test]
fn roads_and_bridges_follow_the_original_defaults_and_numbering() {
    let mut data = GameData::default();
    let text = "\
Road DefaultRoad
  Texture = road.tga
  RoadWidth = 48.0
  RoadWidthInTexture = 0.8
End
Bridge DefaultBridge
  BridgeScale = 2.0
  BridgeModelName = model
  RadarColor = R:255 G:0 B:0
  DamagedToSound = Crack
  TransitionToFX = Transition:Damage ToState:RUBBLE EffectNum:1 FX:Boom
End
Road Dirt
  RoadWidth = 10
End
Bridge DefaultRoad
  TransitionToOCL = Transition:repair ToState:pristine EffectNum:3 OCL:Fix
  TowerObjectNameToLeft = Tower
  RepairedToSound = Fixed
End
";
    load(&mut data, text).unwrap();
    let roads = &data.roads;
    assert_eq!(roads.next_id, 5);
    let dirt = roads.find_road(b"Dirt").unwrap();
    assert_eq!((dirt.id, dirt.is_bridge), (3, false));
    assert_eq!(dirt.texture, b"road.tga");
    assert_eq!((dirt.road_width, dirt.road_width_in_texture), (10.0, 0.8));
    let default = roads.find_bridge(b"DefaultBridge").unwrap();
    assert_eq!(default.radar_color, RgbColor::from_int(0xFF0000));
    assert_eq!(default.damage_to_sound[1], b"Crack");
    assert_eq!(default.damage_to_fx[3][0], b"Boom");
    // A bridge may share a road's name; it inherits only the copied fields.
    let bridge = roads.find_bridge(b"DefaultRoad").unwrap();
    assert_eq!((bridge.id, bridge.is_bridge), (4, true));
    assert_eq!(
        (bridge.bridge_scale, bridge.bridge_model_name.as_slice()),
        (2.0, b"model".as_slice())
    );
    assert_eq!(bridge.radar_color, RgbColor::default());
    assert!(bridge.damage_to_sound[1].is_empty() && bridge.damage_to_fx[3][0].is_empty());
    assert_eq!(bridge.repaired_to_ocl[0][2], b"Fix");
    assert_eq!(bridge.repaired_to_sound[1], b"Fixed");
    assert_eq!(bridge.tower_object_name[2], b"Tower");

    assert_eq!(
        load(&mut data, "Road Dirt\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        load(&mut data, "Bridge DefaultBridge\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    for (index, bad) in [
        "Transition:Break ToState:RUBBLE EffectNum:1 FX:x",
        "Transition:Damage ToState:GONE EffectNum:1 FX:x",
        "Transition:Damage ToState:RUBBLE EffectNum:4 FX:x",
        "Transition:Damage ToState:RUBBLE EffectNum:0 FX:x",
        "Transition:Damage ToState:RUBBLE EffectNum:1 OCL:x",
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Bridge New{index}\n  TransitionToFX = {bad}\nEnd\n");
        assert_eq!(
            load(&mut data, &text),
            Err((IniErrorKind::InvalidData, 2)),
            "{bad}"
        );
    }
}

#[test]
fn player_templates_key_aliases_on_first_lookup() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let text = "\
PlayerTemplate FactionCivilian
  Side = Civilian
  StartMoney = 0
End
PlayerTemplate FactionAmerica
  Side = America
  DisplayName = INI:FactionAmerica
  StartMoney = -1
  PreferredColor = R:0 G:0 B:255
  StartingUnit9 = \"Dozer Unit\"
  IntrinsicSciences = SCIENCE_A SCIENCE_C
  ProductionCostChange = Tank 80%
  ProductionTimeChange = Tank -50%
  ProductionVeterancyLevel = Rifleman veteran
End
";
    load(&mut data, text).unwrap();
    // FactionCivilian is keyed, then the first lookup keys all 15 aliases.
    let civilian = data.name_keys.name_to_key(b"FactionCivilian");
    assert_eq!(civilian, 5);
    assert_eq!(data.name_keys.name_to_key(b"FactionAmerica"), 6);
    assert_eq!(data.name_keys.name_to_key(b"FactionGLAWarlordCommand"), 20);
    assert_eq!(data.name_keys.name_to_key(b"Tank"), 21);
    assert_eq!(data.name_keys.name_to_key(b"Rifleman"), 22);
    let templates = &data.player_templates.templates;
    assert_eq!(templates.len(), 2);
    let america = &templates[1];
    assert_eq!(
        (america.name_key, america.side.as_slice()),
        (6, b"America".as_slice())
    );
    assert_eq!(america.start_money, u32::MAX);
    assert_eq!(america.preferred_color.blue, 1.0);
    assert_eq!(america.starting_units[9], b"Dozer Unit");
    assert_eq!(america.intrinsic_sciences, [1, 3]);
    assert_eq!(america.production_cost_changes[&21], 80.0 * 0.01);
    assert_eq!(america.production_time_changes[&21], -0.5);
    assert_eq!(america.production_veterancy_levels[&22], 1);

    // A general's alias continues its faction's template and renames it.
    load(
        &mut data,
        "PlayerTemplate FactionAmericaAirForce\n  Side = USAF\nEnd\n",
    )
    .unwrap();
    let templates = &data.player_templates.templates;
    assert_eq!(templates.len(), 2);
    assert_eq!(
        (templates[1].name_key, templates[1].side.as_slice()),
        (10, b"USAF".as_slice())
    );
    assert_eq!(templates[1].starting_units[9], b"Dozer Unit");
    // Now FactionAmerica no longer finds it, so this adds a third template.
    load(&mut data, "PlayerTemplate FactionAmerica\nEnd\n").unwrap();
    assert_eq!(data.player_templates.templates.len(), 3);

    let bad = "PlayerTemplate New\n  ProductionVeterancyLevel = Tank ROOKIE\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::InvalidData, 2)));
    assert_eq!(data.player_templates.templates.len(), 3);
    let bad = "PlayerTemplate New\n  IntrinsicSciences = MISSING\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::InvalidData, 2)));
}

const FX_LISTS: &str = "\
FXList FX_A
  Sound
    Name = \"Big Boom\"
  End
  ParticleSystem
    Name = Smoke
    Count = 2
    Offset = X:1 Y:-2 Z:3.5
    Radius = 5 10
    Height = 10 10 constant
    RotateY = 90
    Ricochet = Yes
  End
  ViewShake
    Type = strong
  End
  TerrainScorch
    Type = RANDOM
    Radius = 12
  End
  LightPulse
    Color = R:255 G:128 B:0
    RadiusAsPercentOfObjectSize = 150%
    IncreaseTime = 1
    DecreaseTime = 100
  End
  Tracer
    Speed = 300
  End
  RayEffect
    Name = Ray
    SecondaryOffset = X:0 Y:0 Z:20
  End
End
FXList FX_B
  FXListAtBonePos
    FX = FX_A
    BoneName = Muzzle
    OrientToBone = No
  End
  FXListAtBonePos
    FX = FX_B
  End
  FXListAtBonePos
    FX = FX_Later
  End
  FXListAtBonePos
    FX = NONE
  End
End
FXList FX_A
  ViewShake
  End
End
";

#[test]
fn fx_lists_follow_the_original_defaults_units_and_lookups() {
    let mut data = GameData::default();
    load(&mut data, FX_LISTS).unwrap();
    let key = |data: &mut GameData, name: &[u8]| data.name_keys.name_to_key(name);
    assert_eq!(data.fx_lists.lists.len(), 2);
    // A redefinition starts over.
    let a = key(&mut data, b"FX_A");
    assert_eq!(
        data.fx_lists.lists[&a].nuggets,
        [FxNugget::ViewShake(ViewShakeFx { shake: 1 })]
    );
    // An undefined name is keyed anyway: FX_A, FX_B, FX_Later.
    assert_eq!(data.name_keys.next_id(), 4);
    let b = key(&mut data, b"FX_B");
    let fx: Vec<_> = data.fx_lists.lists[&b]
        .nuggets
        .iter()
        .map(|nugget| match nugget {
            FxNugget::FxListAtBonePos(bone) => bone.fx,
            other => panic!("{other:?}"),
        })
        .collect();
    // A list finds itself while it is being defined.
    assert_eq!(fx, [Some(a), Some(b), None, None]);
    let FxNugget::FxListAtBonePos(first) = &data.fx_lists.lists[&b].nuggets[0] else {
        unreachable!()
    };
    assert_eq!(
        (first.bone_name.as_slice(), first.orient_to_bone),
        (b"Muzzle".as_slice(), false)
    );

    let mut data = GameData::default();
    let first_list = FX_LISTS.split("FXList FX_B").next().unwrap();
    load(&mut data, first_list).unwrap();
    let a = key(&mut data, b"FX_A");
    let nuggets = &data.fx_lists.lists[&a].nuggets;
    assert_eq!(nuggets.len(), 7);
    assert_eq!(
        nuggets[0],
        FxNugget::Sound(SoundFx {
            sound_name: b"Big Boom".to_vec()
        })
    );
    let FxNugget::ParticleSystem(particles) = &nuggets[1] else {
        panic!("{:?}", nuggets[1])
    };
    assert_eq!(particles.count, 2);
    assert_eq!(
        particles.offset,
        Coord3D {
            x: 1.0,
            y: -2.0,
            z: 3.5
        }
    );
    assert_eq!(
        particles.radius,
        RandomVariable {
            low: 5.0,
            high: 10.0,
            distribution: UNIFORM
        }
    );
    assert_eq!(particles.height, RandomVariable::constant(10.0));
    assert_eq!(particles.delay, RandomVariable::constant(-1.0));
    assert_eq!(particles.rotate_y, 90.0 * (std::f32::consts::PI / 180.0));
    assert!(particles.ricochet && !particles.attach_to_object);
    assert_eq!(nuggets[2], FxNugget::ViewShake(ViewShakeFx { shake: 2 }));
    assert_eq!(
        nuggets[3],
        FxNugget::TerrainScorch(TerrainScorchFx {
            scorch: -1,
            radius: 12.0
        })
    );
    let FxNugget::LightPulse(pulse) = &nuggets[4] else {
        panic!("{:?}", nuggets[4])
    };
    assert_eq!(pulse.color, RgbColor::from_int(0xFF8000));
    assert_eq!(pulse.bounding_circle_pct, 1.5);
    // Milliseconds become whole frames, rounded up: 1 ms is 0.03 frames.
    assert_eq!((pulse.increase_frames, pulse.decrease_frames), (1, 3));
    let FxNugget::Tracer(tracer) = &nuggets[5] else {
        panic!("{:?}", nuggets[5])
    };
    assert_eq!(tracer.tracer_name, b"GenericTracer");
    assert_eq!(tracer.speed, 300.0 * (1.0 / 30.0));
    assert_eq!((tracer.length, tracer.probability), (10.0, 1.0));
    let FxNugget::RayEffect(ray) = &nuggets[6] else {
        panic!("{:?}", nuggets[6])
    };
    assert_eq!(ray.secondary_offset.z, 20.0);
    assert_eq!(ray.primary_offset, Coord3D::default());
}

#[test]
fn fx_list_errors_keep_the_nuggets_read_so_far() {
    for (text, kind, line) in [
        (
            "FXList X\n ViewShake\n  Type = WOBBLY\n End\nEnd\n",
            IniErrorKind::InvalidData,
            3,
        ),
        (
            "FXList X\n ViewShake\n End\n ParticleSystem\n  Radius = 1 2 SKEWED\n End\nEnd\n",
            IniErrorKind::InvalidData,
            5,
        ),
        (
            "FXList X\n ViewShake\n End\n ParticleSystem\n  Offset = X:1 Z:2 Y:3\n End\nEnd\n",
            IniErrorKind::InvalidData,
            5,
        ),
        (
            "FXList X\n ViewShake\n End\n Explosion\n End\nEnd\n",
            IniErrorKind::UnknownToken,
            4,
        ),
        (
            "FXList X\n ViewShake\n End\n LightPulse\n  IncreaseTime = soon\n End\nEnd\n",
            IniErrorKind::InvalidData,
            5,
        ),
    ] {
        let mut data = GameData::default();
        assert_eq!(load(&mut data, text), Err((kind, line)), "{text}");
        let x = data.name_keys.name_to_key(b"X");
        let nuggets = &data.fx_lists.lists[&x].nuggets;
        // Each case fails after one complete nugget (or inside the first).
        assert!(nuggets.len() <= 1, "{text}");
    }
}

#[test]
fn shared_field_constants_match_the_original_floats() {
    // The float nearest 3.14159265359.
    assert_eq!(fields::PI.to_bits(), 0x4049_0FDB);
    assert_eq!(fields::LOGICFRAMES_PER_MSEC_REAL, 0.03_f32);
    assert_eq!(fields::SECONDS_PER_LOGICFRAME_REAL, 1.0_f32 / 30.0);
}

const WEAPONS: &str = "\
FXList FX_Fire
End
Weapon Gun
  PrimaryDamage = 20.5
  DamageType = armor_piercing
  DeathType = BURNED
  DamageStatusType = FAERIE_FIRE
  WeaponSpeed = 600
  AcceptableAimDelta = 180
  DelayBetweenShots = 1
  ClipReloadTime = 1000
  ProjectileObject = none
  FireSound = GunShot
  FireSound = NoSound
  FireFX = FX_Fire
  VeterancyFireFX = HEROIC FX_Missing
  VeterancyFireOCL = ELITE OCL_Elite
  ProjectileExhaust = Smoke
  RadiusDamageAffects = SELF ENEMIES
  ProjectileCollidesWith = +WALLS -STRUCTURES
  AntiAirborneVehicle = Yes
  AntiGround = No
  AutoReloadsClip = return_to_base
  PreAttackType = PER_CLIP
  WeaponBonus = PLAYER_UPGRADE DAMAGE 125%
  WeaponBonus = HORDE RATE_OF_FIRE 150
  ScatterTarget = X: 0.5 Y:-1
  ScatterTarget = X:2 Y:3
  HistoricBonusWeapon = Gun
End
Weapon Cannon
  DelayBetweenShots = Min:100 Max:1000
  HistoricBonusWeapon = Later
  RadiusDamageAffects = NONE
End
Weapon Mortar
  DelayBetweenShots = Min:-100 Min:5
  HistoricBonusWeapon = NONE
  FireFX = None
End
";

#[test]
fn weapons_follow_the_original_defaults_units_and_lookups() {
    let mut data = GameData::default();
    load(&mut data, WEAPONS).unwrap();
    let weapons = &data.weapons.templates;
    assert_eq!(weapons.len(), 3);
    let gun = &weapons[0];
    assert_eq!(gun.name, b"Gun");
    assert_eq!(gun.primary_damage, 20.5);
    assert_eq!(
        gun.damage_type,
        damage_type_from_name(b"ARMOR_PIERCING").unwrap()
    );
    assert_eq!(DEATH_NAMES[gun.death_type], "BURNED");
    assert_eq!(OBJECT_STATUS_NAMES[gun.damage_status_type], "FAERIE_FIRE");
    assert_eq!(gun.weapon_speed, 600.0 * (1.0 / 30.0));
    assert_eq!(gun.aim_delta, fields::PI);
    // 1 ms rounds up to one frame; 1000 ms is 30 frames.
    assert_eq!(
        (gun.min_delay_between_shots, gun.max_delay_between_shots),
        (1, 1)
    );
    assert_eq!(gun.clip_reload_time, 30);
    assert!(gun.projectile_name.is_empty());
    assert_eq!(gun.fire_sound, b"GunShot");
    // FX_Fire, Gun, FX_Missing, then Cannon, Later and Mortar.
    let fire = data.name_keys.key_to_name(1).map(<[u8]>::to_vec);
    assert_eq!(fire.as_deref(), Some(b"FX_Fire".as_slice()));
    assert_eq!(gun.fire_fxs, [Some(1), Some(1), Some(1), None]);
    assert_eq!(
        data.name_keys.key_to_name(3),
        Some(b"FX_Missing".as_slice())
    );
    assert_eq!(gun.fire_ocl_names[2], b"OCL_Elite");
    assert!(gun.fire_ocl_names[1].is_empty());
    assert_eq!(
        gun.projectile_exhausts,
        [
            b"Smoke".to_vec(),
            b"Smoke".to_vec(),
            b"Smoke".to_vec(),
            b"Smoke".to_vec()
        ]
    );
    assert_eq!(gun.affects_mask, 0x01 | 0x04);
    assert_eq!(gun.collide_mask, 0x20);
    assert_eq!(gun.anti_mask, WEAPON_ANTI_AIRBORNE_VEHICLE);
    assert_eq!((gun.reload_type, gun.prefire_type), (2, 2));
    let bonus = gun.extra_bonus.as_ref().unwrap();
    assert_eq!(bonus[5][0], 1.25);
    assert_eq!(bonus[1][3], 1.5);
    assert_eq!(bonus[0], [1.0; 5]);
    assert_eq!(
        gun.scatter_targets,
        [Coord2D { x: 0.5, y: -1.0 }, Coord2D { x: 2.0, y: 3.0 }]
    );
    // A weapon finds itself while it is being defined.
    assert_eq!(gun.historic_bonus_weapon, Some(gun.name_key));

    let cannon = &weapons[1];
    assert_eq!(
        (
            cannon.min_delay_between_shots,
            cannon.max_delay_between_shots
        ),
        (3, 30)
    );
    assert_eq!(cannon.historic_bonus_weapon, None);
    assert_eq!(cannon.affects_mask, 0);
    assert_eq!(data.name_keys.key_to_name(5), Some(b"Later".as_slice()));
    let mortar = &weapons[2];
    // Anything but Max after the minimum repeats the minimum.
    assert_eq!(
        (
            mortar.min_delay_between_shots,
            mortar.max_delay_between_shots
        ),
        (-3, -3)
    );
    assert_eq!(mortar.historic_bonus_weapon, None);
    assert_eq!(mortar.fire_fxs, [None; 4]);
    assert_eq!(data.name_keys.next_id(), 7);

    let default = WeaponTemplate::default();
    assert_eq!(default.min_target_pitch, -fields::PI);
    assert_eq!(default.continuous_fire_one_shots_needed, i32::MAX);
    assert_eq!(
        (
            default.affects_mask,
            default.collide_mask,
            default.anti_mask
        ),
        (0x0E, 0x04, 0x02)
    );
}

#[test]
fn weapon_errors_and_redefinitions_follow_the_original() {
    for (text, kind, line) in [
        (
            "Weapon W\n  DelayBetweenShots =\nEnd\n",
            IniErrorKind::InvalidData,
            2,
        ),
        (
            "Weapon W\n  DelayBetweenShots = Min:5\nEnd\n",
            IniErrorKind::InvalidData,
            2,
        ),
        (
            "Weapon W\n  RadiusDamageAffects = SELF +ALLIES\nEnd\n",
            IniErrorKind::InvalidData,
            2,
        ),
        (
            "Weapon W\n  RadiusDamageAffects = +SELF NONE\nEnd\n",
            IniErrorKind::InvalidData,
            2,
        ),
        (
            "Weapon W\n  WeaponBonus = HORDE SPEED 10%\nEnd\n",
            IniErrorKind::InvalidData,
            2,
        ),
        (
            "Weapon W\n  VeterancyFireFX = ROOKIE FX\nEnd\n",
            IniErrorKind::InvalidData,
            2,
        ),
        (
            "Weapon W\n  ClipSize = 3\n  Range = 4\nEnd\n",
            IniErrorKind::UnknownToken,
            3,
        ),
        // A second definition returns at once; its fields are then read as
        // block types.
        (
            "Weapon W\nEnd\nWeapon W\n  ClipSize = 3\nEnd\n",
            IniErrorKind::UnknownToken,
            4,
        ),
    ] {
        let mut data = GameData::default();
        assert_eq!(load(&mut data, text), Err((kind, line)), "{text}");
        // The weapon is added before its fields, and kept when they fail.
        assert_eq!(data.weapons.templates.len(), 1, "{text}");
    }
    let mut data = GameData::default();
    load(&mut data, "Weapon W\n  ClipSize = 3\n  Range = 4\nEnd\n").unwrap_err();
    assert_eq!(data.weapons.templates[0].clip_size, 3);
    // A redefinition with an empty body is ignored, `End` included... as a
    // block type, `End` is unknown too.
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "Weapon W\nEnd\nWeapon W\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 4))
    );
}

const OCLS: &str = "\
FXList FX_Hit
End
Weapon Bomb
End
ObjectCreationList OCL_A
  CreateDebris
    ModelNames = M1 M2 M3 M4 M5
    Mass = 2.5
    Disposition = SEND_IT_FLYING floating
    SpinRate = 180
    ExtraFriction = 30
    AnimationSet = Fly Fall
    FXFinal = FX_Hit
    MinLODRequired = medium
    Shadow = SHADOW_VOLUME
    BounceSound = Clang
    BounceSound = NoSound
  End
  CreateObject
    ObjectNames = Crate
    Count = 3
    MinHealth = 50%
    MinLifetime = 1000
  End
  DeliverPayload
    Transport = Plane
    Payload = Bomblet 4
    Payload = Flare
    DropDelay = 100
    StrafingWeaponSlot = secondary
    VisiblePayloadWeaponTemplate = Bomb
    StrafeWeaponFX = FX_Missing
    FireWeapon = Yes
    DeliveryDecal
      Texture = Circle
      Style = SHADOW_ADDITIVE_DECAL
      OpacityMin = 25%
      Color = R:255 G:0 B:0 A:128
    End
    DeliveryDecalRadius = 50
  End
  FireWeapon
    Weapon = Bomb
  End
  ApplyRandomForce
    MinForcePitch = 45
  End
  Attack
    NumberOfShots = 3
    WeaponSlot = TERTIARY
  End
End
";

#[test]
fn ocls_follow_the_original_defaults_lookups_and_name_skipping() {
    let mut data = GameData::default();
    load(&mut data, OCLS).unwrap();
    let key = data.name_keys.name_to_key(b"OCL_A");
    let nuggets = &data.ocls.lists[&key].nuggets;
    assert_eq!(nuggets.len(), 6);
    let OclNugget::Create(debris) = &nuggets[0] else {
        panic!("{:?}", nuggets[0])
    };
    // Every other name is skipped, as in retail.
    assert_eq!(
        debris.names,
        [b"M1".to_vec(), b"M3".to_vec(), b"M5".to_vec()]
    );
    assert!(!debris.names_are_objects);
    assert_eq!(debris.mass, 2.5);
    assert_eq!(debris.disposition, 0x04 | 0x40);
    let per_frame = (1.0_f32 / 30.0) * (fields::PI / 180.0);
    assert_eq!(debris.spin_rate, 180.0 * per_frame);
    assert_eq!(debris.yaw_rate, -1.0);
    assert_eq!(debris.extra_friction, 30.0 * (1.0 / 30.0));
    assert_eq!(debris.anim_sets.len(), 1);
    assert_eq!(debris.anim_sets[0].flying, b"Fall");
    assert!(debris.anim_sets[0].final_.is_empty());
    // FX_Hit, Bomb, OCL_A, then FX_Missing.
    assert_eq!(debris.fx_final, Some(1));
    assert_eq!((debris.min_lod_required, debris.shadow_type), (1, 0x02));
    assert_eq!(debris.bounce_sound, b"Clang");
    let OclNugget::Create(object) = &nuggets[1] else {
        panic!("{:?}", nuggets[1])
    };
    assert!(object.names_are_objects);
    assert_eq!(object.names, [b"Crate".to_vec()]);
    assert_eq!(
        (
            object.debris_to_generate,
            object.min_health,
            object.max_health
        ),
        (3, 0.5, 1.0)
    );
    assert_eq!((object.min_frames, object.max_frames), (30, 0));
    assert_eq!(object.disposition, 0x02);
    let OclNugget::DeliverPayload(deliver) = &nuggets[2] else {
        panic!("{:?}", nuggets[2])
    };
    assert_eq!(deliver.transport_name, b"Plane");
    assert_eq!(
        deliver.payload,
        [
            Payload {
                name: b"Bomblet".to_vec(),
                count: 4
            },
            Payload {
                name: b"Flare".to_vec(),
                count: 1
            }
        ]
    );
    assert_eq!(
        (deliver.formation_size, deliver.formation_spacing),
        (1, 25.0)
    );
    assert!(deliver.start_at_preferred_height && deliver.data.fire_weapon);
    assert_eq!(deliver.data.drop_delay, 3);
    assert_eq!(deliver.data.strafing_weapon_slot, 1);
    assert_eq!(deliver.data.visible_payload_weapon_template, Some(2));
    assert_eq!(deliver.data.strafe_fx, None);
    assert_eq!(
        data.name_keys.key_to_name(4),
        Some(b"FX_Missing".as_slice())
    );
    let decal = &deliver.data.delivery_decal;
    assert_eq!(decal.name, b"Circle");
    assert_eq!(decal.shadow_type, 0x40);
    assert_eq!((decal.min_opacity, decal.max_opacity), (0.25, 1.0));
    assert_eq!(decal.color, make_color(255, 0, 0, 128));
    assert_eq!(decal.opacity_throb_time, 30);
    assert_eq!(deliver.data.delivery_decal_radius, 50.0);
    assert_eq!(
        nuggets[3],
        OclNugget::FireWeapon(FireWeaponNugget { weapon: Some(2) })
    );
    let OclNugget::ApplyRandomForce(force) = &nuggets[4] else {
        panic!("{:?}", nuggets[4])
    };
    assert_eq!(force.min_pitch, 45.0 * (fields::PI / 180.0));
    let OclNugget::Attack(attack) = &nuggets[5] else {
        panic!("{:?}", nuggets[5])
    };
    assert_eq!((attack.number_of_shots, attack.weapon_slot), (3, 2));
    assert_eq!(attack.delivery_decal.shadow_type, 0x20);
    assert_eq!(data.name_keys.next_id(), 5);
}

#[test]
fn ocl_errors_follow_the_original() {
    for (text, kind, line) in [
        (
            "ObjectCreationList X\n CreateDebris\n  Mass = 0\n End\nEnd\n",
            IniErrorKind::InvalidData,
            3,
        ),
        (
            "ObjectCreationList X\n CreateDebris\n  Disposition = SIDEWAYS\n End\nEnd\n",
            IniErrorKind::InvalidData,
            3,
        ),
        (
            "ObjectCreationList X\n CreateDebris\n  MinLODRequired = VeryHigh\n End\nEnd\n",
            IniErrorKind::InvalidData,
            3,
        ),
        (
            "ObjectCreationList X\n CreateObject\n  Mass = 1\n End\nEnd\n",
            IniErrorKind::UnknownToken,
            3,
        ),
        (
            "ObjectCreationList X\n DeliverPayload\n  Payload = A lots\n End\nEnd\n",
            IniErrorKind::InvalidData,
            3,
        ),
        (
            "ObjectCreationList X\n Attack\n  DeliveryDecal\n   Texture = T\n End\nEnd\n",
            IniErrorKind::MissingEndToken,
            7,
        ),
    ] {
        let mut data = GameData::default();
        assert_eq!(load(&mut data, text), Err((kind, line)), "{text}");
        let x = data.name_keys.name_to_key(b"X");
        // The decal's `End` is taken by the decal and the list's by the
        // attack, so only that case keeps a nugget.
        let kept = usize::from(kind == IniErrorKind::MissingEndToken);
        assert_eq!(data.ocls.lists[&x].nuggets.len(), kept, "{text}");
    }
}

#[test]
fn locomotors_follow_the_original_defaults_units_and_validation() {
    let mut data = GameData::default();
    let text = "\
Locomotor L
  Surfaces = GROUND RUBBLE
  Speed = 30
  TurnRate = 180
  Acceleration = 900
  Extra2DFriction = 60
  MaxThrustAngle = 90
  ZAxisBehavior = surface_relative_height
  Appearance = TREADS
  SlideIntoPlaceTime = 1000
End
Locomotor W
  Appearance = WINGS
  MinTurnSpeed = 0
End
Locomotor T
  Appearance = THRUST
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let get = |data: &mut GameData, name: &[u8]| {
        let key = data.name_keys.name_to_key(name);
        data.locomotors.templates[&key].clone()
    };
    let loco = get(&mut data, b"L");
    let expected = LocomotorTemplate {
        name: b"L".to_vec(),
        surfaces: 0b1_0001,
        max_speed: 1.0,
        max_speed_damaged: 1.0,
        max_turn_rate: 180.0 * (fields::SECONDS_PER_LOGICFRAME_REAL * fields::RADS_PER_DEGREE),
        max_turn_rate_damaged: 180.0
            * (fields::SECONDS_PER_LOGICFRAME_REAL * fields::RADS_PER_DEGREE),
        acceleration: 900.0
            * (fields::SECONDS_PER_LOGICFRAME_REAL * fields::SECONDS_PER_LOGICFRAME_REAL),
        acceleration_damaged: 900.0
            * (fields::SECONDS_PER_LOGICFRAME_REAL * fields::SECONDS_PER_LOGICFRAME_REAL),
        lift_damaged: 0.0,
        extra_2d_friction: 2.0,
        max_thrust_angle: 90.0 * fields::RADS_PER_DEGREE,
        behavior_z: 2,
        appearance: 2,
        ultra_accurate_slide_into_place_factor: 30.0,
        ..LocomotorTemplate::default()
    };
    assert_eq!(loco, expected);
    assert_eq!(
        (loco.braking, loco.min_turn_speed, loco.move_priority),
        (BIGNUM, BIGNUM, 1)
    );
    assert_eq!(loco.airborne_targeting_height, i32::MAX);
    // WINGS and THRUST heal the speeds they may not leave at zero.
    let wings = get(&mut data, b"W");
    assert_eq!((wings.min_speed, wings.min_turn_speed), (0.01, 0.01));
    let thrust = get(&mut data, b"T");
    assert_eq!(
        (thrust.max_speed, thrust.max_speed_damaged, thrust.min_speed),
        (0.01, 0.01, 0.01)
    );
    assert_eq!(data.name_keys.next_id(), 4);
}

#[test]
fn locomotor_errors_and_redefinitions_follow_the_original() {
    let mut data = GameData::default();
    // THRUST with lift fails in validate, after the block; a failed new
    // template is not stored, though its name is keyed.
    assert_eq!(
        load(
            &mut data,
            "Locomotor T\n  Appearance = THRUST\n  Lift = 10\nEnd\n"
        ),
        Err((IniErrorKind::InvalidData, 4))
    );
    assert_eq!(
        load(&mut data, "Locomotor U\n  Bogus = 1\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 2))
    );
    assert!(data.locomotors.templates.is_empty());
    assert_eq!(data.name_keys.next_id(), 3);

    // A redefinition reads over the stored template, which `validate`
    // already completed, so the damaged speed keeps its first value.
    let text = "Locomotor L\n  Speed = 30\nEnd\nLocomotor L\n  Speed = 60\nEnd\n";
    assert_eq!(load(&mut data, text), Ok(()));
    let key = data.name_keys.name_to_key(b"L");
    let loco = &data.locomotors.templates[&key];
    assert_eq!((loco.max_speed, loco.max_speed_damaged), (2.0, 1.0));
    // A failing redefinition keeps the fields read before the error.
    assert_eq!(
        load(&mut data, "Locomotor L\n  Speed = 90\n  Bogus = 1\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 3))
    );
    assert_eq!(
        data.locomotors.templates[&key].max_speed,
        fields::velocity_secs_to_frames(90.0)
    );
    // A map's override is what every locomotor reads (a `Locomotor`'s
    // template is a `LocomotorTemplateOverride`, read through its final
    // override): the stored template takes its values and keeps the rest.
    // A map's new name is stored.
    let mut before = data.locomotors.templates[&key].clone();
    assert_eq!(
        data.load_ini(
            b"Locomotor L\n  Speed = 10\nEnd\nLocomotor M\n  Speed = 30\nEnd\n",
            LoadType::CreateOverrides,
            None
        )
        .map_err(|error| error.kind),
        Ok(())
    );
    before.max_speed = fields::velocity_secs_to_frames(10.0);
    assert_eq!(data.locomotors.templates[&key], before);
    let m = data.name_keys.name_to_key(b"M");
    assert_eq!(data.locomotors.templates[&m].max_speed, 1.0);
    // The override is read as the template would be.
    assert_eq!(
        data.load_ini(
            b"Locomotor L\n  Bogus = 1\nEnd\n",
            LoadType::CreateOverrides,
            None
        )
        .map_err(|error| error.kind),
        Err(IniErrorKind::UnknownToken)
    );
}

#[test]
fn special_powers_follow_the_original_defaults_and_ids() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let next_key = data.name_keys.next_id();
    let text = "\
SpecialPower DefaultSpecialPower
  ReloadTime = 1000
End
SpecialPower P
  Enum = special_scud_storm
  RequiredScience = SCIENCE_A
  InitiateSound = Boom
  InitiateAtLocationSound = Boom2
  InitiateSound = NoSound
  AcademyClassify = ACT_SUPERPOWER
  ViewObjectDuration = 100
  DetectionTime = 1
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let default = data.special_powers.find(b"DefaultSpecialPower").unwrap();
    assert_eq!(
        *default,
        SpecialPowerTemplate {
            name: b"DefaultSpecialPower".to_vec(),
            id: 1,
            reload_time: 30,
            ..SpecialPowerTemplate::default()
        }
    );
    assert_eq!(
        (default.detection_time, default.required_science),
        (300, SCIENCE_INVALID)
    );
    let science = data.name_keys.name_to_key(b"SCIENCE_A");
    // Copied from DefaultSpecialPower, then read; `NoSound` keeps the sound.
    assert_eq!(
        *data.special_powers.find(b"P").unwrap(),
        SpecialPowerTemplate {
            name: b"P".to_vec(),
            id: 2,
            power_type: 15,
            reload_time: 30,
            required_science: science,
            initiate_sound: b"Boom".to_vec(),
            initiate_at_location_sound: b"Boom2".to_vec(),
            academy_classification: 2,
            view_object_duration: 3,
            detection_time: 1,
            ..SpecialPowerTemplate::default()
        }
    );
    assert_eq!(data.name_keys.next_id(), next_key);
}

#[test]
fn special_power_errors_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    load(&mut data, "SpecialPower P\nEnd\n").unwrap();
    // A name defined again fails before its block; names match with case.
    assert_eq!(
        load(&mut data, "SpecialPower P\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(load(&mut data, "SpecialPower p\nEnd\n"), Ok(()));
    // A failed block keeps the template and the fields read before it.
    assert_eq!(
        load(
            &mut data,
            "SpecialPower Q\n  ReloadTime = 2000\n  Enum = BOGUS\nEnd\n"
        ),
        Err((IniErrorKind::InvalidData, 3))
    );
    let q = data.special_powers.find(b"Q").unwrap();
    assert_eq!((q.id, q.reload_time), (3, 60));
    assert_eq!(
        load(
            &mut data,
            "SpecialPower R\n  RequiredScience = SCIENCE_Z\nEnd\n"
        ),
        Err((IniErrorKind::InvalidData, 2))
    );
    assert_eq!(data.special_powers.templates.len(), 4);
    assert_eq!(
        data.load_ini(b"SpecialPower S\nEnd\n", LoadType::CreateOverrides, None)
            .map_err(|error| error.kind),
        Ok(())
    );
    // A map's new power is stored as any other.
    assert_eq!(data.special_powers.templates.len(), 5);
}

#[test]
fn upgrade_center_init_makes_the_veterancy_upgrades_and_keys() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    let key = |data: &GameData, i: u32| data.name_keys.key_to_name(i).unwrap().to_vec();
    // `newUpgrade("")` keys DefaultUpgrade and the empty name before each
    // veterancy name.
    assert_eq!(data.name_keys.next_id(), 6);
    assert_eq!(key(&data, 1), b"DefaultUpgrade");
    assert_eq!(key(&data, 2), b"");
    assert_eq!(key(&data, 5), b"Upgrade_Veterancy_HEROIC");
    let elite = data
        .upgrades
        .find_veterancy(2, &mut data.name_keys)
        .unwrap();
    assert_eq!(
        *elite,
        UpgradeTemplate {
            upgrade_type: 1,
            name: b"Upgrade_Veterancy_ELITE".to_vec(),
            name_key: 4,
            mask_bit: 1,
            ..UpgradeTemplate::default()
        }
    );
    assert_eq!(data.upgrades.next_template_mask_bit, 3);
}

#[test]
fn upgrades_copy_the_default_and_follow_the_original() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    let text = "\
Upgrade DefaultUpgrade
  BuildTime = 5.0
  BuildCost = 500
  ButtonImage = SCTempDefaultInventory
End
Upgrade Upgrade_Radar
  DisplayName = UPGRADE:Radar
  Type = OBJECT
  ResearchSound = NoSound
  UnitSpecificSound = Ping
  AcademyClassify = ACT_UPGRADE_RADAR
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    // DefaultUpgrade was keyed by the init, so only Upgrade_Radar is new.
    assert_eq!(data.name_keys.next_id(), 7);
    let radar = data
        .upgrades
        .find(b"Upgrade_Radar", &mut data.name_keys)
        .unwrap();
    assert_eq!(
        *radar,
        UpgradeTemplate {
            upgrade_type: 1,
            name: b"Upgrade_Radar".to_vec(),
            name_key: 6,
            display_name_label: b"UPGRADE:Radar".to_vec(),
            build_time: 5.0,
            cost: 500,
            mask_bit: 4,
            unit_specific_sound: b"Ping".to_vec(),
            academy_classification: 1,
            button_image_name: b"SCTempDefaultInventory".to_vec(),
            ..UpgradeTemplate::default()
        }
    );
    // A name defined again is read into the same template and keeps its bit.
    load(&mut data, "Upgrade Upgrade_Radar\n  BuildCost = 1\nEnd\n").unwrap();
    let radar = data
        .upgrades
        .find(b"Upgrade_Radar", &mut data.name_keys)
        .unwrap();
    assert_eq!((radar.cost, radar.mask_bit, radar.build_time), (1, 4, 5.0));
    assert_eq!(data.upgrades.templates.len(), 5);
}

#[test]
fn upgrade_errors_follow_the_original() {
    let mut data = GameData::default();
    // A failed block keeps the template and the fields read before it.
    assert_eq!(
        load(
            &mut data,
            "Upgrade U\n  BuildCost = 7\n  Type = BOGUS\nEnd\n"
        ),
        Err((IniErrorKind::InvalidData, 3))
    );
    assert_eq!(
        data.upgrades.find(b"U", &mut data.name_keys).unwrap().cost,
        7
    );
    assert_eq!(
        load(&mut data, "Upgrade V\n  Bogus = 1\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 2))
    );
    // The mask has UPGRADE_MAX_COUNT bits; EA's bitset throws past them.
    let many: String = (data.upgrades.templates.len()..UPGRADE_MAX_COUNT)
        .map(|i| format!("Upgrade N{i}\nEnd\n"))
        .collect();
    assert_eq!(load(&mut data, &many), Ok(()));
    assert_eq!(
        load(&mut data, "Upgrade Last\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        data.load_ini(b"Upgrade U\nEnd\n", LoadType::CreateOverrides, None)
            .map_err(|error| error.kind),
        Ok(())
    );
    // A map's new upgrade still needs a free bit.
    assert_eq!(
        data.load_ini(b"Upgrade MapOnly\nEnd\n", LoadType::CreateOverrides, None)
            .map_err(|error| error.kind),
        Err(IniErrorKind::InvalidData)
    );
}

#[test]
fn ai_data_follows_the_original_defaults_and_lists() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let next_key = data.name_keys.next_id();
    let text = "\
AIData
  Wealthy = 7000
  ForceIdleMSEC = 67
  GuardEnemyScanRate = 500
  AttackUsesLineOfSight = No
  SideInfo America
    ResourceGatherersEasy = 3
    BaseDefenseStructure1 = AmericaPatriotBattery
    SkillSet1
      Science = SCIENCE_B
      Science = SCIENCE_A
      Science = SCIENCE_B
    End
  End
  SideInfo China
  End
  SideInfo America
    ResourceGatherersHard = 5
    SkillSet2
      Science = SCIENCE_B
    End
  End
  SkirmishBuildList America
    Structure AmericaCommandCenter
      Location = X:501.22 Y:546.25
      Rebuilds = -1
      Angle = -135.00
      InitiallyBuilt = Yes
    END
    Structure AmericaPowerPlant
      Name = Power
      RallyPointOffset = X:1 Y:2
      AutomaticallyBuild = No
    END
  End
  SkirmishBuildList China
  End
  SkirmishBuildList America
    Structure AmericaBarracks
    End
  End
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    // Sciences are keyed when named, and all were keyed already.
    assert_eq!(data.name_keys.next_id(), next_key);
    let ai = &data.ai_data;
    assert_eq!(
        *ai,
        AiData {
            resources_wealthy: 7000,
            force_idle_frames_count: 3,
            guard_enemy_scan_rate: 15,
            attack_uses_line_of_sight: false,
            side_info: ai.side_info.clone(),
            side_build_lists: ai.side_build_lists.clone(),
            ..AiData::default()
        }
    );
    assert_eq!(
        (
            AiData::default().guard_enemy_return_scan_rate,
            AiData::default().max_retaliate_distance
        ),
        (30, 210.0)
    );
    // A side named again is read into the same info; a science that cannot
    // be purchased is dropped.
    assert_eq!(ai.side_info.len(), 2);
    let america = ai.side_info(b"America").unwrap();
    assert_eq!((america.easy, america.normal, america.hard), (3, 1, 5));
    assert_eq!(america.base_defense_structure1, b"AmericaPatriotBattery");
    let b = data.sciences.sciences[1].science;
    assert_eq!(america.skill_sets[0], [b, b]);
    assert_eq!(america.skill_sets[1], [b]);
    assert!(america.skill_sets[2].is_empty());
    // A side's build list named again is replaced in its place.
    assert_eq!(ai.side_build_lists.len(), 2);
    assert_eq!(ai.side_build_lists[0].side, b"America");
    let america = ai.build_list(b"America").unwrap();
    assert_eq!(
        america.build_list,
        [BuildListInfo {
            template_name: b"AmericaBarracks".to_vec(),
            ..BuildListInfo::default()
        }]
    );
    load(
        &mut data,
        "AIData\n  SkirmishBuildList GLA\n    Structure A\n      Location = X:501.22 Y:546.25\n      Rebuilds = -1\n      Angle = -135.00\n      InitiallyBuilt = Yes\n    End\n    Structure B\n      Name = Power\n      RallyPointOffset = X:1 Y:2\n      AutomaticallyBuild = No\n    End\n  End\nEnd\n",
    )
    .unwrap();
    let gla = &data.ai_data.build_list(b"GLA").unwrap().build_list;
    assert_eq!(
        gla[0],
        BuildListInfo {
            template_name: b"A".to_vec(),
            location: Coord3D {
                x: 501.22,
                y: 546.25,
                z: 0.0
            },
            angle: -135.0 * fields::RADS_PER_DEGREE,
            is_initially_built: true,
            num_rebuilds: u32::MAX,
            ..BuildListInfo::default()
        }
    );
    assert_eq!(
        gla[1],
        BuildListInfo {
            building_name: b"Power".to_vec(),
            template_name: b"B".to_vec(),
            rally_point_offset: Coord2D { x: 1.0, y: 2.0 },
            automatically_build: false,
            ..BuildListInfo::default()
        }
    );
}

#[test]
fn ai_data_errors_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    // A full skill set ignores further lines without reading them.
    let sciences: String = (0..=MAX_AI_UPGRADES)
        .map(|_| "      Science = SCIENCE_B\n")
        .collect();
    let text = format!(
        "AIData\n  SideInfo S\n    SkillSet3\n{sciences}      Science = BOGUS\n    End\n  End\nEnd\n"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let side = data.ai_data.side_info(b"S").unwrap();
    assert_eq!(side.skill_sets[2].len(), MAX_AI_UPGRADES);
    // Naming a skill set empties it before it is read.
    assert_eq!(
        load(
            &mut data,
            "AIData\n  SideInfo S\n    ResourceGatherersEasy = 9\n    SkillSet3\n      Science = BOGUS\n    End\n  End\nEnd\n"
        ),
        Err((IniErrorKind::InvalidData, 5))
    );
    let side = data.ai_data.side_info(b"S").unwrap();
    assert_eq!((side.easy, side.skill_sets[2].len()), (9, 0));
    // A side info is kept when its block fails; a build list is not.
    assert_eq!(
        load(
            &mut data,
            "AIData\n  SideInfo T\n    Bogus = 1\n  End\nEnd\n"
        ),
        Err((IniErrorKind::UnknownToken, 3))
    );
    assert!(data.ai_data.side_info(b"T").is_some());
    assert_eq!(
        load(
            &mut data,
            "AIData\n  SkirmishBuildList T\n    Structure A\n    End\n    Structure B\n      Rebuilds = x\n    End\n  End\nEnd\n"
        ),
        Err((IniErrorKind::InvalidData, 6))
    );
    assert!(data.ai_data.build_list(b"T").is_none());
    assert_eq!(
        load(&mut data, "AIData\n  SideInfo\n  End\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
    // `INI_LOAD_CREATE_OVERRIDES` (a map.ini) links a new `TAiData` copy
    // ahead of the loaded one (`AI::newOverride`, `reference/ea-AI.cpp:383-410`).
    let before = data.ai_data_overrides.len();
    assert_eq!(
        data.load_ini(b"AIData\nEnd\n", LoadType::CreateOverrides, None)
            .map_err(|error| error.kind),
        Ok(())
    );
    assert_eq!(data.ai_data_overrides.len(), before + 1);
}

#[test]
fn crates_copy_the_default_and_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    let next_key = data.name_keys.next_id();
    let text = "\
CrateData DefaultCrate
  CreationChance = 0.5
  OwnedByMaker = Yes
End
CrateData C
  KilledByType = INFANTRY VEHICLE
  KillerScience = SCIENCE_C
  VeterancyLevel = ELITE
  CrateObject = SmallCrate .75
  CrateObject = 100DollarCrate 25%
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    // Crate names are not keyed; the killer science was keyed already.
    assert_eq!(data.name_keys.next_id(), next_key);
    let default = data.crates.find(b"DefaultCrate").unwrap();
    assert_eq!(
        (default.veterancy_level, default.killer_science),
        (None, SCIENCE_INVALID)
    );
    let kind_of =
        |name: &str| 1u128 << KIND_OF_NAMES.iter().position(|kind| *kind == name).unwrap();
    assert_eq!(
        *data.crates.find(b"C").unwrap(),
        CrateTemplate {
            name: b"C".to_vec(),
            creation_chance: 0.5,
            veterancy_level: Some(2),
            killed_by_type_kind_of: kind_of("INFANTRY") | kind_of("VEHICLE"),
            killer_science: data.sciences.sciences[2].science,
            possible_crates: vec![
                CrateCreationEntry {
                    crate_name: b"SmallCrate".to_vec(),
                    crate_chance: 0.75
                },
                CrateCreationEntry {
                    crate_name: b"100DollarCrate".to_vec(),
                    crate_chance: 25.0
                },
            ],
            is_owned_by_maker: true,
        }
    );
    // A name defined again is read into the same template, keeping its
    // crate objects; names match with case.
    load(
        &mut data,
        "CrateData C\n  CrateObject = Big 1\nEnd\nCrateData c\nEnd\n",
    )
    .unwrap();
    assert_eq!(data.crates.find(b"C").unwrap().possible_crates.len(), 3);
    assert_eq!(data.crates.templates.len(), 3);
}

#[test]
fn crate_errors_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, SCIENCES).unwrap();
    // A failed block keeps the template and the fields read before it.
    assert_eq!(
        load(
            &mut data,
            "CrateData C\n  CreationChance = 1\n  CrateObject = A x\nEnd\n"
        ),
        Err((IniErrorKind::InvalidData, 3))
    );
    assert_eq!(data.crates.find(b"C").unwrap().creation_chance, 1.0);
    for line in [
        "  CrateObject = A",
        "  KillerScience = SCIENCE_Z",
        "  VeterancyLevel = REGULAR2",
    ] {
        assert_eq!(
            load(&mut data, &format!("CrateData D\n{line}\nEnd\n")),
            Err((IniErrorKind::InvalidData, 2)),
            "{line}"
        );
    }
    assert_eq!(
        load(&mut data, "CrateData\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        data.load_ini(b"CrateData E\nEnd\n", LoadType::CreateOverrides, None)
            .map_err(|error| error.kind),
        Ok(())
    );
    assert!(data.crates.find(b"E").is_some());
}

#[test]
fn damage_fxs_follow_the_original_targets_and_lookups() {
    let mut data = GameData::default();
    let text = "\
FXList FX_A
End
DamageFX D
  AmountForMajorFX = Default 10
  MajorFX = Default FX_A
  MinorFX = flame FX_Missing
  ThrottleTime = EXPLOSION 100
  VeterancyMajorFX = HEROIC Default None
  VeterancyThrottleTime = elite FLAME 1
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let fx_a = data.name_keys.name_to_key(b"FX_A");
    let d = data.name_keys.name_to_key(b"D");
    // FX_Missing is keyed although no list has it: three keys from 1.
    assert_eq!(data.name_keys.next_id(), 4);
    let flame = damage_type_from_name(b"FLAME").unwrap();
    let explosion = damage_type_from_name(b"EXPLOSION").unwrap();
    let damage_fx = &data.damage_fxs.damage_fxs[&d];
    for (damage_type, levels) in damage_fx.dfx.iter().enumerate() {
        for (level, dfx) in levels.iter().enumerate() {
            let throttle_time = match (damage_type, level) {
                (t, 2) if t == flame => 1,
                (t, _) if t == explosion => 3,
                _ => 0,
            };
            let expected = Dfx {
                amount_for_major_fx: 10.0,
                major_fx: (level != 3).then_some(fx_a),
                minor_fx: None,
                throttle_time,
            };
            assert_eq!(*dfx, expected, "{damage_type} {level}");
        }
    }
}

#[test]
fn damage_fx_errors_and_redefinitions_follow_the_original() {
    let mut data = GameData::default();
    for (line, kind) in [
        ("MajorFX = BOGUS None", IniErrorKind::InvalidData),
        (
            "VeterancyMinorFX = ROOKIE Default None",
            IniErrorKind::InvalidData,
        ),
        ("AmountForMajorFX = Default", IniErrorKind::InvalidData),
        ("Bogus = 1", IniErrorKind::UnknownToken),
    ] {
        let text = format!("DamageFX D\n  AmountForMajorFX = FLAME 5\n  {line}\nEnd\n");
        assert_eq!(load(&mut data, &text), Err((kind, 3)), "{line}");
    }
    // The failed blocks keep their first line.
    let d = data.name_keys.name_to_key(b"D");
    let flame = damage_type_from_name(b"FLAME").unwrap();
    assert_eq!(
        data.damage_fxs.damage_fxs[&d].dfx[flame][0].amount_for_major_fx,
        5.0
    );
    // Defining it again clears it, map overrides included.
    assert_eq!(
        data.load_ini(b"DamageFX D\nEnd\n", LoadType::CreateOverrides, None)
            .map_err(|error| error.kind),
        Ok(())
    );
    assert_eq!(
        data.damage_fxs.damage_fxs[&d].dfx[flame][0].amount_for_major_fx,
        0.0
    );
}

const DEFAULT_OBJECT: &str = "\
Armor NoArmor
End
Object DefaultThingTemplate
  ArmorSet
    Armor = NoArmor
  End
  WeaponSet
    Weapon = PRIMARY None
  End
  Body = InactiveBody ModuleTag_Body
  End
  Behavior = DestroyDie ModuleTag_Die
    DeathTypes = NONE +CRUSHED
  End
  Draw = W3DDefaultDraw ModuleTag_Draw
  End
  InheritableModule
    Behavior = AutoHealBehavior ModuleTag_DefaultAutoHealBehavior
      HealingAmount = 10
    End
  End
  OverrideableByLikeKind
    Behavior = StealthUpdate ModuleTag_DefaultStealthUpdate
    End
  End
End
";

fn tags(template: &ThingTemplate) -> Vec<String> {
    let lists = [
        &template.behavior_modules,
        &template.draw_modules,
        &template.client_update_modules,
    ];
    lists
        .into_iter()
        .flatten()
        .map(|nugget| String::from_utf8_lossy(&nugget.tag).into_owned())
        .collect()
}

#[test]
fn objects_copy_the_default_and_follow_the_module_rules() {
    let mut data = GameData::default();
    let text = "\
Object Plain
  Geometry = BOX
End
Object Tank
  KindOf = VEHICLE
  Behavior = StealthUpdate MyStealth
  End
  ArmorSet
    Conditions = VETERAN
    Armor = NoArmor
    DamageFX = Missing
  End
End
Object Soldier
  KindOf = INFANTRY
  IsTrainable = Yes
  Behavior = StealthUpdate ModuleTag_Other
  End
End
Object Spy
  KindOf = INFANTRY
  Body = InactiveBody NewBody
  End
  Behavior = DestroyDie ModuleTag_Die2
  End
  AddModule
    Draw = W3DDebrisDraw Debris
    End
  End
  RemoveModule ModuleTag_DefaultStealthUpdate
  ReplaceModule ModuleTag_Die2
    Behavior = DestroyDie ModuleTag_Die3
    End
  End
  MaxSimultaneousOfType = DeterminedBySuperweaponRestriction
  MaxSimultaneousLinkKey = LinkKey
  UnitSpecificSounds
    Voice = First
    Voice = Second
  End
  VoiceMove = NoSound
  VoiceAttack = Attack
  BuildVariations = Plain Tank
  Prerequisites
    Object = Plain Tank
    Object = Soldier
  End
End
ObjectReskin Reskin Spy
  Geometry = CYLINDER
  GeometryIsSmall = Yes
End
";
    load(&mut data, DEFAULT_OBJECT).unwrap();
    assert_eq!(load(&mut data, text), Ok(()));
    let things = &data.things;
    let default = things.find(b"DefaultThingTemplate").unwrap();
    assert_eq!(default.template_id, 1);
    assert_eq!(
        tags(default),
        [
            "ModuleTag_Body",
            "ModuleTag_Die",
            "ModuleTag_DefaultAutoHealBehavior",
            "ModuleTag_DefaultStealthUpdate",
            "ModuleTag_Draw"
        ]
    );
    assert!(default.behavior_modules[2].inheritable);
    assert!(default.behavior_modules[3].overrideable_by_like_kind);
    let ModuleData::Die(die) = &things.module_data[default.behavior_modules[1].data].data else {
        panic!("not die data");
    };
    let crushed = DEATH_NAMES
        .iter()
        .position(|name| *name == "CRUSHED")
        .unwrap();
    assert_eq!(die.die_mux.death_types, 1 << crushed);
    assert_eq!(default.shadow_texture, b"shadow");

    // An untouched copy keeps every module, marked as copied.
    let plain = things.find(b"Plain").unwrap();
    assert_eq!(plain.template_id, 2);
    assert_eq!(tags(plain), tags(default));
    assert!(plain.behavior_modules.iter().all(|m| m.copied_from_default));
    assert!(plain.armor_copied_from_default && plain.weapons_copied_from_default);
    assert_eq!(plain.armor_sets, default.armor_sets);
    // The default's texture was filled in by its validation, so a box
    // copy keeps "shadow".
    assert_eq!(plain.shadow_texture, b"shadow");
    assert_eq!(
        (
            plain.build_time,
            plain.crushable_level,
            plain.occlusion_delay
        ),
        (1.0, 255, 90)
    );

    // An update module drops the copied auto-heal of an untrainable
    // template, and the copied stealth when it is a stealth module too.
    let tank = things.find(b"Tank").unwrap();
    assert_eq!(
        tags(tank),
        [
            "ModuleTag_Body",
            "ModuleTag_Die",
            "MyStealth",
            "ModuleTag_Draw"
        ]
    );
    assert!(!tank.armor_copied_from_default);
    assert_eq!(tank.armor_sets.len(), 1);
    // A damage FX name is keyed although none is defined.
    assert_eq!(tank.armor_sets[0].damage_fx, None);
    let soldier = things.find(b"Soldier").unwrap();
    assert_eq!(
        tags(soldier),
        [
            "ModuleTag_Body",
            "ModuleTag_Die",
            "ModuleTag_DefaultAutoHealBehavior",
            "ModuleTag_Other",
            "ModuleTag_Draw"
        ]
    );

    let spy = things.find(b"Spy").unwrap();
    assert_eq!(
        tags(spy),
        [
            "ModuleTag_DefaultAutoHealBehavior",
            "NewBody",
            "ModuleTag_Die3",
            "Debris"
        ]
    );
    assert!(spy.max_simultaneous_determined_by_superweapon_restriction);
    assert_eq!(spy.per_unit_sounds[b"Voice".as_slice()], b"First");
    assert_eq!(spy.audio[2], None);
    assert_eq!(spy.audio[3].as_deref(), Some(b"Attack".as_slice()));
    assert_eq!(spy.build_variations, [b"Plain".to_vec(), b"Tank".to_vec()]);
    assert_eq!(spy.prerequisites.len(), 2);
    assert_eq!(spy.prerequisites[0].units.len(), 2);
    assert_eq!(spy.module_parse_mode, ModuleParseMode::Normal);

    // A reskin copies its source but keeps its own name and ID.
    let reskin = things.find(b"Reskin").unwrap();
    assert_eq!(reskin.template_id, 6);
    assert_eq!(reskin.reskinned_from.as_deref(), Some(b"Spy".as_slice()));
    assert_eq!(tags(reskin), tags(spy));
    assert!(reskin.geometry.is_small);
    assert_eq!(reskin.geometry.geometry_type, 1);

    // Keys: NoArmor, then the tags as each module block ends (Missing and
    // LinkKey among them); template names are not keyed.
    let next = data.name_keys.next_id();
    let missing = data.name_keys.name_to_key(b"Missing");
    let link = data.name_keys.name_to_key(b"LinkKey");
    assert_eq!(next, 15);
    assert_eq!(
        data.things.find(b"Spy").unwrap().max_simultaneous_link_key,
        link
    );
    assert!(missing < link);
    assert_eq!(data.name_keys.next_id(), 15);
}

#[test]
fn object_errors_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, DEFAULT_OBJECT).unwrap();
    for (i, (line, kind)) in [
        ("Body = DestroyDie X\n  End", IniErrorKind::InvalidData),
        (
            "Behavior = InactiveBody X\n  End",
            IniErrorKind::InvalidData,
        ),
        ("Behavior = Bogus X\n  End", IniErrorKind::InvalidData),
        ("Behavior = DestroyDie\n  End", IniErrorKind::InvalidData),
        (
            "Behavior = CheckpointUpdate X\n    Bogus = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Draw = W3DDefaultDraw X\n    Bogus = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
        ("RemoveModule Missing", IniErrorKind::InvalidData),
        (
            "ReplaceModule ModuleTag_Die\n    Behavior = DestroyDie ModuleTag_Die\n    End\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "ReplaceModule ModuleTag_Die\n    Behavior = StealthUpdate New\n    End\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "AddModule\n    AddModule\n    End\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Locomotor = SET_NORMAL BasicHumanLocomotor",
            IniErrorKind::InvalidData,
        ),
        ("MaxSimultaneousOfType = 65536", IniErrorKind::InvalidData),
        ("BuildCost = -1", IniErrorKind::InvalidData),
        ("Shadow = BOGUS", IniErrorKind::InvalidData),
        (
            "Prerequisites\n    Science = SCIENCE_Z\n  End",
            IniErrorKind::InvalidData,
        ),
        ("VoiceSurrender = X", IniErrorKind::UnknownToken),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object O{i}\n  BuildCost = 7\n  {line}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{line}");
    }
    // A failed block keeps its template as read so far.
    let o = data.things.find(b"O0").unwrap();
    assert_eq!((o.template_id, o.build_cost), (2, 7));
    // A failure inside AddModule leaves the mode set, so the next block
    // finds itself nested.
    assert_eq!(
        load(
            &mut data,
            "Object M\n  AddModule\n    Bogus = 1\n  End\nEnd\n"
        ),
        Err((IniErrorKind::UnknownToken, 3))
    );
    assert_eq!(
        load(&mut data, "Object M\n  AddModule\n  End\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
    // A reskin's source must exist; the reskin is created first anyway.
    assert_eq!(
        load(&mut data, "ObjectReskin R Missing\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert!(data.things.find(b"R").is_some());
    assert_eq!(
        load(&mut data, "ObjectReskin R O0\n  BuildCost = 1\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 2))
    );
    // Names match with case.
    assert_eq!(load(&mut data, "Object o\nEnd\n"), Ok(()));
    assert_eq!(data.things.find(b"o").unwrap().template_id, 20);
    // An override of an existing name copies the master, links the copy
    // after it, and lookups see the chain end; the master keeps its values.
    let master = data.things.find_index(b"O0").unwrap();
    let master_id = data.things.templates[master].template_id;
    assert_eq!(
        data.load_ini(
            b"Object O0\n  BuildCost = 9\nEnd\n",
            LoadType::CreateOverrides,
            None
        )
        .map_err(|error| error.kind),
        Ok(())
    );
    let overridden = data.things.find_index(b"O0").unwrap();
    assert_ne!(overridden, master);
    assert!(data.things.templates[overridden].is_override);
    assert_eq!(data.things.templates[overridden].template_id, master_id);
    assert_eq!(data.things.templates[master].build_cost, 7);
    assert_eq!(data.things.templates[overridden].build_cost, 9);
    // A name no master file defines is created and marked as an override.
    assert_eq!(
        data.load_ini(b"Object O\nEnd\n", LoadType::CreateOverrides, None)
            .map_err(|error| error.kind),
        Ok(())
    );
    let created = data.things.find(b"O").unwrap();
    assert!(created.is_override);
    assert_eq!(created.template_id, 21);
}

#[test]
fn game_data_follows_the_original() {
    let mut data = GameData::default();
    let global = &data.global_data;
    assert_eq!(global.terrain_lod, 8);
    assert_eq!(global.time_of_day, 2);
    assert_eq!(global.default_starting_cash, 0);
    assert_eq!(global.terrain_lighting[2][0].light_pos.z, -1.0);
    assert_eq!(global.health_bonus, [1.0; 4]);
    assert_eq!(global.shell_map_name, b"Maps\\ShellMap1\\ShellMap1.map");
    let text = "\
GameData
  TerrainLOD = DISABLE
  WaterPositionX = 12.5
  MaxCameraHeight = 300
  TerrainLightingAfternoonAmbient = R:255 G:0 B:51
  HealthBonus_Veteran = 120%
  WeaponBonus = HORDE RATE_OF_FIRE 150%
  WeaponBonus = HORDE DAMAGE 110%
  StandardPublicBone = FIREPOINT01
  StandardPublicBone = MUZZLE01
  DefaultStartingCash = 10000
  ShroudAlpha = 255
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let global = &data.global_data;
    assert_eq!(global.terrain_lod, 9);
    assert_eq!(global.water_position_x, 12.5);
    assert_eq!(global.max_camera_height, 300.0);
    let ambient = global.terrain_lighting[2][0].ambient;
    assert_eq!((ambient.red, ambient.green, ambient.blue), (1.0, 0.0, 0.2));
    assert_eq!(global.health_bonus[1], 120.0 * 0.01);
    assert_eq!(global.weapon_bonus_set[1], [1.1, 1.0, 1.0, 1.5, 1.0]);
    assert_eq!(global.weapon_bonus_set[0], [1.0; 5]);
    assert_eq!(
        global.standard_public_bones,
        [b"FIREPOINT01".to_vec(), b"MUZZLE01".to_vec()]
    );
    assert_eq!(global.default_starting_cash, 10000);
    assert_eq!(global.shroud_alpha, 255);
    // A second block keeps what the first set and appends further bones.
    assert_eq!(
        load(&mut data, "GameData\n  StandardPublicBone = TURRET\nEnd\n"),
        Ok(())
    );
    assert_eq!(data.global_data.standard_public_bones.len(), 3);
    assert_eq!(data.global_data.terrain_lod, 9);
    // Bytes are 0 to 255.
    assert_eq!(
        load(&mut data, "GameData\n  ShroudAlpha = 256\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
    assert_eq!(
        load(&mut data, "GameData\n  ShroudAlpha = -1\nEnd\n"),
        Err((IniErrorKind::InvalidData, 2))
    );
}

#[test]
fn water_and_weather_follow_the_original() {
    let mut data = GameData::default();
    assert_eq!(data.water.transparency, None);
    let text = "\
WaterSet night
  SkyTexture = Sky.tga
  Vertex00Color = R:1 G:2 B:3
  DiffuseColor = R:10 G:20 B:30 A:40
  WaterRepeatCount = 4
End
WaterSet NONE
  UScrollPerMS = 0.5
End
WaterTransparency
  RadarWaterColor = R:255 G:0 B:0
End
Weather
  SnowEnabled = Yes
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let night = &data.water.settings[4];
    assert_eq!(night.sky_texture_file, b"Sky.tga");
    assert_eq!(
        (night.vertex00_diffuse.red, night.vertex00_diffuse.alpha),
        (1, 255)
    );
    assert_eq!(night.water_diffuse_color.alpha, 40);
    assert_eq!(night.water_repeat_count, 4);
    assert_eq!(data.water.settings[0].u_scroll_per_ms, 0.5);
    let transparency = data.water.transparency.as_ref().unwrap();
    assert_eq!(transparency.radar_color.red, 1.0);
    assert_eq!(transparency.transparent_water_depth, 3.0);
    let weather = data.water.weather.as_ref().unwrap();
    assert!(weather.snow_enabled && weather.use_point_sprites);
    // A second transparency or weather block is invalid; an unknown time
    // of day too.
    assert_eq!(
        load(&mut data, "WaterTransparency\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        load(&mut data, "Weather\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    assert_eq!(
        load(&mut data, "WaterSet Dawn\nEnd\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
    let unread = oxide_hour_data::water::WaterTransparencySetting::default();
    assert_eq!(unread.radar_color.blue, 255.0);
}

#[test]
fn game_lod_follows_the_original() {
    let mut data = GameData::default();
    let text = "\
StaticGameLOD medium
  MaxParticleCount = 1000
  UseShadowVolumes = No
End
DynamicGameLOD VeryHigh
  SlowDeathScale = 0.5
  MinParticlePriority = DEBRIS_TRAIL
End
LODPreset HIGH P4 1800 GF4 512
LODPreset Ultra P4 1800 GF4 512
BenchProfile K7 1000 0.5 0.75 1.5
ReallyLowMHz = 500
";
    assert_eq!(load(&mut data, text), Ok(()));
    let lod = &data.game_lod;
    assert_eq!(lod.static_info[1].max_particle_count, 1000);
    assert!(!lod.static_info[1].use_shadow_volumes);
    assert_eq!(lod.static_info[0].max_particle_count, 2500);
    assert_eq!(lod.dynamic_info[3].slow_death_scale, 0.5);
    assert_eq!(lod.dynamic_info[3].min_dynamic_particle_priority, 5);
    assert_eq!(lod.presets[2].len(), 1);
    let preset = &lod.presets[2][0];
    assert_eq!(
        (
            preset.cpu_type,
            preset.mhz,
            preset.video_type,
            preset.memory
        ),
        (2, 1800, 11, 512)
    );
    // The unknown level reads nothing.
    assert_eq!(lod.presets.iter().map(Vec::len).sum::<usize>(), 1);
    assert_eq!(lod.bench_profiles[0].mem_bench_index, 1.5);
    assert_eq!(lod.really_low_mhz, 500);
    // An unknown static level leaves its lines to be read as blocks.
    assert_eq!(
        load(&mut data, "StaticGameLOD Ultra\n  MinimumFPS = 5\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 2))
    );
    assert_eq!(
        load(&mut data, "LODPreset Custom P4 1800 GF4 512\n"),
        Err((IniErrorKind::InvalidData, 1))
    );
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// `GameLODManager::init`'s files. Reads only.
#[test]
fn parses_the_stock_game_lod_files() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut data = GameData::default();
    for name in [
        b"Data\\INI\\GameLOD.ini".as_slice(),
        b"Data\\INI\\GameLODPresets.ini",
    ] {
        let bytes = read(&mut fs, name);
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {:?}",
            String::from_utf8_lossy(name),
            result
        );
    }
    let lod = &data.game_lod;
    let presets: Vec<_> = lod.presets.iter().map(Vec::len).collect();
    assert_eq!(presets, [6, 17, 11]);
    assert_eq!(lod.bench_profiles.len(), 4);
    assert_eq!(lod.really_low_mhz, 600);
    let particles: Vec<_> = lod
        .static_info
        .iter()
        .map(|i| i.max_particle_count)
        .collect();
    assert_eq!(particles, [500, 1500, 3000, 2500]);
}

fn read(fs: &mut FileSystem, name: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let found = fs.copy(name, &mut data).unwrap();
    assert!(found.is_some(), "missing {}", String::from_utf8_lossy(name));
    data
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads the stock files these blocks come from, in engine order. Reads only.
#[test]
fn parses_stock_files_in_engine_order() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut data = GameData::default();
    for name in [
        b"Data\\INI\\Default\\GameData.ini".as_slice(),
        b"Data\\INI\\GameData.ini",
        b"Data\\INI\\Default\\Water.ini",
        b"Data\\INI\\Water.ini",
        b"Data\\INI\\Default\\Weather.ini",
        b"Data\\INI\\Weather.ini",
        b"Data\\INI\\Default\\Science.ini",
        b"Data\\INI\\Science.ini",
        b"Data\\INI\\Default\\Multiplayer.ini",
        b"Data\\INI\\Multiplayer.ini",
        b"Data\\INI\\Default\\Terrain.ini",
        b"Data\\INI\\Terrain.ini",
        b"Data\\INI\\Default\\Roads.ini",
        b"Data\\INI\\Roads.ini",
        b"Data\\INI\\Rank.ini",
        b"Data\\INI\\Default\\PlayerTemplate.ini",
        b"Data\\INI\\PlayerTemplate.ini",
        b"Data\\INI\\Default\\FXList.ini",
        b"Data\\INI\\FXList.ini",
        b"Data\\INI\\Weapon.ini",
        b"Data\\INI\\Default\\ObjectCreationList.ini",
        b"Data\\INI\\ObjectCreationList.ini",
        b"Data\\INI\\Locomotor.ini",
        b"Data\\INI\\Default\\SpecialPower.ini",
        b"Data\\INI\\SpecialPower.ini",
        b"Data\\INI\\DamageFX.ini",
        b"Data\\INI\\Armor.ini",
        b"Data\\INI\\Default\\Object.ini",
    ] {
        let bytes = read(&mut fs, name);
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {:?}",
            String::from_utf8_lossy(name),
            result
        );
    }
    let key = |data: &mut GameData, name: &[u8]| data.name_keys.name_to_key(name);
    let global = &data.global_data;
    eprintln!(
        "water {:?} {:?}",
        data.water.settings[2], data.water.transparency
    );
    eprintln!("weather {:?}", data.water.weather);
    eprintln!(
        "GameData: cash {}, LOD {}, max camera {}, {} bones, horde {:?}, veteran health {}",
        global.default_starting_cash,
        global.terrain_lod,
        global.max_camera_height,
        global.standard_public_bones.len(),
        global.weapon_bonus_set[1],
        global.health_bonus[1]
    );
    eprintln!(
        "{} sciences, {} ranks, {} FX lists, {} weapons, {} OCLs, {} armors, next name key {}",
        data.sciences.sciences.len(),
        data.ranks.ranks.len(),
        data.fx_lists.lists.len(),
        data.weapons.templates.len(),
        data.ocls.lists.len(),
        data.armor.templates.len(),
        data.name_keys.next_id()
    );
    let global = &data.global_data;
    assert_eq!(global.default_starting_cash, 10000);
    assert_eq!(global.max_camera_height, 310.0);
    assert_eq!(global.standard_public_bones.len(), 30);
    assert_eq!(global.weapon_bonus_set[1], [1.0, 1.0, 1.0, 1.5, 1.0]);
    let afternoon = &data.water.settings[2];
    assert_eq!(afternoon.water_repeat_count, 32);
    assert_eq!(afternoon.transparent_water_diffuse.alpha, 128);
    let radar = data.water.transparency.as_ref().unwrap().radar_color;
    assert_eq!((radar.red, radar.blue), (140.0 / 255.0, 1.0));
    let weather = data.water.weather.as_ref().unwrap();
    assert_eq!(weather.snow_texture, b"ExSnowFlake.tga");
    // Nothing allocates a name key before Science.ini in the original, so
    // the first science receives key 1 there too.
    assert_eq!(data.sciences.sciences[0].science, 1);
    assert_eq!(data.ranks.ranks.len(), 5);
    assert_eq!(data.multiplayer.colors.len(), 8);
    assert_eq!(data.multiplayer.colors[0].color, 0xFFDD_E20D);
    assert_eq!(data.multiplayer.starting_money, [5000, 10000, 20000, 50000]);
    assert_eq!(data.multiplayer.default_starting_money, Some(10000));
    assert_eq!(data.terrain.types.len(), 248);
    assert_eq!((data.roads.roads.len(), data.roads.bridges.len()), (63, 27));
    assert_eq!(data.roads.next_id, 91);
    let templates = &data.player_templates.templates;
    assert_eq!(templates.len(), 15);
    let first = templates[0].name_key;
    assert_eq!(
        data.name_keys.key_to_name(first),
        Some(b"FactionCivilian".as_slice())
    );
    assert_eq!(
        data.name_keys.key_to_name(first + 1),
        Some(b"FactionAmerica".as_slice())
    );
    assert_eq!(templates[1].name_key, first + 16);
    assert_eq!(templates[0].side, b"Civilian");

    // 431 FXList blocks define 429 names: FX_GattlingExplosionOneFinal and
    // Nuke_WeaponFX_NukeCannon appear twice, and the second definition
    // replaces the first.
    assert_eq!(data.fx_lists.lists.len(), 429);
    let gattling = key(&mut data, b"FX_GattlingExplosionOneFinal");
    assert_eq!(data.fx_lists.lists[&gattling].nuggets.len(), 7);
    let drop = key(&mut data, b"FX_RangerCombatDropKill");
    let single = key(&mut data, b"FX_RangerCombatDropKillSingle");
    assert!(data.fx_lists.lists[&drop]
        .nuggets
        .iter()
        .any(|nugget| matches!(
            nugget,
            FxNugget::FxListAtBonePos(bone) if bone.fx == Some(single)
        )));
    // FXList.ini keys 429 names after the 177 earlier files key, and
    // Weapon.ini its 363 weapon names (every FX it names is defined);
    // Object.ini and the subsystems between them add the rest of the retail
    // 2265.
    assert_eq!(data.weapons.templates.len(), 363);
    // ObjectCreationList.ini adds one key per list: 295 blocks define 294
    // names (Nuke_SUPERWEAPON_ChinaCarpetBomb twice), and every FX list and
    // weapon they name is already keyed.
    assert_eq!(data.ocls.lists.len(), 294);
    // Locomotor.ini keys its 182 names, and DamageFX.ini its 11 (every FX
    // list they name is already keyed).
    assert_eq!(data.locomotors.templates.len(), 182);
    // Default\Object.ini keys its five module tags (NoArmor already is).
    assert_eq!(data.name_keys.next_id(), 1263 + 182 + 11 + 5);
    // SpecialPower.ini keys nothing: special powers are found by name.
    assert_eq!(data.special_powers.templates.len(), 80);
    let scud = data.special_powers.find(b"SuperweaponScudStorm").unwrap();
    assert_eq!(
        (scud.power_type, scud.reload_time, scud.view_object_duration),
        (15, 9000, 1200)
    );
    assert_eq!(scud.initiate_sound, b"ScudStormInitiated");
    assert_eq!(scud.detection_time, 300);
    assert_eq!(data.damage_fxs.damage_fxs.len(), 11);
    let tank = key(&mut data, b"TankDamageFX");
    let heroic = key(&mut data, b"FX_HeroicDamageTankStruck");
    let struck = key(&mut data, b"FX_DamageTankStruck");
    let crush = damage_type_from_name(b"CRUSH").unwrap();
    let tank = &data.damage_fxs.damage_fxs[&tank].dfx[crush];
    assert_eq!(
        (tank[0].major_fx, tank[3].major_fx, tank[0].throttle_time),
        (Some(struck), Some(heroic), 3)
    );
    let human = key(&mut data, b"BasicHumanLocomotor");
    let human = &data.locomotors.templates[&human];
    assert_eq!(
        (human.surfaces, human.move_priority, human.stick_to_ground),
        (0b1_0001, 2, true)
    );
    let scud = key(&mut data, b"SCUDMissileLocomotor");
    let scud = &data.locomotors.templates[&scud];
    assert_eq!(
        (scud.braking, scud.min_speed),
        (0.0, fields::velocity_secs_to_frames(100.0))
    );
    let weapon = |data: &GameData, name: &[u8]| {
        data.weapons
            .templates
            .iter()
            .find(|weapon| weapon.name == name)
            .unwrap()
            .clone()
    };
    let gattling = weapon(&data, b"GattlingTankGun");
    assert_eq!(
        gattling.damage_type,
        damage_type_from_name(b"GATTLING").unwrap()
    );
    assert!(gattling.projectile_name.is_empty());
    assert_eq!(
        (
            gattling.min_delay_between_shots,
            gattling.continuous_fire_coast_frames
        ),
        (12, 30)
    );
    let fire = key(&mut data, b"WeaponFX_GattlingTankMachineGunFire");
    let red = key(
        &mut data,
        b"WeaponFX_GattlingTankMachineGunFireWithRedTracers",
    );
    assert_eq!(
        gattling.fire_fxs,
        [Some(fire), Some(fire), Some(fire), Some(red)]
    );
    let bonus = gattling.extra_bonus.unwrap();
    assert_eq!((bonus[2][3], bonus[3][3], bonus[5][0]), (2.0, 3.0, 1.25));
    let scud = weapon(&data, b"ScudStormWeapon");
    assert_eq!(
        (scud.min_delay_between_shots, scud.max_delay_between_shots),
        (3, 30)
    );
    let ocl = |data: &mut GameData, name: &[u8]| {
        let key = data.name_keys.name_to_key(name);
        data.ocls.lists[&key].nuggets.clone()
    };
    let OclNugget::Create(debris) = &ocl(&mut data, b"OCL_SmallStructureDebris")[0] else {
        panic!("not a debris nugget")
    };
    // Ten names listed, every other one kept.
    let kept: Vec<_> = (1..=9)
        .step_by(2)
        .map(|i| format!("ABPwrPlant_d{i:02}").into_bytes())
        .collect();
    assert_eq!(debris.names, kept);
    let OclNugget::DeliverPayload(daisy) = &ocl(&mut data, b"SUPERWEAPON_DaisyCutter")[0] else {
        panic!("not a payload nugget")
    };
    assert_eq!(daisy.transport_name, b"AmericaJetB52");
    assert_eq!(daisy.data.drop_offset.z, -10.0);
    let decal = &daisy.data.delivery_decal;
    assert_eq!(
        (
            decal.min_opacity,
            decal.max_opacity,
            decal.opacity_throb_time
        ),
        (0.25, 0.5, 15)
    );
    assert_eq!(decal.color, make_color(255, 0, 0, 255));
    let inferno = weapon(&data, b"InfernoCannonGun");
    let firestorm = weapon(&data, b"FirestormSmallCreationWeapon");
    assert_eq!(inferno.historic_bonus_weapon, Some(firestorm.name_key));

    let human = key(&mut data, b"HumanArmor");
    let human = &data.armor.templates[&human];
    assert_eq!(
        human.damage_coefficient[damage_type_from_name(b"CRUSH").unwrap()],
        2.0
    );
    assert_eq!(
        human.damage_coefficient[damage_type_from_name(b"ARMOR_PIERCING").unwrap()],
        10.0 * 0.01
    );
    let none_key = key(&mut data, b"NoArmor");
    let none = &data.armor.templates[&none_key];
    assert_eq!(
        none.damage_coefficient[damage_type_from_name(b"HAZARD_CLEANUP").unwrap()],
        0.0
    );

    let default = data.things.find(b"DefaultThingTemplate").unwrap();
    assert_eq!(default.template_id, 1);
    assert_eq!(
        tags(default),
        [
            "ModuleTag_DefaultInactiveBody",
            "ModuleTag_DefaultDestroyDie",
            "ModuleTag_DefaultAutoHealBehavior",
            "ModuleTag_DefaultStealthUpdate",
            "ModuleTag_DefaultW3DDefaultDraw"
        ]
    );
    let module = |index: usize| &data.things.module_data[default.behavior_modules[index].data];
    let ModuleData::AutoHealBehavior(heal) = &module(2).data else {
        panic!("not auto-heal data")
    };
    assert_eq!(
        (
            heal.healing_amount,
            heal.healing_delay,
            heal.start_healing_delay
        ),
        (10, 30, 150)
    );
    assert_eq!(
        heal.upgrade_mux.activation_upgrade_names,
        [
            b"Upgrade_Veterancy_ELITE".to_vec(),
            b"Upgrade_Veterancy_HEROIC".to_vec()
        ]
    );
    let ModuleData::StealthUpdate(stealth) = &module(3).data else {
        panic!("not stealth data")
    };
    assert_eq!(
        (
            stealth.stealth_delay,
            stealth.friendly_opacity_min,
            stealth.innate_stealth,
            stealth.granted_by_special_power
        ),
        (60, 0.5, false, true)
    );
    assert_eq!(stealth.stealth_level.count_ones(), 4);
    assert_eq!(default.armor_sets.len(), 1);
    assert_eq!(default.armor_sets[0].armor, Some(none_key));
    assert_eq!(default.weapon_sets[0].weapons, [None; 3]);
    assert_eq!(default.audio[0], None);
    assert_eq!(
        default.per_unit_sounds[b"WeaponUpgradeSound".as_slice()],
        b"NoSound"
    );
    assert_eq!(default.display_color, make_color(100, 100, 100, 255));
    assert_eq!(default.side, b"Civilian");
    assert!(default.geometry.is_small);
    assert_eq!(default.shadow_texture, b"shadow");

    // Every stock object block parses.
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let coverage = object_coverage(&mut fs).unwrap().unwrap();
    assert_eq!(coverage.blocks, 2103);
    assert!(coverage.errors.is_empty(), "{:?}", coverage.errors);
    assert!(coverage.not_ported.is_empty(), "{:?}", coverage.not_ported);
    assert!(coverage.unported_uses.is_empty());
    assert_eq!(coverage.parsed, 2103);

    // `UpgradeCenter::init`, then the upgrade files.
    let mut data = coverage.data;
    data.init_upgrade_center();
    for name in [
        b"Data\\INI\\Default\\Upgrade.ini".as_slice(),
        b"Data\\INI\\Upgrade.ini",
    ] {
        let bytes = read(&mut fs, name);
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {result:?}",
            String::from_utf8_lossy(name)
        );
    }
    // Three veterancy upgrades, DefaultUpgrade and the 81 names of
    // Upgrade.ini's 82 blocks: SupW_Upgrade_AmericaPointDefenseDrone is
    // defined twice, and the second block is read into the first template.
    assert_eq!(data.upgrades.templates.len(), 85);
    assert_eq!(data.upgrades.next_template_mask_bit, 85);
    let radar = data
        .upgrades
        .find(b"Upgrade_AmericaRadar", &mut data.name_keys)
        .unwrap();
    assert_eq!(
        (
            radar.upgrade_type,
            radar.build_time,
            radar.cost,
            radar.academy_classification
        ),
        (1, 10.0, 500, 1)
    );
    assert_eq!(radar.button_image_name, b"SARadarUpgrade");

    let next_key = data.name_keys.next_id();
    for name in [
        b"Data\\INI\\Default\\AIData.ini".as_slice(),
        b"Data\\INI\\AIData.ini",
    ] {
        let bytes = read(&mut fs, name);
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {result:?}",
            String::from_utf8_lossy(name)
        );
    }
    // Every science the skill sets name is keyed already.
    assert_eq!(data.name_keys.next_id(), next_key);
    let ai = &data.ai_data;
    assert_eq!((ai.side_info.len(), ai.side_build_lists.len()), (12, 12));
    assert_eq!(
        (
            ai.resources_wealthy,
            ai.force_idle_frames_count,
            ai.guard_enemy_scan_rate
        ),
        (7000, 3, 15)
    );
    let structures: usize = ai
        .side_build_lists
        .iter()
        .map(|list| list.build_list.len())
        .sum();
    assert_eq!(structures, 214);
    let america = ai.side_info(b"America").unwrap();
    assert!(america.skill_sets[..2].iter().all(|set| set.len() == 7));
    let center = &ai.build_list(b"America").unwrap().build_list[0];
    assert_eq!(center.template_name, b"AmericaCommandCenter");
    assert_eq!((center.location.x, center.location.y), (501.22, 546.25));

    // Crate.ini also defines the 11 crate objects.
    for name in [
        b"Data\\INI\\Default\\Crate.ini".as_slice(),
        b"Data\\INI\\Crate.ini",
    ] {
        let bytes = read(&mut fs, name);
        let result = data.load_ini(&bytes, LoadType::Overwrite, None);
        assert!(
            result.is_ok(),
            "{}: {result:?}",
            String::from_utf8_lossy(name)
        );
    }
    assert_eq!(data.crates.templates.len(), 9);
    let salvage = data.crates.find(b"SalvageCrateData").unwrap();
    let salvager = KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == "SALVAGER")
        .unwrap();
    assert_eq!(salvage.killed_by_type_kind_of, 1 << salvager);
    let gla = data.name_keys.name_to_key(b"SCIENCE_GLA");
    assert_eq!(salvage.killer_science, gla);
    let heroic = data.crates.find(b"HeroicTankCrateData").unwrap();
    assert_eq!(
        (heroic.veterancy_level, heroic.possible_crates.len()),
        (Some(3), 3)
    );
    assert_eq!(heroic.possible_crates[0].crate_chance, 0.5);
    assert!(data.things.find(b"SalvageCrate").is_some());
}
