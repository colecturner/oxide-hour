//! Object module data: each class's fields, defaults and errors, checked
//! against the original tables.
mod common;

use common::load;
use iron_dunes_core::name_key::NAMEKEY_INVALID;
use iron_dunes_data::armor::{damage_type_from_name, DEATH_NAMES};
use iron_dunes_data::fields::{self, Coord3D};
use iron_dunes_data::module::{
    data_parser, ChinookAiUpdateModuleData, ModelConditionInfo, ModuleData,
    ANIMS_COPIED_FROM_DEFAULT_STATE, ANIM_MODE_ONCE_BACKWARDS, HAS_FX, HAS_OCL, MODULES,
};
use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_data::weapon::OBJECT_STATUS_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::IniErrorKind;

const DEATH_REFS: &str = "\
FXList FX_A
End
ObjectCreationList OCL_A
End
Weapon W_A
End
SpecialPower SP_A
End
";

fn module_data<'d>(data: &'d GameData, name: &[u8], index: usize) -> &'d ModuleData {
    let template = data.things.find(name).unwrap();
    &data.things.module_data[template.behavior_modules[index].data].data
}

#[test]
fn body_and_death_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = "\
Object Thing
  Body = UndeadBody ModuleTag_01
    MaxHealth = 200
    InitialHealth = 100
    SubdualDamageHealRate = 500
    SecondLifeMaxHealth = 50
  End
  Behavior = SlowDeathBehavior ModuleTag_02
    DeathTypes = NONE +CRUSHED
    ProbabilityModifier = 5
    SinkRate = 30
    DestructionDelay = 1000
    FX = initial FX_A None FX_Missing
    OCL = FINAL OCL_A
    Weapon = MIDPOINT W_Missing
  End
  Behavior = InstantDeathBehavior ModuleTag_03
    FX = None
    Weapon = W_A W_A
  End
  Behavior = FXListDie ModuleTag_04
    DeathFX = FX_A
    TriggeredBy = Upgrade_A
    StartsActive = No
  End
  Behavior = CrushDie ModuleTag_05
    TotalCrushSound = Crush
    FrontEndCrushSound = NoSound
    BackEndCrushSoundPercent = 50
  End
  Behavior = CreateCrateDie ModuleTag_06
    CrateData = Crate1
    CrateData = Crate2
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_07
    SpecialPowerTemplate = SP_A
  End
  Behavior = NeutronMissileSlowDeathBehavior ModuleTag_08
    Blast3Enabled = Yes
    Blast3Delay = 100
    FXList = FX_A
  End
  Behavior = HelicopterSlowDeathBehavior ModuleTag_09
    MaxBraking = 900
    AttachParticleLoc = X:1 Y:2 Z:3
    OCL = INITIAL OCL_A
  End
End
Object Hive
  Body = HiveStructureBody ModuleTag_01
    PropagateDamageTypesToSlavesWhenExisting = NONE +SNIPER +POISON
    SwallowDamageTypesIfSlavesNotExisting = -SNIPER
  End
End
";
    load(&mut data, DEATH_REFS).unwrap();
    assert_eq!(load(&mut data, text), Ok(()));
    let fx_a = data.name_keys.name_to_key(b"FX_A");
    let ocl_a = data.name_keys.name_to_key(b"OCL_A");
    let w_a = data.name_keys.name_to_key(b"W_A");
    // Missing names are keyed as read, before the block's tag.
    let fx_missing = data.name_keys.name_to_key(b"FX_Missing");
    let tag_02 = data.name_keys.name_to_key(b"ModuleTag_02");
    assert_eq!((fx_missing, tag_02), (5, 7));
    assert_eq!(data.name_keys.next_id(), 15);

    let ModuleData::UndeadBody(undead) = module_data(&data, b"Thing", 0) else {
        panic!("not undead body data")
    };
    assert_eq!(
        (
            undead.body.max_health,
            undead.body.initial_health,
            undead.body.subdual_damage_heal_rate,
            undead.second_life_max_health
        ),
        (200.0, 100.0, 15, 50.0)
    );
    let ModuleData::SlowDeath(slow) = module_data(&data, b"Thing", 1) else {
        panic!("not slow death data")
    };
    let crushed = DEATH_NAMES
        .iter()
        .position(|name| *name == "CRUSHED")
        .unwrap();
    assert_eq!(slow.die_mux.death_types, 1 << crushed);
    assert_eq!(slow.die_mux.veterancy_levels, u32::MAX);
    assert_eq!(
        (
            slow.probability_modifier,
            slow.sink_rate,
            slow.destruction_delay
        ),
        (5, fields::velocity_secs_to_frames(30.0), 30)
    );
    assert_eq!(slow.destruction_altitude, -10.0);
    assert_eq!(slow.fx[0], [Some(fx_a), None, None]);
    assert_eq!(slow.ocls[2], [Some(ocl_a)]);
    assert_eq!(slow.weapons[1], [None]);
    assert_eq!(slow.mask_of_loaded_effects, HAS_FX | HAS_OCL);
    let ModuleData::InstantDeath(instant) = module_data(&data, b"Thing", 2) else {
        panic!("not instant death data")
    };
    assert_eq!(instant.fx, [None]);
    assert_eq!(instant.weapons, [Some(w_a), Some(w_a)]);
    let ModuleData::FxListDie(fx_die) = module_data(&data, b"Thing", 3) else {
        panic!("not FX list die data")
    };
    assert_eq!(fx_die.default_death_fx, Some(fx_a));
    assert_eq!(
        fx_die.upgrade_mux.activation_upgrade_names,
        [b"Upgrade_A".to_vec()]
    );
    assert!(!fx_die.initially_active && fx_die.orient_to_object);
    let ModuleData::CrushDie(crush) = module_data(&data, b"Thing", 4) else {
        panic!("not crush die data")
    };
    assert_eq!(
        crush.crush_sounds,
        [b"Crush".to_vec(), Vec::new(), Vec::new()]
    );
    assert_eq!(crush.crush_sound_percent, [100, 50, 100]);
    let ModuleData::CreateCrateDie(crates) = module_data(&data, b"Thing", 5) else {
        panic!("not crate die data")
    };
    assert_eq!(crates.crate_names, [b"Crate1".to_vec(), b"Crate2".to_vec()]);
    let ModuleData::SpecialPowerCompletionDie(power) = module_data(&data, b"Thing", 6) else {
        panic!("not special power completion data")
    };
    assert_eq!(power.special_power.as_deref(), Some(b"SP_A".as_slice()));
    let ModuleData::NeutronMissileSlowDeath(neutron) = module_data(&data, b"Thing", 7) else {
        panic!("not neutron missile data")
    };
    assert!(neutron.blast_info[2].enabled);
    assert_eq!(neutron.blast_info[2].delay, 3.0);
    assert!(!neutron.blast_info[1].enabled);
    assert_eq!(neutron.fx_list, Some(fx_a));
    assert_eq!(neutron.slow_death.probability_modifier, 10);
    let ModuleData::HelicopterSlowDeath(heli) = module_data(&data, b"Thing", 8) else {
        panic!("not helicopter data")
    };
    let per_frame = fields::SECONDS_PER_LOGICFRAME_REAL;
    assert_eq!(heli.max_braking, 900.0 * (per_frame * per_frame));
    assert_eq!(
        heli.attach_particle_loc,
        Coord3D {
            x: 1.0,
            y: 2.0,
            z: 3.0
        }
    );
    assert_eq!(heli.slow_death.ocls[0], [Some(ocl_a)]);
    assert_eq!(heli.slow_death.mask_of_loaded_effects, HAS_OCL);
    assert_eq!(heli.spiral_orbit_forward_speed_damping, 1.0);

    let ModuleData::HiveStructureBody(hive) = module_data(&data, b"Hive", 0) else {
        panic!("not hive body data")
    };
    let bit = |name: &[u8]| 1u64 << damage_type_from_name(name).unwrap();
    assert_eq!(
        hive.damage_types_to_propagate_to_slaves,
        bit(b"SNIPER") | bit(b"POISON")
    );
    assert_eq!(
        hive.damage_types_to_swallow,
        fields::ALL_DAMAGE_TYPES & !bit(b"SNIPER")
    );
}

#[test]
fn body_and_death_module_errors_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, DEATH_REFS).unwrap();
    for (module, line, kind) in [
        (
            "SlowDeathBehavior",
            "FX = LATE FX_A",
            IniErrorKind::InvalidData,
        ),
        (
            "SlowDeathBehavior",
            "OCL = INITIAL",
            IniErrorKind::InvalidData,
        ),
        (
            "SlowDeathBehavior",
            "DeathTypes = CRUSHED",
            IniErrorKind::UnknownToken,
        ),
        ("InstantDeathBehavior", "Weapon", IniErrorKind::InvalidData),
        (
            "HiveStructureBody",
            "SwallowDamageTypesIfSlavesNotExisting = SNIPER",
            IniErrorKind::UnknownToken,
        ),
        (
            "HiveStructureBody",
            "SwallowDamageTypesIfSlavesNotExisting = +BOGUS",
            IniErrorKind::InvalidData,
        ),
        (
            "CreateObjectDie",
            "TransferSelection = Yes",
            IniErrorKind::UnknownToken,
        ),
        (
            "NeutronMissileSlowDeathBehavior",
            "Blast0Enabled = Yes",
            IniErrorKind::UnknownToken,
        ),
        (
            "NeutronMissileSlowDeathBehavior",
            "Blast10Enabled = Yes",
            IniErrorKind::UnknownToken,
        ),
        ("DestroyDie", "MaxHealth = 1", IniErrorKind::UnknownToken),
        (
            "StructureBody",
            "SecondLifeMaxHealth = 1",
            IniErrorKind::UnknownToken,
        ),
    ] {
        let field = if module.ends_with("Body") {
            "Body"
        } else {
            "Behavior"
        };
        let text = format!("Object O\n  {field} = {module} T\n    {line}\n  End\nEnd\n");
        assert_eq!(load(&mut data, &text), Err((kind, 3)), "{module}: {line}");
    }
}

fn draw_data<'d>(data: &'d GameData, name: &[u8], index: usize) -> &'d ModuleData {
    let template = data.things.find(name).unwrap();
    &data.things.module_data[template.draw_modules[index].data].data
}

/// The key already given to `name`.
fn name_key(data: &GameData, name: &[u8]) -> u32 {
    (1..data.name_keys.next_id())
        .find(|&key| data.name_keys.key_to_name(key) == Some(name))
        .unwrap_or_else(|| panic!("{} was not keyed", String::from_utf8_lossy(name)))
}

fn animation_names(state: &ModelConditionInfo) -> Vec<&[u8]> {
    state.animations.iter().map(|a| &a.name[..]).collect()
}

fn hide_show(state: &ModelConditionInfo) -> Vec<(&[u8], bool)> {
    state
        .hide_show
        .iter()
        .map(|h| (&h.name[..], h.hide))
        .collect()
}

