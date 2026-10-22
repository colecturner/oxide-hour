use iron_dunes_data::armor::{damage_type_from_name, DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::color::{make_color, RgbColor};
use iron_dunes_data::fields::{self, Coord2D, Coord3D, RandomVariable, UNIFORM};
use iron_dunes_data::fx_list::{FxNugget, SoundFx, TerrainScorchFx, ViewShakeFx};
use iron_dunes_data::multiplayer::OnlineChatColors;
use iron_dunes_data::science::SCIENCE_INVALID;
use iron_dunes_data::weapon::{WeaponTemplate, OBJECT_STATUS_NAMES, WEAPON_ANTI_AIRBORNE_VEHICLE};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::{IniErrorKind, LoadType, XferCrc};
use iron_dunes_formats::vfs::FileSystem;
use std::path::Path;

fn load(data: &mut GameData, text: &str) -> Result<(), (IniErrorKind, u32)> {
    data.load_ini(text.as_bytes(), LoadType::Overwrite, None)
        .map_err(|error| (error.kind, error.line))
}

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

    let mut data = GameData::default();
    let overrides = data.load_ini(b"Science S\nEnd\n", LoadType::CreateOverrides, None);
    assert_eq!(overrides.unwrap_err().kind, IniErrorKind::NotPorted);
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
    assert_eq!(tank.damage_coefficient[7], 0.1);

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
fn block_types_are_matched_case_sensitively() {
    let mut data = GameData::default();
    assert_eq!(
        load(&mut data, "\n\narmor X\nEnd\n"),
        Err((IniErrorKind::UnknownToken, 3))
    );
    assert_eq!(
        load(&mut data, "Locomotor X\nEnd\n"),
        Err((IniErrorKind::NotPorted, 1))
    );
}

#[test]
fn loading_feeds_the_ini_crc_like_the_line_reader() {
    let mut crc = XferCrc::new();
    let mut data = GameData::default();
    data.load_ini(SCIENCES.as_bytes(), LoadType::Overwrite, Some(&mut crc))
        .unwrap();
    let mut whole = XferCrc::new();
    iron_dunes_formats::ini::crc_file(&mut whole, SCIENCES.as_bytes());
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
    assert_eq!(america.production_cost_changes[&21], 0.8);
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

fn read(fs: &mut FileSystem, name: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let found = fs.copy(name, &mut data).unwrap();
    assert!(found.is_some(), "missing {}", String::from_utf8_lossy(name));
    data
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// Loads the stock files these blocks come from, in engine order. Reads only.
#[test]
fn parses_stock_files_in_engine_order() {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut data = GameData::default();
    for name in [
        b"Data\\INI\\Default\\Science.ini".as_slice(),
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
        b"Data\\INI\\Armor.ini",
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
    eprintln!(
        "{} sciences, {} ranks, {} FX lists, {} weapons, {} armors, next name key {}",
        data.sciences.sciences.len(),
        data.ranks.ranks.len(),
        data.fx_lists.lists.len(),
        data.weapons.templates.len(),
        data.armor.templates.len(),
        data.name_keys.next_id()
    );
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
    assert_eq!(data.name_keys.next_id(), 969);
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
        0.1
    );
    let none = key(&mut data, b"NoArmor");
    let none = &data.armor.templates[&none];
    assert_eq!(
        none.damage_coefficient[damage_type_from_name(b"HAZARD_CLEANUP").unwrap()],
        0.0
    );
}