#[test]
fn draw_modules_follow_the_original_condition_states() {
    let mut data = GameData::default();
    load(&mut data, DEATH_REFS).unwrap();
    let text = "\
Object Tank
  Draw = W3DTankDraw ModuleTag_01
    OkToChangeModelColor = Yes
    TreadAnimationRate = 30
    DefaultConditionState
      Model = TankBody
      Turret = TurretBone
      WeaponFireFXBone = PRIMARY Muzzle
      WeaponLaunchBone = SECONDARY None
      HideSubObject = Light1 Light2
      Animation = Idle1
      Animation = Idle2 10 2
      TransitionKey = None
    End
    ConditionState = DAMAGED
      ShowSubObject = LIGHT1
      Animation = Damaged
    End
    AliasConditionState = DAMAGED SNOW
    ConditionState = REALLYDAMAGED
      Model = None
    End
    TransitionState = Up DOWN
      AnimationMode = ONCE_BACKWARDS
      Animation = Fold
    End
  End
End
Object Tree
  Draw = W3DTreeDraw ModuleTag_01
    ModelName = PTree
    ToppleFX = FX_A
    InitialVelocityPercent = 50%
  End
  Draw = W3DLaserDraw ModuleTag_02
    NumBeams = 3
    FadeLifetime = 100
  End
  Draw = W3DPoliceCarDraw ModuleTag_03
    CabBone = Cab
  End
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let ModuleData::W3DTankDraw(tank) = draw_data(&data, b"Tank", 0) else {
        panic!()
    };
    // The tread keeps its defaults besides the rate (per frame).
    assert_eq!(tank.tread.animation_rate, 1.0);
    assert_eq!(tank.tread.debris_name_left, b"TrackDebrisDirtLeft");
    let model = &tank.model;
    assert!(model.ok_to_change_model_color && model.animations_require_power);
    assert_eq!(model.default_state, Some(0));
    assert_eq!(model.condition_states.len(), 3);
    let default = &model.condition_states[0];
    assert_eq!(default.conditions_yes, [0]);
    assert_eq!(default.model_name, b"tankbody");
    assert_eq!(
        default.public_bones,
        [b"turretbone".to_vec(), b"muzzle".to_vec()]
    );
    assert_eq!(default.turrets[0].angle_key, name_key(&data, b"turretbone"));
    assert_eq!(default.weapon_fire_fx_bone[0], b"muzzle");
    assert!(default.weapon_launch_bone[1].is_empty() && !default.has_projectile_bones);
    assert_eq!(
        hide_show(default),
        [(&b"light1"[..], true), (b"light2", true)]
    );
    assert_eq!(
        animation_names(default),
        [&b"idle1"[..], b"idle2", b"idle2"]
    );
    assert_eq!(default.animations[1].distance_covered, 10.0);
    // `None` is keyed like any other name.
    assert_eq!(default.transition_key, name_key(&data, b"none"));
    // A state copies the default; its first animation replaces the copied
    // ones, and show/hide updates the copied entries.
    let damaged = &model.condition_states[1];
    assert_eq!(damaged.conditions_yes, [1 << 3, (1 << 3) | (1 << 8)]);
    assert_eq!(damaged.model_name, b"tankbody");
    assert_eq!(damaged.transition_key, default.transition_key);
    assert_eq!(animation_names(damaged), [b"damaged"]);
    assert_eq!(
        hide_show(damaged),
        [(&b"light1"[..], false), (b"light2", true)]
    );
    // `None` is no model; untouched animations stay marked as copied.
    let really = &model.condition_states[2];
    assert!(really.model_name.is_empty());
    assert_eq!(animation_names(really), animation_names(default));
    assert_ne!(really.ini_read_flags & ANIMS_COPIED_FROM_DEFAULT_STATE, 0);
    // Transitions are keyed by lowercased names, source first, and drop
    // the copied keys.
    let (sig, transition) = model.transition_map.iter().next().unwrap();
    let (up, down) = (name_key(&data, b"up"), name_key(&data, b"down"));
    assert_eq!(*sig, (u64::from(up) << 32) | u64::from(down));
    assert_eq!(transition.mode, ANIM_MODE_ONCE_BACKWARDS);
    assert_eq!(animation_names(transition), [b"fold"]);
    assert_eq!(transition.transition_key, NAMEKEY_INVALID);

    let ModuleData::W3DTreeDraw(tree) = draw_data(&data, b"Tree", 0) else {
        panic!()
    };
    assert_eq!(tree.model_name, b"PTree");
    assert!(tree.topple_fx.is_some() && tree.kill_when_toppled && !tree.do_topple);
    assert_eq!(tree.initial_velocity_percent, 0.5);
    assert_eq!((tree.sink_frames, tree.sink_distance), (300, 20.0));
    let ModuleData::W3DLaserDraw(laser) = draw_data(&data, b"Tree", 1) else {
        panic!()
    };
    assert_eq!(
        (laser.num_beams, laser.fade_frames, laser.segments),
        (3, 3, 1)
    );
    assert_eq!((laser.outer_beam_width, laser.tiling_scalar), (1.0, 1.0));
    // The police car reads the truck's data.
    let ModuleData::W3DTruckDraw(car) = draw_data(&data, b"Tree", 2) else {
        panic!()
    };
    assert_eq!(car.cab_bone, b"Cab");
}

#[test]
fn draw_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        // A second default, or one after another state or with conditions.
        (
            "DefaultConditionState\nModel = A\nEnd\nDefaultConditionState\nModel = B\nEnd",
            IniErrorKind::InvalidData,
        ),
        (
            "ConditionState = NONE\nModel = A\nEnd\nDefaultConditionState\nModel = B\nEnd",
            IniErrorKind::InvalidData,
        ),
        ("DefaultConditionState DAMAGED\nModel = A\nEnd", IniErrorKind::InvalidData),
        // Without a default the first state is NONE; with one, never.
        ("ConditionState = DAMAGED\nModel = A\nEnd", IniErrorKind::InvalidData),
        (
            "DefaultConditionState\nModel = A\nEnd\nConditionState = NONE\nModel = B\nEnd",
            IniErrorKind::InvalidData,
        ),
        (
            "ConditionState = NONE\nModel = A\nEnd\nConditionState = NONE\nModel = B\nEnd",
            IniErrorKind::InvalidData,
        ),
        (
            "ConditionState = NONE\nModel = A\nEnd\nAliasConditionState = NONE",
            IniErrorKind::InvalidData,
        ),
        (
            "IgnoreConditionStates = DAMAGED\nConditionState = NONE\nModel = A\nEnd\nConditionState = DAMAGED\nModel = B\nEnd",
            IniErrorKind::InvalidData,
        ),
        ("AliasConditionState = DAMAGED", IniErrorKind::InvalidData),
        ("ConditionState = NONE\nEnd", IniErrorKind::InvalidData),
        (
            "ConditionState = NONE\nModel = A\nAnimation = X\nIdleAnimation = Y\nEnd",
            IniErrorKind::InvalidData,
        ),
        (
            "ConditionState = NONE\nModel = A\nIdleAnimation = Y\nAnimationMode = LOOP\nEnd",
            IniErrorKind::InvalidData,
        ),
        (
            "TransitionState = A B\nModel = X\nTransitionKey = K\nEnd",
            IniErrorKind::InvalidData,
        ),
        ("TransitionState = A a\nModel = X\nEnd", IniErrorKind::InvalidData),
        (
            "TransitionState = A B\nModel = X\nAnimationMode = LOOP\nEnd",
            IniErrorKind::InvalidData,
        ),
        (
            "ConditionState = NONE\nModel = A\nBogus = 1\nEnd",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object D{i}\n  Draw = W3DModelDraw ModuleTag_01\n{body}\n  End\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
    // Idle animations that play once are fine.
    let text = "Object Ok\n  Draw = W3DModelDraw ModuleTag_01\nConditionState = NONE\nModel = A\nIdleAnimation = Y\nEnd\n  End\nEnd\n";
    assert_eq!(load(&mut data, text), Ok(()));
}

const AI_REFS: &str = "\
FXList FX_A
End
Weapon VehicleCrashesIntoBuildingWeapon
End
Weapon W_A
End
Locomotor L_A
End
Locomotor L_B
End
";

#[test]
fn ai_and_physics_modules_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, AI_REFS).unwrap();
    let text = "\
Object Tank
  Behavior = PhysicsBehavior ModuleTag_01
    Mass = 50
    ForwardFriction = 30
    MinFallHeightForDamage = 10
    VehicleCrashesIntoNonBuildingWeaponTemplate = W_A
  End
  Behavior = AIUpdateInterface ModuleTag_02
    AutoAcquireEnemiesWhenIdle = Yes Stealthed
    MoodAttackCheckRate = 1000
    Turret
      TurretTurnRate = 30
      ControlledWeaponSlots = PRIMARY
      ControlledWeaponSlots = TERTIARY
      TurretFireAngleSweep = SECONDARY 90
      RecenterTime = 500
    End
  End
  Locomotor = SET_NORMAL L_A None L_B
  Locomotor = SET_PANIC None
End
Object Jet
  Behavior = AIUpdateInterface ModuleTag_01
  End
  Behavior = JetAIUpdate ModuleTag_02
    AttackLocomotorType = SET_SUPERSONIC
    OutOfAmmoDamagePerSecond = 10%
  End
  Locomotor = SET_NORMAL L_B
End
Object Chinook
  Behavior = ChinookAIUpdate ModuleTag_01
    MaxBoxes = 8
    SuppliesDepletedVoice = NoSound
    RappelSpeed = 30
  End
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let ModuleData::PhysicsBehavior(physics) = module_data(&data, b"Tank", 0) else {
        panic!()
    };
    assert_eq!((physics.mass, physics.forward_friction), (50.0, 1.0));
    // Defaults are per frame already; the fall height is kept as read.
    assert_eq!((physics.lateral_friction, physics.z_friction), (0.15, 0.8));
    assert_eq!(physics.min_fall_height_for_damage, 10.0);
    assert_eq!(physics.min_fall_speed_for_damage(-0.2), 2.0);
    // The constructor looks up the crash weapons by name.
    let building = name_key(&data, b"VehicleCrashesIntoBuildingWeapon");
    assert_eq!(physics.vehicle_crashes_into_building_weapon, Some(building));
    assert_eq!(
        physics.vehicle_crashes_into_non_building_weapon,
        Some(name_key(&data, b"W_A"))
    );
    name_key(&data, b"VehicleCrashesIntoNonBuildingWeapon");

    let ModuleData::AiUpdate(ai) = module_data(&data, b"Tank", 1) else {
        panic!()
    };
    assert_eq!(
        (ai.auto_acquire_enemies_when_idle, ai.mood_attack_check_rate),
        (3, 30)
    );
    let turret = ai.turrets[0].as_ref().unwrap();
    assert!(ai.turrets[1].is_none());
    assert_eq!(turret.weapon_slots, 0b101);
    assert_eq!(turret.fire_angle_sweep[1], 90f32.to_radians());
    assert_eq!(
        (turret.recenter_time, turret.min_idle_scan_interval),
        (15, 9_999_999)
    );
    assert_eq!(turret.sweep_speed_modifier, [1.0; 3]);
    // Locomotor sets skip `None`.
    let (a, b) = (name_key(&data, b"L_A"), name_key(&data, b"L_B"));
    assert_eq!(ai.locomotor_sets[0], [a, b]);
    assert!(ai.locomotor_sets[4].is_empty());

    // A second AI module replaces the first, and takes the locomotors.
    let jet = data.things.find(b"Jet").unwrap();
    assert_eq!(jet.behavior_modules.len(), 1);
    let ModuleData::JetAiUpdate(jet) = module_data(&data, b"Jet", 0) else {
        panic!()
    };
    assert_eq!(jet.ai.locomotor_sets[0], [b]);
    assert_eq!((jet.attacking_locomotor, jet.returning_locomotor), (6, 0));
    assert_eq!(jet.out_of_ammo_damage_per_second, 10.0 * 0.01);
    assert!(jet.needs_runway && jet.keeps_parking_space_when_airborne);
    assert_eq!(jet.lockon_angle_spin, 720.0);

    let ModuleData::ChinookAiUpdate(chinook) = module_data(&data, b"Chinook", 0) else {
        panic!()
    };
    assert!(chinook.supply.supplies_depleted_voice.is_empty());
    assert_eq!(chinook.supply.max_boxes, 8);
    assert_eq!(chinook.supply.warehouse_scan_distance, 100.0);
    assert_eq!(
        (chinook.rappel_speed, chinook.rappel_speed(-0.2)),
        (Some(1.0), 1.0)
    );
    assert_eq!(ChinookAiUpdateModuleData::default().rappel_speed(-0.2), 3.0);
    assert_eq!(chinook.rope_name, b"GenericRope");
    assert!(data.things.find(b"Chinook").unwrap().behavior_modules[0].interfaces & 1 != 0);
}

#[test]
fn ai_and_physics_module_errors_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, AI_REFS).unwrap();
    for (i, (body, kind)) in [
        ("Locomotor = SET_NORMAL L_A", IniErrorKind::InvalidData),
        (
            "Behavior = AIUpdateInterface M\n  End\n  Locomotor = SET_NORMAL L_Missing",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = AIUpdateInterface M\n  End\n  Locomotor = SET_BOGUS L_A",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = AIUpdateInterface M\n  End\n  Locomotor = SET_NORMAL L_A\n  Locomotor = SET_NORMAL L_B",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = AIUpdateInterface M\n    Turret\n    End\n    Turret\n    End\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = AIUpdateInterface M\n    Turret\n      Bogus = 1\n    End\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = AIUpdateInterface M\n    Turret\n      ControlledWeaponSlots = PRIMARY BOGUS\n    End\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = PhysicsBehavior M\n    Mass = 0\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = JetAIUpdate M\n    AttackLocomotorType = SET_BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object A{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
    // Reskins cannot name locomotors.
    load(
        &mut data,
        "Object O\n  Behavior = AIUpdateInterface M\n  End\nEnd\n",
    )
    .unwrap();
    assert_eq!(
        load(
            &mut data,
            "ObjectReskin R O\n  Locomotor = SET_NORMAL L_B\nEnd\n"
        ),
        Err((IniErrorKind::UnknownToken, 2))
    );
}

#[test]
fn upgrade_and_contain_modules_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, DEATH_REFS).unwrap();
    let text = "\
Object Bunker
  Behavior = WeaponSetUpgrade ModuleTag_01
    TriggeredBy = Upgrade_A Upgrade_B
    RequiresAllTriggers = Yes
  End
  Behavior = ObjectCreationUpgrade ModuleTag_02
    UpgradeObject = OCL_A
    TriggeredBy = Upgrade_A
  End
  Behavior = SubObjectsUpgrade ModuleTag_03
    ShowSubObjects = A B
    ShowSubObjects = C
    HideSubObjects = D
  End
  Behavior = MaxHealthUpgrade ModuleTag_04
    AddMaxHealth = 100
    ChangeType = PRESERVE_RATIO
  End
  Behavior = StatusBitsUpgrade ModuleTag_05
    StatusToSet = STEALTHED
  End
  Behavior = UnpauseSpecialPowerUpgrade ModuleTag_06
    SpecialPowerTemplate = SP_A
  End
  Behavior = GarrisonContain ModuleTag_07
    ContainMax = 10
    EnterSound = GarrisonEnter
    ExitSound = NoSound
    DeathTypes = NONE +CRUSHED
    InitialRoster = Ranger
    TimeForFullHeal = 1000
  End
  Behavior = TransportContain ModuleTag_08
    Slots = 5
    InitialPayload = Ranger 3
    HealthRegen%PerSec = 10
    AllowInsideKindOf = VEHICLE
  End
  Behavior = HealContain ModuleTag_09
  End
  Behavior = RiderChangeContain ModuleTag_10
    Rider1 = Rider RIDER1 PLAYER_UPGRADE STATUS_RIDER1 RiderCommandSet SET_NORMAL_UPGRADED
    ScuttleStatus = RUBBLE
  End
  Behavior = SquishCollide ModuleTag_11
  End
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let ModuleData::Upgrade(upgrade) = module_data(&data, b"Bunker", 0) else {
        panic!()
    };
    let mux = &upgrade.upgrade_mux;
    assert_eq!(
        mux.activation_upgrade_names,
        [b"Upgrade_A".to_vec(), b"Upgrade_B".to_vec()]
    );
    assert!(mux.requires_all_triggers);
    let ModuleData::ObjectCreationUpgrade(ocl) = module_data(&data, b"Bunker", 1) else {
        panic!()
    };
    assert_eq!(ocl.ocl, Some(name_key(&data, b"OCL_A")));
    let ModuleData::SubObjectsUpgrade(sub) = module_data(&data, b"Bunker", 2) else {
        panic!()
    };
    // Each line appends.
    assert_eq!(sub.show_sub_object_names.len(), 3);
    assert_eq!(sub.hide_sub_object_names, [b"D".to_vec()]);
    let ModuleData::MaxHealthUpgrade(health) = module_data(&data, b"Bunker", 3) else {
        panic!()
    };
    assert_eq!((health.add_max_health, health.change_type), (100.0, 1));
    let ModuleData::StatusBitsUpgrade(bits) = module_data(&data, b"Bunker", 4) else {
        panic!()
    };
    let stealthed = OBJECT_STATUS_NAMES
        .iter()
        .position(|n| *n == "STEALTHED")
        .unwrap();
    assert_eq!(
        (bits.status_to_set, bits.status_to_clear),
        (1 << stealthed, 0)
    );
    let ModuleData::UnpauseSpecialPowerUpgrade(unpause) = module_data(&data, b"Bunker", 5) else {
        panic!()
    };
    assert_eq!(unpause.special_power.as_deref(), Some(&b"SP_A"[..]));

    let ModuleData::GarrisonContain(garrison) = module_data(&data, b"Bunker", 6) else {
        panic!()
    };
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(garrison.open.allow_inside_kind_of, infantry);
    assert_eq!(garrison.open.contain_max, 10);
    assert_eq!(garrison.open.enter_sound, b"GarrisonEnter");
    assert!(garrison.open.exit_sound.is_empty());
    assert_eq!(garrison.open.die_mux.death_types, 1 << 2);
    assert_eq!(garrison.initial_roster.template_name, b"Ranger");
    assert_eq!(garrison.initial_roster.count, 1);
    assert_eq!(garrison.frames_for_full_heal, 30.0);
    assert!(garrison.is_enclosing_container && !garrison.mobile_garrison);
    let ModuleData::TransportContain(transport) = module_data(&data, b"Bunker", 7) else {
        panic!()
    };
    assert_eq!(
        (transport.slot_capacity, transport.initial_payload.count),
        (5, 3)
    );
    let vehicle = 1 << KIND_OF_NAMES.iter().position(|n| *n == "VEHICLE").unwrap();
    // Naming kinds replaces the infantry default.
    assert_eq!(transport.open.allow_inside_kind_of, vehicle);
    assert!(transport.scatter_nearby_on_exit && transport.reset_mood_check_time_on_exit);
    // A heal container keeps the open container's defaults.
    let ModuleData::HealContain(heal) = module_data(&data, b"Bunker", 8) else {
        panic!()
    };
    assert_eq!(
        heal.open.allow_inside_kind_of,
        iron_dunes_data::module::ALL_KIND_OF
    );
    assert_eq!((heal.open.contain_max, heal.open.door_open_time), (-1, 1));
    let ModuleData::RiderChangeContain(rider) = module_data(&data, b"Bunker", 9) else {
        panic!()
    };
    let first = &rider.riders[0];
    assert_eq!(
        (first.template_name.as_slice(), first.command_set.as_slice()),
        (&b"Rider"[..], &b"RiderCommandSet"[..])
    );
    assert_eq!(first.locomotor_set, 1);
    assert_eq!(rider.scuttle_state, 5);
    assert_eq!(module_data(&data, b"Bunker", 10), &ModuleData::NoFields);
}

#[test]
fn upgrade_and_contain_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = MaxHealthUpgrade M\n    ChangeType = BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = ModelConditionUpgrade M\n    ConditionFlag = BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = GarrisonContain M\n    InitialRoster = Ranger x\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = RiderChangeContain M\n    Rider1 = R RIDER1 PLAYER_UPGRADE STATUS_RIDER1 C SET_BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = OpenContain M\n    Slots = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = SquishCollide M\n    Bogus = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object U{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn update_and_damage_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Factory
  Behavior = FlammableUpdate ModuleTag_01
    AflameDuration = 5000
    AflameDamageAmount = 3
    BurningSoundName = FireLoop
  End
  Behavior = LifetimeUpdate ModuleTag_02
    MinLifetime = 1000
    MaxLifetime = 1001
  End
  Behavior = ProductionUpdate ModuleTag_03
    MaxQueueEntries = 5
    DoorOpeningTime = 100
    QuantityModifier = Ranger 2
    QuantityModifier = Redguard
    DisabledTypesToProcess = DISABLED_HELD DISABLED_EMP
  End
  Behavior = TransitionDamageFX ModuleTag_04
    DamagedFXList1 = Loc: X:1 Y:-2 Z:3.5 FXList:FX_A
    ReallyDamagedOCL12 = bone:Smoke randombone:Yes ocl:OCL_A
    RubbleParticleSystem10 = Bone:Fire RandomBone:No PSys:FireLarge
    RubbleParticleSystem10 = Loc: X:0 Y:0 Z:9 PSys:FireSmall
    DamageOCLTypes = NONE +FLAME
  End
  Behavior = ProductionUpdate ModuleTag_05
  End
  Behavior = TransitionDamageFX ModuleTag_06
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ModuleData::FlammableUpdate(flammable) = module_data(&data, b"Factory", 0) else {
        panic!()
    };
    assert_eq!(
        (flammable.aflame_duration, flammable.aflame_damage_amount),
        (150, 3)
    );
    assert_eq!(flammable.burning_sound_name, b"FireLoop");
    // Constructor values the block leaves alone.
    assert_eq!(
        (flammable.burned_delay, flammable.flame_damage_limit),
        (0, 20.0)
    );
    assert_eq!(flammable.flame_damage_expiration_delay, 60);
    let ModuleData::LifetimeUpdate(lifetime) = module_data(&data, b"Factory", 1) else {
        panic!()
    };
    // Durations round up to whole frames.
    assert_eq!((lifetime.min_frames, lifetime.max_frames), (30, 31));
    let ModuleData::ProductionUpdate(production) = module_data(&data, b"Factory", 2) else {
        panic!()
    };
    assert_eq!(
        (production.max_queue_entries, production.door_opening_time),
        (5, 3)
    );
    let quantities: Vec<_> = production
        .quantity_modifiers
        .iter()
        .map(|q| (q.template_name.as_slice(), q.quantity))
        .collect();
    assert_eq!(quantities, [(&b"Ranger"[..], 2), (&b"Redguard"[..], 1)]);
    // Plain names replace the default `DISABLED_HELD`.
    assert_eq!(production.disabled_types_to_process, 0b1100);
    let ModuleData::ProductionUpdate(defaults) = module_data(&data, b"Factory", 4) else {
        panic!()
    };
    assert_eq!(defaults.max_queue_entries, 9);
    assert_eq!(defaults.disabled_types_to_process, 1 << 3);

    let ModuleData::TransitionDamageFx(fx) = module_data(&data, b"Factory", 3) else {
        panic!()
    };
    let damaged = &fx.fx_list[1][0];
    assert_eq!(damaged.effect, Some(name_key(&data, b"FX_A")));
    assert!(!damaged.loc_info.is_bone);
    assert_eq!(damaged.loc_info.loc, [1.0, -2.0, 3.5]);
    let ocl = &fx.ocl[2][11];
    assert_eq!(ocl.effect, Some(name_key(&data, b"OCL_A")));
    assert!(ocl.loc_info.is_bone && ocl.loc_info.random_bone);
    assert_eq!(ocl.loc_info.bone_name, b"Smoke");
    // A location replaces a bone but keeps its name.
    let particles = &fx.particle_system[3][9];
    assert_eq!(particles.effect, b"FireSmall");
    assert!(!particles.loc_info.is_bone);
    assert_eq!(particles.loc_info.bone_name, b"Fire");
    assert_eq!(particles.loc_info.loc, [0.0, 0.0, 9.0]);
    let flame = damage_type_from_name(b"FLAME").unwrap();
    assert_eq!(fx.damage_ocl_types, 1 << flame);
    assert_eq!(fx.damage_fx_types, fields::ALL_DAMAGE_TYPES);
    let ModuleData::TransitionDamageFx(empty) = module_data(&data, b"Factory", 5) else {
        panic!()
    };
    assert_eq!(empty.damage_particle_types, fields::ALL_DAMAGE_TYPES);
    assert!(empty
        .fx_list
        .iter()
        .flatten()
        .all(|info| info.effect.is_none()));
}

#[test]
fn update_and_damage_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = ProductionUpdate M\n    QuantityModifier = Ranger x\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = ProductionUpdate M\n    DisabledTypesToProcess = DISABLED_BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = LifetimeUpdate M\n    MinLifetime = soon\n  End",
            IniErrorKind::InvalidData,
        ),
        // The original's comments spell the label `BoneRandom`; its code
        // does not accept that.
        (
            "Behavior = TransitionDamageFX M\n    DamagedFXList1 = Bone:B BoneRandom:Yes FXList:F\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = TransitionDamageFX M\n    DamagedOCL1 = Loc: X:0 Y:0 Z:0 FXList:F\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = TransitionDamageFX M\n    DamagedOCL1 = Here: X:0 Y:0 Z:0 OCL:F\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = TransitionDamageFX M\n    DamagedParticleSystem1 = Loc: X:0 Y:0 PSys:F\n  End",
            IniErrorKind::InvalidData,
        ),
        // Only the table's slot numbers and states name fields.
        (
            "Behavior = TransitionDamageFX M\n    DamagedFXList13 = Loc: X:0 Y:0 Z:0 FXList:F\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = TransitionDamageFX M\n    DamagedFXList01 = Loc: X:0 Y:0 Z:0 FXList:F\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = TransitionDamageFX M\n    PristineFXList1 = Loc: X:0 Y:0 Z:0 FXList:F\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = FlammableUpdate M\n    Bogus = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object U{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn detector_topple_and_create_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Science SCIENCE_A
End
Object Tree
  Behavior = StealthDetectorUpdate ModuleTag_01
    DetectionRate = 500
    DetectionRange = 150
    PingSound = Ping
    LoudPingSound = NoSound
    IRParticleSysName = IRGlow
    ExtraRequiredKindOf = INFANTRY
    CanDetectWhileContained = Yes
  End
  Behavior = CommandButtonHuntUpdate ModuleTag_02
    ScanRange = 300
  End
  Behavior = ToppleUpdate ModuleTag_03
    ToppleFX = FX_A
    BounceFX = FX_Missing
    InitialVelocityPercent = 40%
    KillWhenStartToppling = Yes
    StumpName = Stump
  End
  Behavior = VeterancyGainCreate ModuleTag_04
    StartingLevel = elite
    ScienceRequired = SCIENCE_A
  End
  Behavior = GrantUpgradeCreate ModuleTag_05
    UpgradeToGrant = Upgrade_A
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = LockWeaponCreate ModuleTag_06
    SlotToLock = secondary
  End
  Behavior = StealthDetectorUpdate ModuleTag_07
  End
  Behavior = CommandButtonHuntUpdate ModuleTag_08
  End
  Behavior = ToppleUpdate ModuleTag_09
  End
  Behavior = VeterancyGainCreate ModuleTag_10
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ModuleData::StealthDetectorUpdate(detector) = module_data(&data, b"Tree", 0) else {
        panic!()
    };
    assert_eq!(
        (detector.update_rate, detector.detection_range),
        (15, 150.0)
    );
    assert_eq!(detector.ping_sound, b"Ping");
    assert!(detector.loud_ping_sound.is_empty());
    assert_eq!(detector.ir_particle_system, b"IRGlow");
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(detector.extra_detect_kind_of, infantry);
    assert!(detector.can_detect_while_transported && !detector.can_detect_while_garrisoned);
    let ModuleData::CommandButtonHuntUpdate(hunt) = module_data(&data, b"Tree", 1) else {
        panic!()
    };
    assert_eq!((hunt.scan_frames, hunt.scan_range), (30, 300.0));
    let ModuleData::ToppleUpdate(topple) = module_data(&data, b"Tree", 2) else {
        panic!()
    };
    assert_eq!(topple.topple_fx, Some(name_key(&data, b"FX_A")));
    assert_eq!(topple.bounce_fx, None);
    assert_eq!(topple.initial_velocity_percent, 40.0 * 0.01);
    assert!(topple.kill_when_start_toppled && topple.kill_when_toppled);
    assert_eq!(topple.stump_name, b"Stump");
    let ModuleData::VeterancyGainCreate(veterancy) = module_data(&data, b"Tree", 3) else {
        panic!()
    };
    assert_eq!(veterancy.starting_level, 2);
    assert_eq!(veterancy.science_required, name_key(&data, b"SCIENCE_A"));
    let ModuleData::GrantUpgradeCreate(grant) = module_data(&data, b"Tree", 4) else {
        panic!()
    };
    assert_eq!(grant.upgrade_name, b"Upgrade_A");
    let constructing = OBJECT_STATUS_NAMES
        .iter()
        .position(|n| *n == "UNDER_CONSTRUCTION")
        .unwrap();
    assert_eq!(grant.exempt_status, 1 << constructing);
    let ModuleData::LockWeaponCreate(lock) = module_data(&data, b"Tree", 5) else {
        panic!()
    };
    assert_eq!(lock.slot_to_lock, 1);

    // Constructor values.
    let ModuleData::StealthDetectorUpdate(detector) = module_data(&data, b"Tree", 6) else {
        panic!()
    };
    assert_eq!(detector.update_rate, 1);
    let ModuleData::CommandButtonHuntUpdate(hunt) = module_data(&data, b"Tree", 7) else {
        panic!()
    };
    assert_eq!((hunt.scan_frames, hunt.scan_range), (30, 9999.0));
    let ModuleData::ToppleUpdate(topple) = module_data(&data, b"Tree", 8) else {
        panic!()
    };
    assert_eq!(
        (
            topple.initial_velocity_percent,
            topple.initial_accel_percent,
            topple.bounce_velocity_percent
        ),
        (0.2, 0.01, 0.3)
    );
    assert!(topple.kill_when_toppled && !topple.kill_when_start_toppled);
    let ModuleData::VeterancyGainCreate(veterancy) = module_data(&data, b"Tree", 9) else {
        panic!()
    };
    assert_eq!(
        (veterancy.starting_level, veterancy.science_required),
        (0, iron_dunes_data::science::SCIENCE_INVALID)
    );
}

#[test]
fn detector_topple_and_create_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = VeterancyGainCreate M\n    StartingLevel = ROOKIE\n  End",
            IniErrorKind::InvalidData,
        ),
        // The science must exist.
        (
            "Behavior = VeterancyGainCreate M\n    ScienceRequired = SCIENCE_Z\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = LockWeaponCreate M\n    SlotToLock = QUATERNARY\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = GrantUpgradeCreate M\n    ExemptStatus = BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = StealthDetectorUpdate M\n    ExtraForbiddenKindOf = BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = CommandButtonHuntUpdate M\n    Bogus = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = ToppleUpdate M\n    KillWhenToppled = Yes\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object V{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn weapon_poison_exit_and_healing_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Barracks
  Behavior = PoisonedBehavior ModuleTag_01
    PoisonDamageInterval = 100
    PoisonDuration = 3000
  End
  Behavior = FireWeaponWhenDeadBehavior ModuleTag_02
    DeathWeapon = W_A
    StartsActive = Yes
    TriggeredBy = Upgrade_A
    DeathTypes = NONE +CRUSHED
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_03
    UnitCreatePoint = X:1 Y:2 Z:3
    UseSpawnRallyPoint = Yes
  End
  Behavior = FireWeaponUpdate ModuleTag_04
    Weapon = W_Missing
    InitialDelay = 1000
  End
  Behavior = AutoFindHealingUpdate ModuleTag_05
    ScanRate = 1000
    AlwaysHeal = 0.5
  End
  Behavior = BaseRegenerateUpdate ModuleTag_06
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ModuleData::PoisonedBehavior(poison) = module_data(&data, b"Barracks", 0) else {
        panic!()
    };
    assert_eq!(
        (poison.poison_damage_interval, poison.poison_duration),
        (3, 90)
    );
    let ModuleData::FireWeaponWhenDeadBehavior(dead) = module_data(&data, b"Barracks", 1) else {
        panic!()
    };
    assert_eq!(dead.death_weapon, Some(name_key(&data, b"W_A")));
    assert!(dead.initially_active);
    assert_eq!(
        dead.upgrade_mux.activation_upgrade_names,
        [b"Upgrade_A".to_vec()]
    );
    assert_eq!(dead.die_mux.death_types, 1 << 2);
    let ModuleData::DefaultProductionExitUpdate(exit) = module_data(&data, b"Barracks", 2) else {
        panic!()
    };
    assert_eq!(
        exit.unit_create_point,
        Coord3D {
            x: 1.0,
            y: 2.0,
            z: 3.0
        }
    );
    assert_eq!(exit.natural_rally_point, Coord3D::default());
    assert!(exit.use_spawn_rally_point);
    let ModuleData::FireWeaponUpdate(fire) = module_data(&data, b"Barracks", 3) else {
        panic!()
    };
    assert_eq!((fire.weapon, fire.initial_delay_frames), (None, 30));
    let ModuleData::AutoFindHealingUpdate(healing) = module_data(&data, b"Barracks", 4) else {
        panic!()
    };
    assert_eq!(
        (
            healing.scan_frames,
            healing.scan_range,
            healing.never_heal,
            healing.always_heal
        ),
        (30, 0.0, 0.95, 0.5)
    );
    assert_eq!(module_data(&data, b"Barracks", 5), &ModuleData::NoFields);
}

#[test]
fn weapon_poison_exit_and_healing_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = DefaultProductionExitUpdate M\n    UnitCreatePoint = X:1 Y:2\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = FireWeaponWhenDeadBehavior M\n    DeathTypes = BOGUS\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = PoisonedBehavior M\n    PoisonDuration = soon\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = BaseRegenerateUpdate M\n    Bogus = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = AutoFindHealingUpdate M\n    ScanRadius = 1\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object P{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn special_power_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Science SCIENCE_A
End
Object Command
  Behavior = OCLSpecialPower ModuleTag_01
    SpecialPowerTemplate = SP_A
    OCL = OCL_A
    UpgradeOCL = SCIENCE_A OCL_Missing
    UpgradeOCL = SCIENCE_A OCL_A
    CreateLocation = create_at_location
    InitiateSound = Launch
    StartsPaused = Yes
  End
  Behavior = SpecialAbility ModuleTag_02
    SpecialPowerTemplate = SP_Missing
    UpdateModuleStartsAttack = Yes
  End
  Behavior = CashHackSpecialPower ModuleTag_03
    MoneyAmount = 1000
    UpgradeMoneyAmount = SCIENCE_A 2000
  End
  Behavior = CashBountyPower ModuleTag_04
    Bounty = 20%
  End
  Behavior = SpyVisionSpecialPower ModuleTag_05
    BaseDuration = 1000
  End
  Behavior = FireWeaponPower ModuleTag_06
  End
  Behavior = BaikonurLaunchPower ModuleTag_07
    DetonationObject = Boom
  End
  Behavior = DefectorSpecialPower ModuleTag_08
    FatCursorRadius = 20
  End
  Behavior = CleanupAreaPower ModuleTag_09
    MaxMoveDistanceFromLocation = 50
  End
  Behavior = OCLSpecialPower ModuleTag_10
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ModuleData::OclSpecialPower(ocl) = module_data(&data, b"Command", 0) else {
        panic!()
    };
    assert_eq!(ocl.power.special_power.as_deref(), Some(&b"SP_A"[..]));
    assert_eq!(ocl.power.initiate_sound, b"Launch");
    assert!(ocl.power.starts_paused && !ocl.power.update_module_starts_attack);
    assert_eq!(ocl.default_ocl, Some(name_key(&data, b"OCL_A")));
    let science = name_key(&data, b"SCIENCE_A");
    let upgrades: Vec<_> = ocl.upgrade_ocl.iter().map(|u| (u.science, u.ocl)).collect();
    assert_eq!(
        upgrades,
        [(science, None), (science, Some(name_key(&data, b"OCL_A")))]
    );
    assert_eq!(ocl.create_loc, 2);
    let ModuleData::SpecialPower(ability) = module_data(&data, b"Command", 1) else {
        panic!()
    };
    assert_eq!(ability.special_power, None);
    assert!(ability.update_module_starts_attack);
    let ModuleData::CashHackSpecialPower(hack) = module_data(&data, b"Command", 2) else {
        panic!()
    };
    assert_eq!(hack.default_amount_to_steal, 1000);
    assert_eq!(
        (hack.upgrades[0].science, hack.upgrades[0].amount_to_steal),
        (science, 2000)
    );
    let ModuleData::CashBountyPower(bounty) = module_data(&data, b"Command", 3) else {
        panic!()
    };
    assert_eq!(bounty.default_bounty, 20.0 * 0.01);
    let ModuleData::SpyVisionSpecialPower(spy) = module_data(&data, b"Command", 4) else {
        panic!()
    };
    assert_eq!((spy.base_duration, spy.max_duration), (30, 0));
    let ModuleData::FireWeaponPower(fire) = module_data(&data, b"Command", 5) else {
        panic!()
    };
    assert_eq!(fire.max_shots_to_fire, 1);
    let ModuleData::BaikonurLaunchPower(launch) = module_data(&data, b"Command", 6) else {
        panic!()
    };
    assert_eq!(launch.detonation_object, b"Boom");
    let ModuleData::DefectorSpecialPower(defector) = module_data(&data, b"Command", 7) else {
        panic!()
    };
    assert_eq!(defector.fat_cursor_radius, 20.0);
    let ModuleData::CleanupAreaPower(cleanup) = module_data(&data, b"Command", 8) else {
        panic!()
    };
    assert_eq!(cleanup.cleanup_move_range, 50.0);
    let ModuleData::OclSpecialPower(defaults) = module_data(&data, b"Command", 9) else {
        panic!()
    };
    assert_eq!((defaults.create_loc, defaults.default_ocl), (0, None));
}

#[test]
fn special_power_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = OCLSpecialPower M\n    CreateLocation = ANYWHERE\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = OCLSpecialPower M\n    UpgradeOCL = SCIENCE_Z OCL_A\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = CashHackSpecialPower M\n    UpgradeMoneyAmount = SCIENCE_Z 5\n  End",
            IniErrorKind::InvalidData,
        ),
        // Compiled out of the original.
        (
            "Behavior = CashBountyPower M\n    UpgradeBounty = SCIENCE_A 5%\n  End",
            IniErrorKind::UnknownToken,
        ),
        // The community tree's addition; EA's table lacks it.
        (
            "Behavior = SpecialAbility M\n    StartsReady = Yes\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = FireWeaponPower M\n    MaxShotsToFire = many\n  End",
            IniErrorKind::InvalidData,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object S{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn ability_countermeasure_railroad_and_slave_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Train
  Behavior = SpecialAbilityUpdate ModuleTag_01
    SpecialPowerTemplate = SP_A
    PackTime = 1000
    TriggerSound = Click
    ApproachRequiresLOS = No
  End
  Behavior = CountermeasuresBehavior ModuleTag_02
    VolleySize = 2
    VolleyArcAngle = 90
    EvasionRate = 30%
    TriggeredBy = Upgrade_A
  End
  Behavior = HeightDieUpdate ModuleTag_03
    TargetHeight = 5
  End
  Behavior = RailroadBehavior ModuleTag_04
    Mass = 50
    CarriageTemplateName = Car1 Car2
    CarriageTemplateName = Car3
    SpeedMax = 10
    WhistleSound = Toot
  End
  Behavior = SlavedUpdate ModuleTag_05
    RepairRange = 40
    RepairWhenBelowHealth% = 50
    RepairMinReadyTime = 1000
  End
  Behavior = SpecialAbilityUpdate ModuleTag_06
  End
  Behavior = HeightDieUpdate ModuleTag_07
  End
  Behavior = RailroadBehavior ModuleTag_08
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ModuleData::SpecialAbilityUpdate(ability) = module_data(&data, b"Train", 0) else {
        panic!()
    };
    assert_eq!(ability.special_power.as_deref(), Some(&b"SP_A"[..]));
    assert_eq!(ability.pack_time, 30);
    assert_eq!(ability.trigger_sound, b"Click");
    assert!(!ability.approach_requires_los);
    let ModuleData::CountermeasuresBehavior(counter) = module_data(&data, b"Train", 1) else {
        panic!()
    };
    assert_eq!(counter.volley_size, 2);
    assert!((counter.volley_arc_angle - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    assert_eq!(counter.evasion_rate, 30.0 * 0.01);
    assert_eq!(counter.volley_velocity_factor, 1.0);
    assert_eq!(
        counter.upgrade_mux.activation_upgrade_names,
        [b"Upgrade_A".to_vec()]
    );
    let ModuleData::HeightDieUpdate(height) = module_data(&data, b"Train", 2) else {
        panic!()
    };
    assert_eq!(height.target_height_above_terrain, 5.0);
    assert_eq!(height.destroy_attached_particles_at_height, -1.0);
    let ModuleData::RailroadBehavior(railroad) = module_data(&data, b"Train", 3) else {
        panic!()
    };
    // The physics table comes first.
    assert_eq!(railroad.physics.mass, 50.0);
    assert_eq!(railroad.carriage_template_names.len(), 3);
    assert_eq!((railroad.speed_max, railroad.braking), (10.0, 0.99));
    assert_eq!(railroad.whistle_sound, b"Toot");
    let ModuleData::SlavedUpdate(slaved) = module_data(&data, b"Train", 4) else {
        panic!()
    };
    assert_eq!(
        (
            slaved.repair_range,
            slaved.repair_when_health_below_percentage,
            slaved.min_ready_frames
        ),
        (40, 50, 30)
    );

    let ModuleData::SpecialAbilityUpdate(ability) = module_data(&data, b"Train", 5) else {
        panic!()
    };
    assert_eq!(ability.start_ability_range, 10_000_000.0);
    assert_eq!(
        (
            ability.max_special_objects,
            ability.effect_value,
            ability.skill_points_for_triggering
        ),
        (1, 1, -1)
    );
    assert!(ability.approach_requires_los && ability.need_to_face_target);
    let ModuleData::RailroadBehavior(railroad) = module_data(&data, b"Train", 7) else {
        panic!()
    };
    assert_eq!(
        (railroad.physics.mass, railroad.wait_at_station_time),
        (1.0, 150)
    );
}

#[test]
fn laser_update_is_a_client_update() {
    let mut data = GameData::default();
    let text = "\
Object Laser
  ClientUpdate = LaserUpdate ModuleTag_01
    MuzzleParticleSystem = Flare
    PunchThroughScalar = 1.5
  End
End
";
    assert_eq!(load(&mut data, text), Ok(()));
    let template = data.things.find(b"Laser").unwrap();
    let ModuleData::LaserUpdate(laser) =
        &data.things.module_data[template.client_update_modules[0].data].data
    else {
        panic!()
    };
    assert_eq!(laser.particle_system_name, b"Flare");
    assert_eq!(laser.punch_through_scalar, 1.5);
    let text = "Object Laser2\n  Behavior = LaserUpdate M\n  End\nEnd\n";
    assert_eq!(
        load(&mut data, text).map_err(|e| e.0),
        Err(IniErrorKind::InvalidData)
    );
}

#[test]
fn ability_countermeasure_railroad_and_slave_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = RailroadBehavior M\n    Mass = 0\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = SpecialAbilityUpdate M\n    MaxSpecialObjects = lots\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = CountermeasuresBehavior M\n    DeathTypes = ALL\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = SlavedUpdate M\n    RepairWhenBelowHealth = 50\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object R{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn dock_exit_projectile_and_minefield_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Depot
  Behavior = RepairDockUpdate ModuleTag_01
    NumberApproachPositions = -1
    TimeForFullHeal = 1500
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_02
    AllowsPassthrough = No
    StartingBoxes = 40
  End
  Behavior = RailedTransportDockUpdate ModuleTag_03
    PullInsideDuration = 100
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_04
  End
  Behavior = QueueProductionExitUpdate ModuleTag_05
    UnitCreatePoint = X:1 Y:2 Z:0
    ExitDelay = 300
    InitialBurst = 2
  End
  Behavior = SupplyCenterProductionExitUpdate ModuleTag_06
    GrantTemporaryStealth = 1000
  End
  Behavior = SpawnPointProductionExitUpdate ModuleTag_07
    SpawnPointBoneName = Spawn
  End
  Behavior = DumbProjectileBehavior ModuleTag_08
    FirstPercentIndent = 30%
    GarrisonHitKillFX = FX_A
    FlightPathAdjustDistPerSecond = 60
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_09
    MineName = Mine
    MinesPerSquareFoot = 0.02
    RandomJitter = 10%
    TriggeredBy = Upgrade_A
  End
  Behavior = PointDefenseLaserUpdate ModuleTag_10
    WeaponTemplate = W_A
    PrimaryTargetTypes = INFANTRY
    ScanRate = 100
  End
  Behavior = MobMemberSlavedUpdate ModuleTag_11
    CatchUpCrisisBailTime = 20
  End
  Behavior = DumbProjectileBehavior ModuleTag_12
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ModuleData::RepairDockUpdate(repair) = module_data(&data, b"Depot", 0) else {
        panic!()
    };
    assert_eq!(repair.dock.number_approach_positions, -1);
    assert!(repair.dock.is_allow_passthrough);
    assert_eq!(repair.frames_for_full_heal, 45.0);
    let ModuleData::SupplyWarehouseDockUpdate(warehouse) = module_data(&data, b"Depot", 1) else {
        panic!()
    };
    assert!(!warehouse.dock.is_allow_passthrough);
    assert_eq!(
        (warehouse.starting_boxes, warehouse.delete_when_empty),
        (40, false)
    );
    let ModuleData::RailedTransportDockUpdate(railed) = module_data(&data, b"Depot", 2) else {
        panic!()
    };
    assert_eq!(
        (railed.pull_inside_duration, railed.tolerance_distance),
        (3, 50.0)
    );
    let ModuleData::SupplyCenterDockUpdate(center) = module_data(&data, b"Depot", 3) else {
        panic!()
    };
    assert_eq!(center.grant_temporary_stealth_frames, 0);
    let ModuleData::QueueProductionExitUpdate(queue) = module_data(&data, b"Depot", 4) else {
        panic!()
    };
    assert_eq!(
        (
            queue.unit_create_point.x,
            queue.exit_delay,
            queue.initial_burst
        ),
        (1.0, 9, 2)
    );
    let ModuleData::SupplyCenterProductionExitUpdate(exit) = module_data(&data, b"Depot", 5) else {
        panic!()
    };
    assert_eq!(exit.grant_temporary_stealth_frames, 30);
    let ModuleData::SpawnPointProductionExitUpdate(spawn) = module_data(&data, b"Depot", 6) else {
        panic!()
    };
    assert_eq!(spawn.spawn_point_bone_name, b"Spawn");
    let ModuleData::DumbProjectileBehavior(projectile) = module_data(&data, b"Depot", 7) else {
        panic!()
    };
    assert_eq!(projectile.first_percent_indent, 30.0 * 0.01);
    assert_eq!(
        projectile.garrison_hit_kill_fx,
        Some(name_key(&data, b"FX_A"))
    );
    assert_eq!(projectile.flight_path_adjust_dist_per_frame, 2.0);
    let ModuleData::GenerateMinefieldBehavior(minefield) = module_data(&data, b"Depot", 8) else {
        panic!()
    };
    assert_eq!(minefield.mine_name, b"Mine");
    // Values from `GameData.ini` apply only when the block leaves them out.
    assert_eq!(minefield.mines_per_square_foot(0.01), 0.02);
    assert_eq!(minefield.distance_around_object(40.0), 40.0);
    assert_eq!(minefield.random_jitter, 10.0 * 0.01);
    assert!(minefield.border_only && minefield.smart_border_skip_interior);
    assert_eq!(
        minefield.upgrade_mux.activation_upgrade_names,
        [b"Upgrade_A".to_vec()]
    );
    let ModuleData::PointDefenseLaserUpdate(laser) = module_data(&data, b"Depot", 9) else {
        panic!()
    };
    assert_eq!(laser.weapon, Some(name_key(&data, b"W_A")));
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(
        (laser.primary_target_kind_of, laser.scan_frames),
        (infantry, 3)
    );
    let ModuleData::MobMemberSlavedUpdate(mob) = module_data(&data, b"Depot", 10) else {
        panic!()
    };
    // Read as a plain count, not a duration.
    assert_eq!(
        (
            mob.catch_up_crisis_bail_time,
            mob.must_catch_up_radius,
            mob.no_need_to_catch_up_radius
        ),
        (20, 50, 25)
    );
    let ModuleData::DumbProjectileBehavior(projectile) = module_data(&data, b"Depot", 11) else {
        panic!()
    };
    assert_eq!(projectile.max_lifespan, 300);
    assert!(projectile.orient_to_flight_path);
}

#[test]
fn dock_exit_projectile_and_minefield_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = QueueProductionExitUpdate M\n    NaturalRallyPoint = X:1 Z:2 Y:0\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = RepairDockUpdate M\n    StartingBoxes = 4\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = GenerateMinefieldBehavior M\n    DeathTypes = ALL\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = PointDefenseLaserUpdate M\n    SecondaryTargetTypes = BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object D{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn spawn_horde_collapse_and_bone_fx_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Tower
  Behavior = SpawnBehavior ModuleTag_01
    SpawnNumber = 3
    SpawnReplaceDelay = 1000
    SpawnTemplateName = Slave_A Slave_B
    SpawnTemplateName = Slave_C
    PropagateDamageTypesToSlavesWhenExisting = NONE +FLAME
    DeathTypes = NONE +BURNED
  End
  Behavior = PropagandaTowerBehavior ModuleTag_02
    Radius = 150
    HealPercentEachSecond = 2%
    PulseFX = FX_A
    UpgradedPulseFX = Missing
  End
  Behavior = DeletionUpdate ModuleTag_03
    MinLifetime = 1000
    MaxLifetime = 2000
  End
  Behavior = HordeUpdate ModuleTag_04
    KindOf = INFANTRY
    Count = 5
    Action = horde
    FlagSubObjectNames = Flag_A Flag_B
    FlagSubObjectNames = Flag_C
  End
  Behavior = AnimationSteeringUpdate ModuleTag_05
    MinTransitionTime = 100
  End
  Behavior = AutoDepositUpdate ModuleTag_06
    DepositTiming = 2000
    DepositAmount = 20
    UpgradedBoost = UpgradeType:Upgrade_A Boost:10
    UpgradedBoost = upgradetype:Upgrade_B boost:-5
  End
  Behavior = StructureCollapseUpdate ModuleTag_07
    MinBurstDelay = 100
    OCL = INITIAL OCL_A Missing
    FXList = final FX_A
    FXList = FINAL FX_A
  End
  Behavior = ParkingPlaceBehavior ModuleTag_08
    NumRows = 2
    NumCols = 3
    HasRunways = Yes
    HealAmountPerSecond = 25
  End
  Behavior = RadarUpdate ModuleTag_09
    RadarExtendTime = 100
  End
  Behavior = BoneFXUpdate ModuleTag_10
    DamageParticleTypes = NONE +FLAME
    PristineParticleSystem1 = Bone:Smoke01 OnlyOnce:No 100 200 PSys:SmokeSmall
    RubbleFXList8 = bone:Boom OnlyOnce:Yes 0 0 FXList:FX_A
    DamagedOCL2 = Bone:Debris OnlyOnce:Yes 0 0 OCL:Missing
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let flame = damage_type_from_name(b"FLAME").unwrap();
    let ModuleData::SpawnBehavior(spawn) = module_data(&data, b"Tower", 0) else {
        panic!()
    };
    assert_eq!((spawn.spawn_number, spawn.spawn_replace_delay), (3, 30));
    assert_eq!(
        spawn.spawn_template_names,
        [
            b"Slave_A".to_vec(),
            b"Slave_B".to_vec(),
            b"Slave_C".to_vec()
        ]
    );
    assert_eq!(spawn.damage_types_to_propagate_to_slaves, 1 << flame);
    let burned = DEATH_NAMES.iter().position(|n| *n == "BURNED").unwrap();
    assert_eq!(spawn.die_mux.death_types, 1 << burned);
    let ModuleData::PropagandaTowerBehavior(tower) = module_data(&data, b"Tower", 1) else {
        panic!()
    };
    assert_eq!(
        (
            tower.scan_radius,
            tower.scan_delay,
            tower.auto_heal_percent_per_second,
            tower.upgraded_auto_heal_percent_per_second
        ),
        (150.0, 100, 0.02, 0.02)
    );
    assert_eq!(tower.pulse_fx, Some(name_key(&data, b"FX_A")));
    assert_eq!(tower.upgraded_pulse_fx, None);
    let ModuleData::DeletionUpdate(deletion) = module_data(&data, b"Tower", 2) else {
        panic!()
    };
    assert_eq!((deletion.min_frames, deletion.max_frames), (30, 60));
    let ModuleData::HordeUpdate(horde) = module_data(&data, b"Tower", 3) else {
        panic!()
    };
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(
        (
            horde.kind_of,
            horde.min_count,
            horde.update_rate,
            horde.action
        ),
        (infantry, 5, 30, 0)
    );
    assert!(horde.allies_only && horde.allowed_nationalism && !horde.exact_match);
    // Each line replaces the names.
    assert_eq!(horde.flag_sub_obj_names, [b"Flag_C".to_vec()]);
    let ModuleData::AnimationSteeringUpdate(steering) = module_data(&data, b"Tower", 4) else {
        panic!()
    };
    assert_eq!(steering.transition_frames, 3);
    let ModuleData::AutoDepositUpdate(deposit) = module_data(&data, b"Tower", 5) else {
        panic!()
    };
    assert_eq!((deposit.deposit_frame, deposit.deposit_amount), (60, 20));
    assert!(deposit.is_actual_money);
    let boosts: Vec<_> = deposit
        .upgrade_boost
        .iter()
        .map(|pair| (pair.upgrade_type.as_slice(), pair.amount))
        .collect();
    assert_eq!(
        boosts,
        [(b"Upgrade_A".as_slice(), 10), (b"Upgrade_B".as_slice(), -5)]
    );
    let ModuleData::StructureCollapseUpdate(collapse) = module_data(&data, b"Tower", 6) else {
        panic!()
    };
    assert_eq!((collapse.min_burst_delay, collapse.max_burst_delay), (3, 0));
    assert_eq!(collapse.ocls[0], [Some(name_key(&data, b"OCL_A")), None]);
    let fx = Some(name_key(&data, b"FX_A"));
    assert_eq!(collapse.fxs[3], [fx, fx]);
    assert_eq!(collapse.fx_count, [1; 4]);
    let ModuleData::ParkingPlaceBehavior(parking) = module_data(&data, b"Tower", 7) else {
        panic!()
    };
    assert_eq!(
        (parking.num_rows, parking.num_cols, parking.heal_amount),
        (2, 3, 25.0)
    );
    assert!(parking.has_runways && !parking.park_in_hangars);
    let ModuleData::RadarUpdate(radar) = module_data(&data, b"Tower", 8) else {
        panic!()
    };
    assert_eq!(radar.radar_extend_time, 3.0);
    let ModuleData::BoneFXUpdate(bone) = module_data(&data, b"Tower", 9) else {
        panic!()
    };
    assert_eq!(bone.damage_particle_types, 1 << flame);
    assert_eq!(bone.damage_fx_types, fields::ALL_DAMAGE_TYPES);
    let smoke = &bone.particle_system[0][0];
    assert_eq!(
        (
            smoke.effect.as_slice(),
            smoke.bone_name.as_slice(),
            smoke.only_once
        ),
        (b"SmokeSmall".as_slice(), b"Smoke01".as_slice(), false)
    );
    assert_eq!(
        smoke.delay,
        fields::RandomVariable {
            low: 3.0,
            high: 6.0,
            distribution: fields::UNIFORM
        }
    );
    assert_eq!(bone.fx_list[3][7].effect, fx);
    assert_eq!(bone.fx_list[3][7].bone_name, b"Boom");
    assert_eq!(bone.ocl[1][1].effect, None);
    assert_eq!(bone.ocl[1][1].bone_name, b"Debris");
    // Slots left out keep their defaults.
    assert!(bone.ocl[0][0].only_once);
    assert_eq!(bone.ocl[0][0].delay, fields::RandomVariable::default());
}

#[test]
fn spawn_horde_collapse_and_bone_fx_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = StructureCollapseUpdate M\n    OCL = MIDDLE OCL_A\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = AutoDepositUpdate M\n    UpgradedBoost = Upgrade:Upgrade_A Boost:10\n  End",
            IniErrorKind::InvalidData,
        ),
        // EA crashes on the missing label.
        (
            "Behavior = AutoDepositUpdate M\n    UpgradedBoost = UpgradeType:Upgrade_A\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = AutoDepositUpdate M\n    UpgradedBoost = UpgradeType:Upgrade_A Boost:lots\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = HordeUpdate M\n    Action = MOB\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = BoneFXUpdate M\n    PristineFXList1 = Loc: X:0 Y:0 Z:0 OnlyOnce:Yes 0 0 FXList:FX_A\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = BoneFXUpdate M\n    PristineFXList1 = Bone:A OnlyOnce:Yes 0 0 OCL:FX_A\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = BoneFXUpdate M\n    PristineFXList9 = Bone:A OnlyOnce:Yes 0 0 FXList:FX_A\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = BoneFXUpdate M\n    PristineFXList01 = Bone:A OnlyOnce:Yes 0 0 FXList:FX_A\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = PropagandaTowerBehavior M\n    DeathTypes = ALL\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object T{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn crate_bridge_superweapon_and_trap_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Science SCIENCE_A
End
Object Cannon
  Behavior = ConvertToCarBombCrateCollide ModuleTag_01
    RequiredKindOf = INFANTRY
    PickupScience = SCIENCE_A
    ExecuteAnimation = Anim_A
    FXList = FX_A
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_02
    SpecialPowerTemplate = SP_A
    BeginChargeTime = 1000
    FireBoneName = FireBone
    GroundHitFX = FX_A
    DamageType = flame
  End
  Behavior = BridgeBehavior ModuleTag_03
    LateralScaffoldSpeed = 60
    BridgeDieFX = FX:FX_A Delay:1000 Bone:Bone01
    BridgeDieOCL = ocl:Missing delay:0
  End
  Behavior = MissileLauncherBuildingUpdate ModuleTag_04
    DoorOpenTime = 100
    DoorClosedFX = FX_A
    DoorOpenIdleAudio = Hum
  End
  Behavior = RadiusDecalUpdate ModuleTag_05
  End
  Behavior = SpectreGunshipUpdate ModuleTag_06
    HowitzerWeaponTemplate = W_A
    OrbitTime = 2000
    AttackAreaDecal
      Texture = Decal_A
    End
  End
  Behavior = CleanupHazardUpdate ModuleTag_07
    WeaponSlot = secondary
    ScanRate = 100
  End
  Behavior = DemoTrapUpdate ModuleTag_08
    ProximityModeWeaponSlot = TERTIARY
    IgnoreTargetTypes = INFANTRY
    DetonationWeapon = W_A
  End
  Behavior = DynamicShroudClearingRangeUpdate ModuleTag_09
    GrowTime = 1000
    FinalVision = 50
    GridDecalTemplate
      Texture = Grid
    End
  End
  Behavior = HealCrateCollide ModuleTag_10
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    let fx = Some(name_key(&data, b"FX_A"));
    let ModuleData::ConvertToCarBombCrateCollide(car_bomb) = module_data(&data, b"Cannon", 0)
    else {
        panic!()
    };
    assert_eq!(car_bomb.crate_collide.kind_of, infantry);
    assert_eq!(
        car_bomb.crate_collide.pickup_science,
        name_key(&data, b"SCIENCE_A")
    );
    assert_eq!(
        car_bomb.crate_collide.execution_animation_template,
        b"Anim_A"
    );
    assert!(car_bomb.crate_collide.execute_animation_fades);
    assert_eq!(car_bomb.fx_list, fx);
    let ModuleData::ParticleUplinkCannonUpdate(cannon) = module_data(&data, b"Cannon", 1) else {
        panic!()
    };
    assert_eq!(cannon.special_power.as_deref(), Some(b"SP_A".as_slice()));
    assert_eq!(cannon.begin_charge_frames, 30);
    assert_eq!(cannon.fire_bone_name, b"FireBone");
    assert_eq!(cannon.ground_hit_fx, fx);
    assert_eq!(cannon.damage_type, damage_type_from_name(b"FLAME").unwrap());
    let lasered = DEATH_NAMES.iter().position(|n| *n == "LASERED").unwrap();
    assert_eq!(cannon.death_type, lasered);
    assert_eq!(
        (
            cannon.frames_between_launch_fx_refresh,
            cannon.double_click_to_fast_drive_delay,
            cannon.scorch_mark_scalar
        ),
        (30, 500, 1.0)
    );
    let ModuleData::BridgeBehavior(bridge) = module_data(&data, b"Cannon", 2) else {
        panic!()
    };
    assert_eq!(
        (
            bridge.lateral_scaffold_speed,
            bridge.vertical_scaffold_speed
        ),
        (2.0, 1.0)
    );
    assert_eq!(bridge.fx[0].effect, fx);
    assert_eq!(bridge.fx[0].time_and_location_info.delay, 30);
    assert_eq!(bridge.fx[0].time_and_location_info.bone_name, b"Bone01");
    assert_eq!(bridge.ocl[0].effect, None);
    assert!(bridge.ocl[0].time_and_location_info.bone_name.is_empty());
    let ModuleData::MissileLauncherBuildingUpdate(launcher) = module_data(&data, b"Cannon", 3)
    else {
        panic!()
    };
    assert_eq!((launcher.door_open_time, launcher.closed_fx), (3, fx));
    assert_eq!(launcher.open_idle_audio, b"Hum");
    assert_eq!(*module_data(&data, b"Cannon", 4), ModuleData::NoFields);
    let ModuleData::SpectreGunshipUpdate(spectre) = module_data(&data, b"Cannon", 5) else {
        panic!()
    };
    assert_eq!(spectre.howitzer_weapon, Some(name_key(&data, b"W_A")));
    assert_eq!(
        (
            spectre.orbit_frames,
            spectre.howitzer_firing_rate,
            spectre.attack_area_radius
        ),
        (60, 10, 200.0)
    );
    assert_eq!(spectre.attack_area_decal.name, b"Decal_A");
    let ModuleData::CleanupHazardUpdate(cleanup) = module_data(&data, b"Cannon", 6) else {
        panic!()
    };
    assert_eq!((cleanup.weapon_slot, cleanup.scan_frames), (1, 3));
    let ModuleData::DemoTrapUpdate(trap) = module_data(&data, b"Cannon", 7) else {
        panic!()
    };
    assert_eq!(
        (
            trap.proximity_mode_weapon_slot,
            trap.detonation_weapon_slot,
            trap.ignore_kind_of
        ),
        (2, 0, infantry)
    );
    assert_eq!(trap.detonation_weapon, Some(name_key(&data, b"W_A")));
    let ModuleData::DynamicShroudClearingRangeUpdate(shroud) = module_data(&data, b"Cannon", 8)
    else {
        panic!()
    };
    assert_eq!((shroud.grow_time, shroud.final_vision), (30, 50.0));
    assert_eq!(shroud.grid_decal_template.name, b"Grid");
    let ModuleData::CrateCollide(heal) = module_data(&data, b"Cannon", 9) else {
        panic!()
    };
    assert_eq!(
        heal.pickup_science,
        iron_dunes_data::science::SCIENCE_INVALID
    );
}

#[test]
fn crate_bridge_superweapon_and_trap_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = BridgeBehavior M\n    BridgeDieFX = OCL:FX_A Delay:0\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = BridgeBehavior M\n    BridgeDieFX = FX:FX_A Wait:0\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = BridgeBehavior M\n    BridgeDieOCL = OCL:OCL_A Delay:0 Loc:Here\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = CleanupHazardUpdate M\n    WeaponSlot = FOURTH\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = ParticleUplinkCannonUpdate M\n    DeathType = VAPORIZED\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = ShroudCrateCollide M\n    PickupScience = SCIENCE_MISSING\n  End",
            IniErrorKind::InvalidData,
        ),
        // A community-only field.
        (
            "Behavior = HealCrateCollide M\n    AllowMultiPickup = Yes\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = RadiusDecalUpdate M\n    Radius = 5\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object C{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn topple_emp_ocl_and_deployment_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Science SCIENCE_A
End
Object Plant
  Behavior = FireOCLAfterWeaponCooldownUpdate ModuleTag_01
    WeaponSlot = SECONDARY
    OCL = OCL_A
    OCLLifetimeMaxCap = 1000
    TriggeredBy = Upgrade_A
  End
  Behavior = HijackerUpdate ModuleTag_02
    AttachToTargetBone = Driver
  End
  Behavior = StructureToppleUpdate ModuleTag_03
    MinToppleDelay = 100
    DamageFXTypes = NONE +FLAME
    OCL = DELAY OCL_A Missing
    AngleFX = 90 FX_A
    CrushingWeaponName = Crush
    DeathTypes = NONE +TOPPLED
  End
  Behavior = TechBuildingBehavior ModuleTag_04
    PulseFX = FX_A
    PulseFXRate = 500
  End
  Behavior = AssistedTargetingUpdate ModuleTag_05
    AssistingWeaponSlot = TERTIARY
    LaserToTarget = Laser
  End
  Behavior = EMPUpdate ModuleTag_06
    Lifetime = 1000
    EndColor = R:255 G:0 B:0
    DoesNotAffect = ALLIES SELF
    VictimRequiredKindOf = INFANTRY
  End
  Behavior = FloatUpdate ModuleTag_07
    Enabled = Yes
  End
  Behavior = OCLUpdate ModuleTag_08
    FactionOCL = Faction:America OCL:OCL_A
    FactionOCL = faction:China ocl:Missing
    MinDelay = 1000
  End
  Behavior = PowerPlantUpdate ModuleTag_09
    RodsExtendTime = 100
  End
  Behavior = SpectreGunshipDeploymentUpdate ModuleTag_10
    RequiredScience = SCIENCE_A
    GunshipTemplateName = Gunship
    CreateLocation = CREATE_AT_EDGE_NEAR_SOURCE
  End
  Behavior = VeterancyCrateCollide ModuleTag_11
    EffectRange = 100
    IsPilot = Yes
    HumanOnly = Yes
  End
  Behavior = SpectreGunshipDeploymentUpdate ModuleTag_12
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ocl = Some(name_key(&data, b"OCL_A"));
    let fx = Some(name_key(&data, b"FX_A"));
    let ModuleData::FireOCLAfterWeaponCooldownUpdate(cooldown) = module_data(&data, b"Plant", 0)
    else {
        panic!()
    };
    assert_eq!(
        (
            cooldown.weapon_slot,
            cooldown.ocl,
            cooldown.ocl_max_frames,
            cooldown.min_shots_required,
            cooldown.ocl_lifetime_per_second
        ),
        (1, ocl, 30, 1, 1000)
    );
    assert_eq!(
        cooldown.upgrade_mux.activation_upgrade_names,
        [b"Upgrade_A".to_vec()]
    );
    let ModuleData::HijackerUpdate(hijacker) = module_data(&data, b"Plant", 1) else {
        panic!()
    };
    assert_eq!(hijacker.attach_to_bone, b"Driver");
    let ModuleData::StructureToppleUpdate(topple) = module_data(&data, b"Plant", 2) else {
        panic!()
    };
    assert_eq!(
        (topple.min_topple_delay, topple.structural_integrity),
        (3, 0.1)
    );
    assert_eq!(
        topple.damage_fx_types,
        1 << damage_type_from_name(b"FLAME").unwrap()
    );
    assert_eq!(topple.ocls[1], [ocl, None]);
    assert_eq!(topple.angle_fx[0].angle, 90.0 * fields::PI / 180.0);
    assert_eq!(topple.angle_fx[0].fx_list, fx);
    assert_eq!(topple.crushing_weapon_name, b"Crush");
    let toppled = DEATH_NAMES.iter().position(|n| *n == "TOPPLED").unwrap();
    assert_eq!(topple.die_mux.death_types, 1 << toppled);
    let ModuleData::TechBuildingBehavior(tech) = module_data(&data, b"Plant", 3) else {
        panic!()
    };
    assert_eq!((tech.pulse_fx, tech.pulse_fx_rate), (fx, 15));
    let ModuleData::AssistedTargetingUpdate(assisted) = module_data(&data, b"Plant", 4) else {
        panic!()
    };
    assert_eq!((assisted.clip_size, assisted.weapon_slot), (1, 2));
    assert_eq!(assisted.laser_to_target_name, b"Laser");
    let ModuleData::EMPUpdate(emp) = module_data(&data, b"Plant", 5) else {
        panic!()
    };
    assert_eq!((emp.life_frames, emp.effect_radius), (30, 200.0));
    assert_eq!(
        (emp.start_color.red, emp.end_color.red, emp.end_color.green),
        (1.0, 1.0, 0.0)
    );
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(emp.victim_kind_of, infantry);
    assert_eq!(emp.reject_mask.count_ones(), 2);
    let ModuleData::FloatUpdate(float) = module_data(&data, b"Plant", 6) else {
        panic!()
    };
    assert!(float.enabled);
    let ModuleData::OCLUpdate(update) = module_data(&data, b"Plant", 7) else {
        panic!()
    };
    let factions: Vec<_> = update
        .faction_ocl
        .iter()
        .map(|info| (info.faction_name.as_slice(), info.ocl))
        .collect();
    assert_eq!(
        factions,
        [(b"America".as_slice(), ocl), (b"China".as_slice(), None)]
    );
    assert_eq!((update.min_delay, update.ocl), (30, None));
    let ModuleData::PowerPlantUpdate(plant) = module_data(&data, b"Plant", 8) else {
        panic!()
    };
    assert_eq!(plant.rods_extend_time, 3);
    let ModuleData::SpectreGunshipDeploymentUpdate(deploy) = module_data(&data, b"Plant", 9) else {
        panic!()
    };
    assert_eq!(deploy.extra_required_science, name_key(&data, b"SCIENCE_A"));
    assert_eq!(
        (deploy.gunship_template_name.as_slice(), deploy.create_loc),
        (b"Gunship".as_slice(), 0)
    );
    let ModuleData::VeterancyCrateCollide(crate_) = module_data(&data, b"Plant", 10) else {
        panic!()
    };
    assert_eq!(crate_.range_of_effect, 100);
    assert!(crate_.is_pilot && !crate_.adds_owner_veterancy);
    assert!(crate_.crate_collide.is_human_only_pickup);
    let ModuleData::SpectreGunshipDeploymentUpdate(deploy) = module_data(&data, b"Plant", 11)
    else {
        panic!()
    };
    assert_eq!(
        (
            deploy.create_loc,
            deploy.attack_area_radius,
            deploy.gunship_orbit_radius
        ),
        (3, 200.0, 0.0)
    );
}

#[test]
fn topple_emp_ocl_and_deployment_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = StructureToppleUpdate M\n    OCL = BURST OCL_A\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = OCLUpdate M\n    FactionOCL = Side:America OCL:OCL_A\n  End",
            IniErrorKind::InvalidData,
        ),
        // EA crashes on the missing label.
        (
            "Behavior = OCLUpdate M\n    FactionOCL = Faction:America\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = EMPUpdate M\n    DoesNotAffect = FRIENDS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = SpectreGunshipDeploymentUpdate M\n    CreateLocation = CREATE_AT_LOCATION\n  End",
            IniErrorKind::InvalidData,
        ),
        // Fields the gunship update reads but its deployment does not.
        (
            "Behavior = SpectreGunshipDeploymentUpdate M\n    OrbitTime = 100\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = FireOCLAfterWeaponCooldownUpdate M\n    DeathTypes = ALL\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object P{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn crate_and_damage_reaction_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Crates
  Behavior = MoneyCrateCollide ModuleTag_01
    MoneyProvided = 500
    UpgradedBoost = UpgradeType:Upgrade_A Boost:100
    BuildingPickup = Yes
  End
  Behavior = SabotagePowerPlantCrateCollide ModuleTag_02
    SabotagePowerDuration = 1000
  End
  Behavior = SabotageCommandCenterCrateCollide ModuleTag_03
    ForbidOwnerPlayer = Yes
  End
  Behavior = SalvageCrateCollide ModuleTag_04
    WeaponChance = 50%
    MaxMoney = 100
  End
  Behavior = UnitCrateCollide ModuleTag_05
    UnitCount = 3
    UnitName = Ranger
  End
  Behavior = FireWeaponCollide ModuleTag_06
    CollideWeapon = W_A
    RequiredStatus = STEALTHED
    FireOnce = Yes
  End
  Behavior = FireWeaponWhenDamagedBehavior ModuleTag_07
    ReactionWeaponRubble = W_A
    ContinuousWeaponPristine = Missing
    DamageAmount = 10
    ConflictsWith = Upgrade_B
  End
  Behavior = OverchargeBehavior ModuleTag_08
    HealthPercentToDrainPerSecond = 3%
  End
  Behavior = RebuildHoleBehavior ModuleTag_09
    WorkerObjectName = Worker
    WorkerRespawnDelay = 1000
    HoleHealthRegen%PerSecond = 5%
  End
  Behavior = SpyVisionUpdate ModuleTag_10
    SelfPoweredDuration = 1000
    SpyOnKindof = INFANTRY
    TriggeredBy = Upgrade_A
  End
  Behavior = PilotFindVehicleUpdate ModuleTag_11
    ScanRange = 400
  End
  Behavior = ConvertToHijackedVehicleCrateCollide ModuleTag_12
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ModuleData::MoneyCrateCollide(money) = module_data(&data, b"Crates", 0) else {
        panic!()
    };
    assert_eq!(money.money_provided, 500);
    assert_eq!(money.upgrade_boost[0].upgrade_type, b"Upgrade_A");
    assert_eq!(money.upgrade_boost[0].amount, 100);
    assert!(money.crate_collide.is_building_pickup);
    let ModuleData::SabotagePowerPlantCrateCollide(power) = module_data(&data, b"Crates", 1) else {
        panic!()
    };
    assert_eq!(power.power_sabotage_frames, 30);
    // Data classes without fields of their own read the crate table.
    let ModuleData::CrateCollide(command) = module_data(&data, b"Crates", 2) else {
        panic!()
    };
    assert!(command.is_forbid_owner_player);
    let ModuleData::SalvageCrateCollide(salvage) = module_data(&data, b"Crates", 3) else {
        panic!()
    };
    assert_eq!(
        (
            salvage.weapon_chance,
            salvage.level_chance,
            salvage.minimum_money,
            salvage.maximum_money
        ),
        (0.5, 0.25, 25, 100)
    );
    let ModuleData::UnitCrateCollide(unit) = module_data(&data, b"Crates", 4) else {
        panic!()
    };
    assert_eq!(
        (unit.unit_count, unit.unit_type.as_slice()),
        (3, b"Ranger".as_slice())
    );
    let ModuleData::FireWeaponCollide(collide) = module_data(&data, b"Crates", 5) else {
        panic!()
    };
    assert_eq!(collide.collide_weapon, Some(name_key(&data, b"W_A")));
    let stealthed = OBJECT_STATUS_NAMES
        .iter()
        .position(|n| *n == "STEALTHED")
        .unwrap();
    assert_eq!(collide.required_status, 1 << stealthed);
    assert!(collide.fire_once);
    let ModuleData::FireWeaponWhenDamagedBehavior(damaged) = module_data(&data, b"Crates", 6)
    else {
        panic!()
    };
    assert_eq!(
        damaged.reaction_weapon_rubble,
        Some(name_key(&data, b"W_A"))
    );
    assert_eq!(damaged.continuous_weapon_pristine, None);
    assert_eq!(
        (damaged.damage_amount, damaged.damage_types),
        (10.0, fields::ALL_DAMAGE_TYPES)
    );
    assert_eq!(
        damaged.upgrade_mux.conflicting_upgrade_names,
        [b"Upgrade_B".to_vec()]
    );
    let ModuleData::OverchargeBehavior(overcharge) = module_data(&data, b"Crates", 7) else {
        panic!()
    };
    assert_eq!(overcharge.health_percent_to_drain_per_second, 0.03);
    let ModuleData::RebuildHoleBehavior(hole) = module_data(&data, b"Crates", 8) else {
        panic!()
    };
    assert_eq!(
        (
            hole.worker_template_name.as_slice(),
            hole.worker_respawn_delay,
            hole.hole_health_regen_percent_per_second
        ),
        (b"Worker".as_slice(), 30.0, 5.0 * 0.01)
    );
    let ModuleData::SpyVisionUpdate(spy) = module_data(&data, b"Crates", 9) else {
        panic!()
    };
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(
        (spy.self_powered_duration, spy.spy_on_kind_of),
        (30, infantry)
    );
    assert_eq!(
        spy.upgrade_mux.activation_upgrade_names,
        [b"Upgrade_A".to_vec()]
    );
    let ModuleData::PilotFindVehicleUpdate(pilot) = module_data(&data, b"Crates", 10) else {
        panic!()
    };
    assert_eq!((pilot.scan_range, pilot.min_health), (400.0, 0.5));
    assert!(matches!(
        module_data(&data, b"Crates", 11),
        ModuleData::CrateCollide(_)
    ));
}

#[test]
fn crate_and_damage_reaction_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = MoneyCrateCollide M\n    UpgradedBoost = UpgradeType:Upgrade_A\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = FireWeaponCollide M\n    ForbiddenStatus = BOGUS\n  End",
            IniErrorKind::InvalidData,
        ),
        // Collide modules have no upgrade conditions.
        (
            "Behavior = FireWeaponCollide M\n    TriggeredBy = Upgrade_A\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = SabotageFakeBuildingCrateCollide M\n    SabotageDuration = 100\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = RebuildHoleBehavior M\n    HoleHealthRegenPercentPerSecond = 5%\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object K{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn battle_plan_mine_missile_and_geometry_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Center
  Behavior = BattlePlanUpdate ModuleTag_01
    SpecialPowerTemplate = SP_A
    BombardmentPlanAnimationTime = 1000
    ValidMemberKindOf = INFANTRY
    StrategyCenterHoldTheLineMaxHealthChangeType = ADD_CURRENT_HEALTH_TOO
    VisionObjectName = Vision
  End
  Behavior = FireSpreadUpdate ModuleTag_02
    OCLEmbers = OCL_A
    MaxSpreadDelay = 1000
  End
  Behavior = StickyBombUpdate ModuleTag_03
    GeometryBasedDamageWeapon = W_A
  End
  Behavior = MinefieldBehavior ModuleTag_04
    DetonatedBy = ALLIES
    DegenPercentPerSecondAfterCreatorDies = 10%
    CreationList = OCL_A
  End
  Behavior = NeutronMissileUpdate ModuleTag_05
    MaxTurnRate = 180
    IgnitionFX = FX_A
    DeliveryDecal
      Texture = Decal_A
    End
  End
  Behavior = WeaponBonusUpdate ModuleTag_06
    BonusConditionType = ENTHUSIASTIC
    BonusRange = 50
  End
  Behavior = FirestormDynamicGeometryInfoUpdate ModuleTag_07
    TransitionTime = 1000
    ParticleSystem16 = Flames
    DelayBetweenDamageFrames = 500
  End
  Behavior = NeutronBlastBehavior ModuleTag_08
    AffectAllies = No
  End
  Behavior = TensileFormationUpdate ModuleTag_09
    CrackSound = Crack
  End
  Behavior = WaveGuideUpdate ModuleTag_10
    WaterVelocity = 60
    BridgeParticleAngleFudge = 180
  End
  Behavior = MinefieldBehavior ModuleTag_11
  End
  Behavior = DynamicGeometryInfoUpdate ModuleTag_12
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let ocl = Some(name_key(&data, b"OCL_A"));
    let ModuleData::BattlePlanUpdate(plan) = module_data(&data, b"Center", 0) else {
        panic!()
    };
    assert_eq!(plan.special_power.as_deref(), Some(b"SP_A".as_slice()));
    assert_eq!(plan.bombardment_plan_animation_frames, 30);
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(plan.valid_member_kind_of, infantry);
    assert_eq!(plan.strategy_center_hold_the_line_max_health_change_type, 2);
    assert!(plan.strategy_center_search_and_destroy_detects_stealth);
    assert_eq!(plan.vision_object_name, b"Vision");
    let ModuleData::FireSpreadUpdate(spread) = module_data(&data, b"Center", 1) else {
        panic!()
    };
    assert_eq!((spread.ocl_embers, spread.max_spread_try_delay), (ocl, 30));
    let ModuleData::StickyBombUpdate(sticky) = module_data(&data, b"Center", 2) else {
        panic!()
    };
    assert_eq!(
        (sticky.geometry_based_damage_weapon, sticky.offset_z),
        (Some(name_key(&data, b"W_A")), 10.0)
    );
    let ModuleData::MinefieldBehavior(mines) = module_data(&data, b"Center", 3) else {
        panic!()
    };
    assert_eq!(
        (
            mines.detonated_by,
            mines.health_percent_to_drain_per_second,
            mines.ocl
        ),
        (0b100, 10.0 * 0.01, ocl)
    );
    let ModuleData::NeutronMissileUpdate(missile) = module_data(&data, b"Center", 4) else {
        panic!()
    };
    assert_eq!(
        missile.max_turn_rate,
        180.0 * (fields::SECONDS_PER_LOGICFRAME_REAL * fields::RADS_PER_DEGREE)
    );
    assert_eq!(missile.ignition_fx, Some(name_key(&data, b"FX_A")));
    assert_eq!(missile.delivery_decal.name, b"Decal_A");
    let ModuleData::WeaponBonusUpdate(bonus) = module_data(&data, b"Center", 5) else {
        panic!()
    };
    assert_eq!(
        (bonus.bonus_condition_type, bonus.bonus_range),
        (
            iron_dunes_data::weapon::WEAPON_BONUS_NAMES
                .iter()
                .position(|n| *n == "ENTHUSIASTIC")
                .unwrap() as i32,
            50.0
        )
    );
    let ModuleData::FirestormDynamicGeometryInfoUpdate(storm) = module_data(&data, b"Center", 6)
    else {
        panic!()
    };
    assert_eq!(storm.geometry.transition_time, 30);
    assert_eq!(storm.particle_system[15], b"Flames");
    assert_eq!(
        (
            storm.delay_between_damage_frames,
            storm.max_height_for_damage
        ),
        (15.0, 20.0)
    );
    let ModuleData::NeutronBlastBehavior(blast) = module_data(&data, b"Center", 7) else {
        panic!()
    };
    assert!(!blast.affect_allies && blast.is_affect_airborne);
    let ModuleData::TensileFormationUpdate(tensile) = module_data(&data, b"Center", 8) else {
        panic!()
    };
    assert_eq!(tensile.crack_sound, b"Crack");
    let ModuleData::WaveGuideUpdate(wave) = module_data(&data, b"Center", 9) else {
        panic!()
    };
    assert_eq!(
        (wave.water_velocity, wave.bridge_particle_angle_fudge),
        (2.0, 180.0 * fields::RADS_PER_DEGREE)
    );
    let ModuleData::MinefieldBehavior(mines) = module_data(&data, b"Center", 10) else {
        panic!()
    };
    assert_eq!(
        (
            mines.detonated_by,
            mines.creator_death_check_rate,
            mines.num_virtual_mines
        ),
        (0b011, 30, 1)
    );
    assert!(mines.stops_regen_after_creator_dies);
    let ModuleData::DynamicGeometryInfoUpdate(geometry) = module_data(&data, b"Center", 11) else {
        panic!()
    };
    assert_eq!(geometry.transition_time, 1);
}

#[test]
fn battle_plan_mine_missile_and_geometry_module_errors_follow_the_original() {
    let mut data = GameData::default();
    for (i, (body, kind)) in [
        (
            "Behavior = MinefieldBehavior M\n    DetonatedBy = FRIENDS\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = WeaponBonusUpdate M\n    BonusConditionType = HAPPY\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = BattlePlanUpdate M\n    StrategyCenterHoldTheLineMaxHealthChangeType = DOUBLE\n  End",
            IniErrorKind::InvalidData,
        ),
        (
            "Behavior = FirestormDynamicGeometryInfoUpdate M\n    ParticleSystem17 = Flames\n  End",
            IniErrorKind::UnknownToken,
        ),
        (
            "Behavior = FirestormDynamicGeometryInfoUpdate M\n    ParticleSystem0 = Flames\n  End",
            IniErrorKind::UnknownToken,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("Object B{i}\n  {body}\nEnd\n");
        assert_eq!(load(&mut data, &text).map_err(|e| e.0), Err(kind), "{body}");
    }
}

#[test]
fn every_registered_module_parses_its_data() {
    for module in MODULES {
        assert!(data_parser(module.data).is_some(), "{}", module.name);
    }
}

#[test]
fn flight_deck_spy_and_beacon_modules_follow_the_original() {
    let mut data = GameData::default();
    let text = format!(
        "{DEATH_REFS}\
Object Carrier
  Behavior = FlightDeckBehavior ModuleTag_01
    NumRunways = 2
    Runway1Spaces = Space01 Space02
    Runway1Spaces = Space03
    Runway1Takeoff = Start01 End01
    Runway2Landing = Start02
    Runway2CatapultSystem = Steam
    PayloadTemplate = Jet
    CatapultFireDelay = 1000
    AutoAcquireEnemiesWhenIdle = Yes
  End
  Behavior = BunkerBusterBehavior ModuleTag_02
    UpgradeRequired = Upgrade_A
    ShockwaveWeaponTemplate = W_A
  End
  Behavior = CheckpointUpdate ModuleTag_03
  End
  Behavior = EnemyNearUpdate ModuleTag_04
    ScanDelayTime = 100
  End
  Behavior = GrantStealthBehavior ModuleTag_05
    FinalRadius = 300
    KindOf = INFANTRY
  End
  Behavior = LeafletDropBehavior ModuleTag_06
    LeafletFXParticleSystem = Leaflets
  End
  Behavior = SmartBombTargetHomingUpdate ModuleTag_07
  End
  Behavior = SupplyWarehouseCripplingBehavior ModuleTag_08
    SelfHealSupression = 1000
    SelfHealAmount = 5
  End
  Behavior = ProneUpdate ModuleTag_09
    DamageToFramesRatio = 2
  End
  ClientUpdate = BeaconClientUpdate ModuleTag_10
    RadarPulseDuration = 1000
  End
End
"
    );
    assert_eq!(load(&mut data, &text), Ok(()));
    let deck = module_data(&data, b"Carrier", 0);
    // A flight deck's data is AI update data.
    assert!(deck.is_ai_module_data());
    let ModuleData::FlightDeckBehavior(deck) = deck else {
        panic!()
    };
    assert_eq!(deck.num_cols, 2);
    // Spaces lines replace the names; strips set the bones given.
    assert_eq!(deck.runway_info[0].spaces_bone_names, [b"Space03".to_vec()]);
    assert_eq!(
        deck.runway_info[0].takeoff_bone_names,
        [b"Start01".to_vec(), b"End01".to_vec()]
    );
    assert_eq!(
        deck.runway_info[1].landing_bone_names,
        [b"Start02".to_vec(), Vec::new()]
    );
    assert_eq!(deck.runway_info[1].catapult_particle_system, b"Steam");
    assert_eq!(
        (
            deck.thing_template_name.as_slice(),
            deck.catapult_fire_frames
        ),
        (b"Jet".as_slice(), 30)
    );
    let ModuleData::BunkerBusterBehavior(buster) = module_data(&data, b"Carrier", 1) else {
        panic!()
    };
    assert_eq!(buster.upgrade_required, b"Upgrade_A");
    assert_eq!(buster.shockwave_weapon, Some(name_key(&data, b"W_A")));
    assert_eq!(
        (
            buster.crash_through_bunker_fx_frequency,
            buster.seismic_effect_radius
        ),
        (4, 140.0)
    );
    let ModuleData::CheckpointUpdate(checkpoint) = module_data(&data, b"Carrier", 2) else {
        panic!()
    };
    assert_eq!(checkpoint.enemy_scan_delay_time, 30);
    let ModuleData::EnemyNearUpdate(near) = module_data(&data, b"Carrier", 3) else {
        panic!()
    };
    assert_eq!(near.enemy_scan_delay_time, 3);
    let ModuleData::GrantStealthBehavior(stealth) = module_data(&data, b"Carrier", 4) else {
        panic!()
    };
    let infantry = 1 << KIND_OF_NAMES.iter().position(|n| *n == "INFANTRY").unwrap();
    assert_eq!(
        (
            stealth.final_radius,
            stealth.radius_grow_rate,
            stealth.kind_of
        ),
        (300.0, 10.0, infantry)
    );
    let ModuleData::LeafletDropBehavior(leaflets) = module_data(&data, b"Carrier", 5) else {
        panic!()
    };
    assert_eq!(
        (
            leaflets.leaflet_fx_particle_system.as_slice(),
            leaflets.delay_frames,
            leaflets.radius
        ),
        (b"Leaflets".as_slice(), 1, 60.0)
    );
    let ModuleData::SmartBombTargetHomingUpdate(bomb) = module_data(&data, b"Carrier", 6) else {
        panic!()
    };
    assert_eq!(bomb.course_correction_scalar, 0.99);
    let ModuleData::SupplyWarehouseCripplingBehavior(crippling) = module_data(&data, b"Carrier", 7)
    else {
        panic!()
    };
    assert_eq!(
        (crippling.self_heal_supression, crippling.self_heal_amount),
        (30, 5.0)
    );
    let ModuleData::ProneUpdate(prone) = module_data(&data, b"Carrier", 8) else {
        panic!()
    };
    assert_eq!(prone.damage_to_frames_ratio, 2.0);
    let template = data.things.find(b"Carrier").unwrap();
    let beacon = &data.things.module_data[template.client_update_modules[0].data].data;
    let ModuleData::BeaconClientUpdate(beacon) = beacon else {
        panic!()
    };
    assert_eq!(
        (
            beacon.frames_between_radar_pulses,
            beacon.radar_pulse_duration
        ),
        (30, 30)
    );
}
