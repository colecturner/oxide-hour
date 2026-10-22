// Based on EA's FlammableUpdate.cpp and .h, LifetimeUpdate.h,
// ProductionUpdate.cpp and .h, DisabledTypes.cpp and .h,
// StealthDetectorUpdate.cpp and .h, CommandButtonHuntUpdate.cpp and .h,
// ToppleUpdate.cpp and .h, DefaultProductionExitUpdate.h,
// FireWeaponUpdate.cpp and .h, AutoFindHealingUpdate.cpp and .h,
// SpecialAbilityUpdate.h, HeightDieUpdate.cpp and .h, LaserUpdate.cpp and
// .h, SlavedUpdate.h, PointDefenseLaserUpdate.cpp and .h,
// MobMemberSlavedUpdate.h, SupplyCenterProductionExitUpdate.h,
// SpawnPointProductionExitUpdate.h, QueueProductionExitUpdate.h,
// DeletionUpdate.h, HordeUpdate.cpp and .h, AnimationSteeringUpdate.cpp and
// .h, AutoDepositUpdate.cpp and .h, StructureCollapseUpdate.cpp and .h,
// RadarUpdate.cpp and .h, CleanupHazardUpdate.cpp and .h, DemoTrapUpdate.cpp
// and .h, DynamicShroudClearingRangeUpdate.cpp and .h, WeaponSet.h (the
// weapon slot names), FireOCLAfterWeaponCooldownUpdate.cpp and .h,
// HijackerUpdate.h, StructureToppleUpdate.cpp and .h,
// TechBuildingBehavior.cpp and .h, AssistedTargetingUpdate.cpp and .h,
// EMPUpdate.h, FloatUpdate.cpp and .h, OCLUpdate.cpp and .h,
// PowerPlantUpdate.cpp and .h, FireWeaponWhenDamagedBehavior.cpp and .h,
// OverchargeBehavior.cpp and .h, RebuildHoleBehavior.cpp and .h,
// SpyVisionUpdate.h, PilotFindVehicleUpdate.cpp and .h, FireSpreadUpdate.cpp
// and .h, StickyBombUpdate.h, WeaponBonusUpdate.cpp and .h, Weapon.h (the
// weapon bonus condition names), DynamicGeometryInfoUpdate.cpp and .h,
// FirestormDynamicGeometryInfoUpdate.cpp and .h, TensileFormationUpdate.cpp
// and .h, WaveGuideUpdate.cpp and .h, CheckpointUpdate.h, EnemyNearUpdate.h,
// GrantStealthBehavior.h, EMPUpdate.h (LeafletDropBehavior),
// SmartBombTargetHomingUpdate.h, SupplyWarehouseCripplingBehavior.cpp and
// .h, ProneUpdate.cpp and .h and BeaconClientUpdate.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update module data: burning, limited lifetimes, production and its
//! exits, stealth detection, hunting, toppling, firing, finding healing,
//! special abilities, dying at a height, lasers, point defense, slaves,
//! deletion, hordes, steering, auto deposits, collapsing, radar, hazard
//! cleanup, demo traps, changing shroud clearing ranges, hijackers,
//! toppling structures, tech buildings, assisted targeting, EMPs,
//! floating, periodic object creation lists, power plants, firing when
//! damaged, overcharging, rebuilding, spy vision, pilots, spreading fire,
//! sticky bombs, weapon bonuses, changing geometry, firestorms, tensile
//! formations, wave guides, checkpoints, nearby enemies, granting stealth,
//! leaflet drops, smart bombs, crippled warehouses, going prone and
//! beacons.
use super::{
    die_mux_field, kind_of, particle_system, upgrade_mux_field, DieMuxData, ModuleRefs,
    UpgradeMuxData, ALL_KIND_OF,
};
use crate::color::{parse_rgb_color, RgbColor};
use crate::fields::{
    parse_angle_real, parse_ascii_string_vector_append, parse_audio_event_rts, parse_bit_flags,
    parse_bit_string32, parse_coord3d, parse_damage_type_flags, parse_duration_real,
    parse_duration_unsigned_int, parse_velocity_real, scan_or_invalid, Coord3D, ALL_DAMAGE_TYPES,
    PI,
};
use crate::ocl::WEAPON_SLOT_NAMES;
use crate::radius_decal::{self, RadiusDecalTemplate};
use crate::weapon::{WEAPON_AFFECTS_MASK_NAMES, WEAPON_BONUS_NAMES};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{scan_int, Ini, IniErrorKind, IniResult, SEPS, SEPS_COLON};

/// `DisabledMaskType::s_bitNameList`, in `DisabledType` order.
pub const DISABLED_NAMES: [&str; 13] = [
    "DEFAULT",
    "DISABLED_HACKED",
    "DISABLED_EMP",
    "DISABLED_HELD",
    "DISABLED_PARALYZED",
    "DISABLED_UNMANNED",
    "DISABLED_UNDERPOWERED",
    "DISABLED_FREEFALL",
    "DISABLED_AWESTRUCK",
    "DISABLED_BRAINWASHED",
    "DISABLED_SUBDUED",
    "DISABLED_SCRIPT_DISABLED",
    "DISABLED_SCRIPT_UNDERPOWERED",
];

/// `DISABLED_HELD`.
pub const DISABLED_HELD: usize = 3;

/// `FlammableUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct FlammableUpdateModuleData {
    /// Frames; 0 never burns the object.
    pub burned_delay: u32,
    pub aflame_duration: u32,
    /// Frames; 0 never damages while aflame.
    pub aflame_damage_delay: u32,
    pub aflame_damage_amount: i32,
    /// An audio event name, kept as written.
    pub burning_sound_name: Vec<u8>,
    pub flame_damage_limit: f32,
    pub flame_damage_expiration_delay: u32,
}

impl Default for FlammableUpdateModuleData {
    fn default() -> Self {
        Self {
            burned_delay: 0,
            aflame_duration: 0,
            aflame_damage_delay: 0,
            aflame_damage_amount: 0,
            burning_sound_name: Vec::new(),
            flame_damage_limit: 20.0,
            // `LOGICFRAMES_PER_SECOND * 2`.
            flame_damage_expiration_delay: 60,
        }
    }
}

/// `FlammableUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn flammable_field(
    ini: &mut Ini<'_>,
    data: &mut FlammableUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"BurnedDelay" => data.burned_delay = parse_duration_unsigned_int(ini)?,
        b"AflameDuration" => data.aflame_duration = parse_duration_unsigned_int(ini)?,
        b"AflameDamageDelay" => data.aflame_damage_delay = parse_duration_unsigned_int(ini)?,
        b"AflameDamageAmount" => data.aflame_damage_amount = ini.parse_int()?,
        b"BurningSoundName" => data.burning_sound_name = ini.ascii_string(),
        b"FlameDamageLimit" => data.flame_damage_limit = ini.parse_real()?,
        b"FlameDamageExpiration" => {
            data.flame_damage_expiration_delay = parse_duration_unsigned_int(ini)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `LifetimeUpdateModuleData`, in frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LifetimeUpdateModuleData {
    pub min_frames: u32,
    pub max_frames: u32,
}

/// `LifetimeUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn lifetime_field(
    ini: &mut Ini<'_>,
    data: &mut LifetimeUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MinLifetime" => data.min_frames = parse_duration_unsigned_int(ini)?,
        b"MaxLifetime" => data.max_frames = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `QuantityModifier`. The template is looked up by name later, not while
/// parsing.
#[derive(Debug, Clone, PartialEq)]
pub struct QuantityModifier {
    pub template_name: Vec<u8>,
    pub quantity: i32,
}

/// `ProductionUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProductionUpdateModuleData {
    pub num_door_animations: i32,
    /// Frames.
    pub door_opening_time: u32,
    pub door_wait_open_time: u32,
    pub door_closing_time: u32,
    pub construction_complete_duration: u32,
    pub quantity_modifiers: Vec<QuantityModifier>,
    pub max_queue_entries: i32,
    /// Bits indexed by [`DISABLED_NAMES`]; `DISABLED_HELD` by default.
    pub disabled_types_to_process: u128,
}

impl Default for ProductionUpdateModuleData {
    fn default() -> Self {
        Self {
            num_door_animations: 0,
            door_opening_time: 0,
            door_wait_open_time: 0,
            door_closing_time: 0,
            construction_complete_duration: 0,
            quantity_modifiers: Vec::new(),
            max_queue_entries: 9,
            disabled_types_to_process: 1 << DISABLED_HELD,
        }
    }
}

/// `ProductionUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn production_field(
    ini: &mut Ini<'_>,
    data: &mut ProductionUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MaxQueueEntries" => data.max_queue_entries = ini.parse_int()?,
        b"NumDoorAnimations" => data.num_door_animations = ini.parse_int()?,
        b"DoorOpeningTime" => data.door_opening_time = parse_duration_unsigned_int(ini)?,
        b"DoorWaitOpenTime" => data.door_wait_open_time = parse_duration_unsigned_int(ini)?,
        b"DoorCloseTime" => data.door_closing_time = parse_duration_unsigned_int(ini)?,
        b"ConstructionCompleteDuration" => {
            data.construction_complete_duration = parse_duration_unsigned_int(ini)?
        }
        b"QuantityModifier" => data.quantity_modifiers.push(quantity_modifier(ini)?),
        b"DisabledTypesToProcess" => {
            parse_bit_flags(ini, &DISABLED_NAMES, &mut data.disabled_types_to_process)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `ProductionUpdateModuleData::parseAppendQuantityModifier`: a template
/// name and an optional count, 1 when left out.
fn quantity_modifier(ini: &mut Ini<'_>) -> IniResult<QuantityModifier> {
    let template_name = ini.owned_token()?;
    let quantity = match ini.token_or_none(SEPS) {
        Some(count) => {
            let count = count.to_vec();
            scan_or_invalid(ini, &count, scan_int)?
        }
        None => 1,
    };
    Ok(QuantityModifier {
        template_name,
        quantity,
    })
}

/// `StealthDetectorUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct StealthDetectorUpdateModuleData {
    /// Frames.
    pub update_rate: u32,
    pub detection_range: f32,
    pub initially_disabled: bool,
    /// Audio event names, kept as written.
    pub ping_sound: Vec<u8>,
    pub loud_ping_sound: Vec<u8>,
    /// Particle system names, kept as written.
    pub ir_beacon_particle_system: Vec<u8>,
    pub ir_particle_system: Vec<u8>,
    pub ir_bright_particle_system: Vec<u8>,
    pub ir_grid_particle_system: Vec<u8>,
    pub ir_particle_system_bone: Vec<u8>,
    /// Bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub extra_detect_kind_of: u128,
    pub extra_detect_kind_of_not: u128,
    pub can_detect_while_garrisoned: bool,
    /// `CanDetectWhileContained`.
    pub can_detect_while_transported: bool,
}

impl Default for StealthDetectorUpdateModuleData {
    fn default() -> Self {
        Self {
            update_rate: 1,
            detection_range: 0.0,
            initially_disabled: false,
            ping_sound: Vec::new(),
            loud_ping_sound: Vec::new(),
            ir_beacon_particle_system: Vec::new(),
            ir_particle_system: Vec::new(),
            ir_bright_particle_system: Vec::new(),
            ir_grid_particle_system: Vec::new(),
            ir_particle_system_bone: Vec::new(),
            extra_detect_kind_of: 0,
            extra_detect_kind_of_not: 0,
            can_detect_while_garrisoned: false,
            can_detect_while_transported: false,
        }
    }
}

/// `StealthDetectorUpdateModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn stealth_detector_field(
    ini: &mut Ini<'_>,
    data: &mut StealthDetectorUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DetectionRate" => data.update_rate = parse_duration_unsigned_int(ini)?,
        b"DetectionRange" => data.detection_range = ini.parse_real()?,
        b"InitiallyDisabled" => data.initially_disabled = ini.parse_bool()?,
        b"PingSound" => parse_audio_event_rts(ini, &mut data.ping_sound)?,
        b"LoudPingSound" => parse_audio_event_rts(ini, &mut data.loud_ping_sound)?,
        b"IRBeaconParticleSysName" => data.ir_beacon_particle_system = particle_system(ini)?,
        b"IRParticleSysName" => data.ir_particle_system = particle_system(ini)?,
        b"IRBrightParticleSysName" => data.ir_bright_particle_system = particle_system(ini)?,
        b"IRGridParticleSysName" => data.ir_grid_particle_system = particle_system(ini)?,
        b"IRParticleSysBone" => data.ir_particle_system_bone = ini.ascii_string(),
        b"ExtraRequiredKindOf" => kind_of(ini, &mut data.extra_detect_kind_of)?,
        b"ExtraForbiddenKindOf" => kind_of(ini, &mut data.extra_detect_kind_of_not)?,
        b"CanDetectWhileGarrisoned" => data.can_detect_while_garrisoned = ini.parse_bool()?,
        b"CanDetectWhileContained" => data.can_detect_while_transported = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `CommandButtonHuntUpdateModuleData`, which extends `ModuleData` rather
/// than `UpdateModuleData`; both tables are empty.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandButtonHuntUpdateModuleData {
    /// Frames.
    pub scan_frames: u32,
    pub scan_range: f32,
}

impl Default for CommandButtonHuntUpdateModuleData {
    fn default() -> Self {
        Self {
            // `LOGICFRAMES_PER_SECOND`.
            scan_frames: 30,
            scan_range: 9999.0,
        }
    }
}

/// `CommandButtonHuntUpdateModuleData`: `ModuleData`'s (empty) table, then
/// its own.
pub(crate) fn command_button_hunt_field(
    ini: &mut Ini<'_>,
    data: &mut CommandButtonHuntUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ScanRate" => data.scan_frames = parse_duration_unsigned_int(ini)?,
        b"ScanRange" => data.scan_range = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `ToppleUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToppleUpdateModuleData {
    /// FX list name keys; `None` when not found.
    pub topple_fx: Option<NameKey>,
    pub bounce_fx: Option<NameKey>,
    pub stump_name: Vec<u8>,
    pub initial_velocity_percent: f32,
    pub initial_accel_percent: f32,
    pub bounce_velocity_percent: f32,
    /// `KillWhenFinishedToppling`.
    pub kill_when_toppled: bool,
    /// `KillWhenStartToppling`.
    pub kill_when_start_toppled: bool,
    pub kill_stump_when_toppled: bool,
    pub topple_left_or_right_only: bool,
    pub reorient_toppled_rubble: bool,
}

impl Default for ToppleUpdateModuleData {
    fn default() -> Self {
        Self {
            topple_fx: None,
            bounce_fx: None,
            stump_name: Vec::new(),
            initial_velocity_percent: 0.2,
            initial_accel_percent: 0.01,
            bounce_velocity_percent: 0.3,
            kill_when_toppled: true,
            kill_when_start_toppled: false,
            kill_stump_when_toppled: false,
            topple_left_or_right_only: false,
            reorient_toppled_rubble: false,
        }
    }
}

/// `ToppleUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn topple_field(
    ini: &mut Ini<'_>,
    data: &mut ToppleUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ToppleFX" => data.topple_fx = refs.fx_list(ini)?,
        b"BounceFX" => data.bounce_fx = refs.fx_list(ini)?,
        b"StumpName" => data.stump_name = ini.ascii_string(),
        b"KillWhenStartToppling" => data.kill_when_start_toppled = ini.parse_bool()?,
        b"KillWhenFinishedToppling" => data.kill_when_toppled = ini.parse_bool()?,
        b"KillStumpWhenToppled" => data.kill_stump_when_toppled = ini.parse_bool()?,
        b"ToppleLeftOrRightOnly" => data.topple_left_or_right_only = ini.parse_bool()?,
        b"ReorientToppledRubble" => data.reorient_toppled_rubble = ini.parse_bool()?,
        b"InitialVelocityPercent" => data.initial_velocity_percent = ini.parse_percent_to_real()?,
        b"InitialAccelPercent" => data.initial_accel_percent = ini.parse_percent_to_real()?,
        b"BounceVelocityPercent" => data.bounce_velocity_percent = ini.parse_percent_to_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `DefaultProductionExitUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DefaultProductionExitUpdateModuleData {
    pub unit_create_point: Coord3D,
    pub natural_rally_point: Coord3D,
    pub use_spawn_rally_point: bool,
}

/// `DefaultProductionExitUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn default_production_exit_field(
    ini: &mut Ini<'_>,
    data: &mut DefaultProductionExitUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"UnitCreatePoint" => data.unit_create_point = parse_coord3d(ini)?,
        b"NaturalRallyPoint" => data.natural_rally_point = parse_coord3d(ini)?,
        b"UseSpawnRallyPoint" => data.use_spawn_rally_point = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `FireWeaponUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireWeaponUpdateModuleData {
    /// A weapon name key; `None` when not found.
    pub weapon: Option<NameKey>,
    /// Frames.
    pub initial_delay_frames: u32,
    pub exclusive_weapon_delay: u32,
}

/// `FireWeaponUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn fire_weapon_update_field(
    ini: &mut Ini<'_>,
    data: &mut FireWeaponUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Weapon" => data.weapon = refs.weapon(ini)?,
        b"InitialDelay" => data.initial_delay_frames = parse_duration_unsigned_int(ini)?,
        b"ExclusiveWeaponDelay" => data.exclusive_weapon_delay = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `AutoFindHealingUpdateModuleData`, which extends `ModuleData` rather
/// than `UpdateModuleData`; both tables are empty.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoFindHealingUpdateModuleData {
    /// Frames.
    pub scan_frames: u32,
    pub scan_range: f32,
    /// Health fractions.
    pub never_heal: f32,
    pub always_heal: f32,
}

impl Default for AutoFindHealingUpdateModuleData {
    fn default() -> Self {
        Self {
            scan_frames: 0,
            scan_range: 0.0,
            never_heal: 0.95,
            always_heal: 0.25,
        }
    }
}

/// `AutoFindHealingUpdateModuleData`: `ModuleData`'s (empty) table, then its
/// own.
pub(crate) fn auto_find_healing_field(
    ini: &mut Ini<'_>,
    data: &mut AutoFindHealingUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ScanRate" => data.scan_frames = parse_duration_unsigned_int(ini)?,
        b"ScanRange" => data.scan_range = ini.parse_real()?,
        b"NeverHeal" => data.never_heal = ini.parse_real()?,
        b"AlwaysHeal" => data.always_heal = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SPECIAL_ABILITY_HUGE_DISTANCE`.
pub const SPECIAL_ABILITY_HUGE_DISTANCE: f32 = 10_000_000.0;

/// `SpecialAbilityUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialAbilityUpdateModuleData {
    pub special_object_name: Vec<u8>,
    pub special_object_attach_to_bone_name: Vec<u8>,
    /// Looked up by exact name; a name not found is nothing.
    pub special_power: Option<Vec<u8>>,
    pub start_ability_range: f32,
    pub ability_abort_range: f32,
    pub pack_unpack_variation_factor: f32,
    pub flee_range_after_completion: f32,
    pub effect_value: i32,
    pub award_xp_for_triggering: i32,
    pub skill_points_for_triggering: i32,
    /// Frames.
    pub preparation_frames: u32,
    pub persistent_prep_frames: u32,
    pub effect_duration: u32,
    pub max_special_objects: u32,
    pub pack_time: u32,
    pub unpack_time: u32,
    pub pre_trigger_unstealth_frames: u32,
    pub skip_packing_with_no_target: bool,
    pub special_objects_persistent: bool,
    pub unique_special_object_targets: bool,
    pub special_objects_persist_when_owner_dies: bool,
    /// `FlipOwnerAfterPacking`.
    pub flip_object_after_packing: bool,
    /// `FlipOwnerAfterUnpacking`.
    pub flip_object_after_unpacking: bool,
    pub always_validate_special_objects: bool,
    pub do_capture_fx: bool,
    pub lose_stealth_on_trigger: bool,
    pub approach_requires_los: bool,
    pub need_to_face_target: bool,
    pub persistence_requires_recharge: bool,
    /// A particle system name, kept as written.
    pub disable_fx_particle_system: Vec<u8>,
    /// Audio event names, kept as written.
    pub pack_sound: Vec<u8>,
    pub unpack_sound: Vec<u8>,
    pub prep_sound_loop: Vec<u8>,
    pub trigger_sound: Vec<u8>,
}

impl Default for SpecialAbilityUpdateModuleData {
    fn default() -> Self {
        Self {
            special_object_name: Vec::new(),
            special_object_attach_to_bone_name: Vec::new(),
            special_power: None,
            start_ability_range: SPECIAL_ABILITY_HUGE_DISTANCE,
            ability_abort_range: SPECIAL_ABILITY_HUGE_DISTANCE,
            pack_unpack_variation_factor: 0.0,
            flee_range_after_completion: 0.0,
            effect_value: 1,
            award_xp_for_triggering: 0,
            skill_points_for_triggering: -1,
            preparation_frames: 0,
            persistent_prep_frames: 0,
            effect_duration: 0,
            max_special_objects: 1,
            pack_time: 0,
            unpack_time: 0,
            pre_trigger_unstealth_frames: 0,
            skip_packing_with_no_target: false,
            special_objects_persistent: false,
            unique_special_object_targets: false,
            special_objects_persist_when_owner_dies: false,
            flip_object_after_packing: false,
            flip_object_after_unpacking: false,
            always_validate_special_objects: false,
            do_capture_fx: false,
            lose_stealth_on_trigger: false,
            approach_requires_los: true,
            need_to_face_target: true,
            persistence_requires_recharge: false,
            disable_fx_particle_system: Vec::new(),
            pack_sound: Vec::new(),
            unpack_sound: Vec::new(),
            prep_sound_loop: Vec::new(),
            trigger_sound: Vec::new(),
        }
    }
}

/// `SpecialAbilityUpdateModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own (which names `ApproachRequiresLOS` twice).
pub(crate) fn special_ability_update_field(
    ini: &mut Ini<'_>,
    data: &mut SpecialAbilityUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SpecialPowerTemplate" => data.special_power = refs.special_power(ini)?,
        b"StartAbilityRange" => data.start_ability_range = ini.parse_real()?,
        b"AbilityAbortRange" => data.ability_abort_range = ini.parse_real()?,
        b"PreparationTime" => data.preparation_frames = parse_duration_unsigned_int(ini)?,
        b"PersistentPrepTime" => data.persistent_prep_frames = parse_duration_unsigned_int(ini)?,
        b"PackTime" => data.pack_time = parse_duration_unsigned_int(ini)?,
        b"UnpackTime" => data.unpack_time = parse_duration_unsigned_int(ini)?,
        b"PreTriggerUnstealthTime" => {
            data.pre_trigger_unstealth_frames = parse_duration_unsigned_int(ini)?
        }
        b"SkipPackingWithNoTarget" => data.skip_packing_with_no_target = ini.parse_bool()?,
        b"PackUnpackVariationFactor" => data.pack_unpack_variation_factor = ini.parse_real()?,
        b"SpecialObject" => data.special_object_name = ini.ascii_string(),
        b"SpecialObjectAttachToBone" => {
            data.special_object_attach_to_bone_name = ini.ascii_string()
        }
        b"MaxSpecialObjects" => data.max_special_objects = ini.parse_unsigned_int()?,
        b"SpecialObjectsPersistent" => data.special_objects_persistent = ini.parse_bool()?,
        b"EffectDuration" => data.effect_duration = parse_duration_unsigned_int(ini)?,
        b"EffectValue" => data.effect_value = ini.parse_int()?,
        b"UniqueSpecialObjectTargets" => data.unique_special_object_targets = ini.parse_bool()?,
        b"SpecialObjectsPersistWhenOwnerDies" => {
            data.special_objects_persist_when_owner_dies = ini.parse_bool()?
        }
        b"AlwaysValidateSpecialObjects" => {
            data.always_validate_special_objects = ini.parse_bool()?
        }
        b"FlipOwnerAfterPacking" => data.flip_object_after_packing = ini.parse_bool()?,
        b"FlipOwnerAfterUnpacking" => data.flip_object_after_unpacking = ini.parse_bool()?,
        b"FleeRangeAfterCompletion" => data.flee_range_after_completion = ini.parse_real()?,
        b"DisableFXParticleSystem" => data.disable_fx_particle_system = particle_system(ini)?,
        b"DoCaptureFX" => data.do_capture_fx = ini.parse_bool()?,
        b"PackSound" => parse_audio_event_rts(ini, &mut data.pack_sound)?,
        b"UnpackSound" => parse_audio_event_rts(ini, &mut data.unpack_sound)?,
        b"PrepSoundLoop" => parse_audio_event_rts(ini, &mut data.prep_sound_loop)?,
        b"TriggerSound" => parse_audio_event_rts(ini, &mut data.trigger_sound)?,
        b"LoseStealthOnTrigger" => data.lose_stealth_on_trigger = ini.parse_bool()?,
        b"AwardXPForTriggering" => data.award_xp_for_triggering = ini.parse_int()?,
        b"SkillPointsForTriggering" => data.skill_points_for_triggering = ini.parse_int()?,
        b"ApproachRequiresLOS" => data.approach_requires_los = ini.parse_bool()?,
        b"NeedToFaceTarget" => data.need_to_face_target = ini.parse_bool()?,
        b"PersistenceRequiresRecharge" => data.persistence_requires_recharge = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `HeightDieUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct HeightDieUpdateModuleData {
    pub target_height_above_terrain: f32,
    pub target_height_includes_structures: bool,
    pub only_when_moving_down: bool,
    /// Below 0 never.
    pub destroy_attached_particles_at_height: f32,
    pub snap_to_ground_on_death: bool,
    /// Frames.
    pub initial_delay: u32,
}

impl Default for HeightDieUpdateModuleData {
    fn default() -> Self {
        Self {
            target_height_above_terrain: 0.0,
            target_height_includes_structures: false,
            only_when_moving_down: false,
            destroy_attached_particles_at_height: -1.0,
            snap_to_ground_on_death: false,
            initial_delay: 0,
        }
    }
}

/// `HeightDieUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn height_die_field(
    ini: &mut Ini<'_>,
    data: &mut HeightDieUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"TargetHeight" => data.target_height_above_terrain = ini.parse_real()?,
        b"TargetHeightIncludesStructures" => {
            data.target_height_includes_structures = ini.parse_bool()?
        }
        b"OnlyWhenMovingDown" => data.only_when_moving_down = ini.parse_bool()?,
        b"DestroyAttachedParticlesAtHeight" => {
            data.destroy_attached_particles_at_height = ini.parse_real()?
        }
        b"SnapToGroundOnDeath" => data.snap_to_ground_on_death = ini.parse_bool()?,
        b"InitialDelay" => data.initial_delay = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `LaserUpdateModuleData`, a client update's data whose table starts from
/// `ModuleData`'s (empty) one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LaserUpdateModuleData {
    /// Particle system names, read as plain strings.
    pub particle_system_name: Vec<u8>,
    pub target_particle_system_name: Vec<u8>,
    /// 0 keeps the laser's length when its target goes away.
    pub punch_through_scalar: f32,
}

/// `LaserUpdateModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn laser_update_field(
    ini: &mut Ini<'_>,
    data: &mut LaserUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MuzzleParticleSystem" => data.particle_system_name = ini.ascii_string(),
        b"TargetParticleSystem" => data.target_particle_system_name = ini.ascii_string(),
        b"PunchThroughScalar" => data.punch_through_scalar = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SlavedUpdateModuleData`. `RepairRange`, which the constructor leaves
/// unset, starts at zero: module data comes from the original's zeroing
/// `operator new`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SlavedUpdateModuleData {
    pub guard_max_range: i32,
    pub guard_wander_range: i32,
    pub attack_range: i32,
    pub attack_wander_range: i32,
    pub scout_range: i32,
    pub scout_wander_range: i32,
    pub dist_to_target_to_grant_range_bonus: i32,
    pub repair_range: i32,
    pub repair_min_altitude: f32,
    pub repair_max_altitude: f32,
    pub repair_rate_per_second: f32,
    /// `RepairWhenBelowHealth%`.
    pub repair_when_health_below_percentage: i32,
    /// Frames, read as unsigned durations into the original's `Int`s.
    pub min_ready_frames: u32,
    pub max_ready_frames: u32,
    pub min_weld_frames: u32,
    pub max_weld_frames: u32,
    /// A particle system name, read as a plain string.
    pub welding_sys_name: Vec<u8>,
    pub welding_fx_bone: Vec<u8>,
    pub stay_on_same_layer_as_master: bool,
}

/// `SlavedUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn slaved_field(
    ini: &mut Ini<'_>,
    data: &mut SlavedUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"GuardMaxRange" => data.guard_max_range = ini.parse_int()?,
        b"GuardWanderRange" => data.guard_wander_range = ini.parse_int()?,
        b"AttackRange" => data.attack_range = ini.parse_int()?,
        b"AttackWanderRange" => data.attack_wander_range = ini.parse_int()?,
        b"ScoutRange" => data.scout_range = ini.parse_int()?,
        b"ScoutWanderRange" => data.scout_wander_range = ini.parse_int()?,
        b"RepairRange" => data.repair_range = ini.parse_int()?,
        b"RepairMinAltitude" => data.repair_min_altitude = ini.parse_real()?,
        b"RepairMaxAltitude" => data.repair_max_altitude = ini.parse_real()?,
        b"DistToTargetToGrantRangeBonus" => {
            data.dist_to_target_to_grant_range_bonus = ini.parse_int()?
        }
        b"RepairRatePerSecond" => data.repair_rate_per_second = ini.parse_real()?,
        b"RepairWhenBelowHealth%" => data.repair_when_health_below_percentage = ini.parse_int()?,
        b"RepairMinReadyTime" => data.min_ready_frames = parse_duration_unsigned_int(ini)?,
        b"RepairMaxReadyTime" => data.max_ready_frames = parse_duration_unsigned_int(ini)?,
        b"RepairMinWeldTime" => data.min_weld_frames = parse_duration_unsigned_int(ini)?,
        b"RepairMaxWeldTime" => data.max_weld_frames = parse_duration_unsigned_int(ini)?,
        b"RepairWeldingSys" => data.welding_sys_name = ini.ascii_string(),
        b"RepairWeldingFXBone" => data.welding_fx_bone = ini.ascii_string(),
        b"StayOnSameLayerAsMaster" => data.stay_on_same_layer_as_master = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `PointDefenseLaserUpdateModuleData`, which extends `ModuleData` rather
/// than `UpdateModuleData`; both tables are empty.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PointDefenseLaserUpdateModuleData {
    /// A weapon name key; `None` when not found.
    pub weapon: Option<NameKey>,
    /// Bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub primary_target_kind_of: u128,
    pub secondary_target_kind_of: u128,
    /// Frames.
    pub scan_frames: u32,
    pub scan_range: f32,
    /// `PredictTargetVelocityFactor`.
    pub velocity_factor: f32,
}

/// `PointDefenseLaserUpdateModuleData`: `ModuleData`'s (empty) table, then
/// its own.
pub(crate) fn point_defense_laser_field(
    ini: &mut Ini<'_>,
    data: &mut PointDefenseLaserUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"WeaponTemplate" => data.weapon = refs.weapon(ini)?,
        b"PrimaryTargetTypes" => kind_of(ini, &mut data.primary_target_kind_of)?,
        b"SecondaryTargetTypes" => kind_of(ini, &mut data.secondary_target_kind_of)?,
        b"ScanRate" => data.scan_frames = parse_duration_unsigned_int(ini)?,
        b"ScanRange" => data.scan_range = ini.parse_real()?,
        b"PredictTargetVelocityFactor" => data.velocity_factor = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `MobMemberSlavedUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct MobMemberSlavedUpdateModuleData {
    pub must_catch_up_radius: i32,
    pub no_need_to_catch_up_radius: i32,
    /// `Squirrelliness`.
    pub squirrelliness_ratio: f32,
    /// Frames, read as a plain unsigned integer.
    pub catch_up_crisis_bail_time: u32,
}

impl Default for MobMemberSlavedUpdateModuleData {
    fn default() -> Self {
        Self {
            // `CATCH_UP_RADIUS_MAX` and `CATCH_UP_RADIUS_MIN`.
            must_catch_up_radius: 50,
            no_need_to_catch_up_radius: 25,
            squirrelliness_ratio: 0.0,
            catch_up_crisis_bail_time: 999_999,
        }
    }
}

/// `MobMemberSlavedUpdateModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn mob_member_slaved_field(
    ini: &mut Ini<'_>,
    data: &mut MobMemberSlavedUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MustCatchUpRadius" => data.must_catch_up_radius = ini.parse_int()?,
        b"CatchUpCrisisBailTime" => data.catch_up_crisis_bail_time = ini.parse_unsigned_int()?,
        b"NoNeedToCatchUpRadius" => data.no_need_to_catch_up_radius = ini.parse_int()?,
        b"Squirrelliness" => data.squirrelliness_ratio = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SupplyCenterProductionExitUpdateModuleData`.
/// `GrantTemporaryStealth`, which the constructor leaves unset, starts at
/// zero: module data comes from the original's zeroing `operator new`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SupplyCenterProductionExitUpdateModuleData {
    pub unit_create_point: Coord3D,
    pub natural_rally_point: Coord3D,
    /// Frames.
    pub grant_temporary_stealth_frames: u32,
}

/// `SupplyCenterProductionExitUpdateModuleData`: `UpdateModuleData`'s
/// (empty) table, then its own.
pub(crate) fn supply_center_production_exit_field(
    ini: &mut Ini<'_>,
    data: &mut SupplyCenterProductionExitUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"UnitCreatePoint" => data.unit_create_point = parse_coord3d(ini)?,
        b"NaturalRallyPoint" => data.natural_rally_point = parse_coord3d(ini)?,
        b"GrantTemporaryStealth" => {
            data.grant_temporary_stealth_frames = parse_duration_unsigned_int(ini)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SpawnPointProductionExitUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpawnPointProductionExitUpdateModuleData {
    pub spawn_point_bone_name: Vec<u8>,
}

/// `SpawnPointProductionExitUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn spawn_point_production_exit_field(
    ini: &mut Ini<'_>,
    data: &mut SpawnPointProductionExitUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SpawnPointBoneName" => data.spawn_point_bone_name = ini.ascii_string(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `QueueProductionExitUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueProductionExitUpdateModuleData {
    pub unit_create_point: Coord3D,
    pub natural_rally_point: Coord3D,
    /// Frames.
    pub exit_delay: u32,
    pub allow_airborne_creation: bool,
    pub initial_burst: u32,
}

/// `QueueProductionExitUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn queue_production_exit_field(
    ini: &mut Ini<'_>,
    data: &mut QueueProductionExitUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"UnitCreatePoint" => data.unit_create_point = parse_coord3d(ini)?,
        b"NaturalRallyPoint" => data.natural_rally_point = parse_coord3d(ini)?,
        b"ExitDelay" => data.exit_delay = parse_duration_unsigned_int(ini)?,
        b"AllowAirborneCreation" => data.allow_airborne_creation = ini.parse_bool()?,
        b"InitialBurst" => data.initial_burst = ini.parse_unsigned_int()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `DeletionUpdateModuleData`, in frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeletionUpdateModuleData {
    /// `MinLifetime`.
    pub min_frames: u32,
    /// `MaxLifetime`.
    pub max_frames: u32,
}

/// `DeletionUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn deletion_field(
    ini: &mut Ini<'_>,
    data: &mut DeletionUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MinLifetime" => data.min_frames = parse_duration_unsigned_int(ini)?,
        b"MaxLifetime" => data.max_frames = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `TheHordeActionTypeNames`, in `HordeActionType` order.
pub const HORDE_ACTION_NAMES: [&str; 1] = ["HORDE"];

/// `HordeUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct HordeUpdateModuleData {
    /// Frames; `DEFAULT_UPDATE_RATE`, a second, by default.
    pub update_rate: u32,
    /// Bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub kind_of: u128,
    /// `Count`.
    pub min_count: i32,
    /// `Radius`.
    pub min_dist: f32,
    pub rub_off_radius: f32,
    pub allies_only: bool,
    pub exact_match: bool,
    /// An index into [`HORDE_ACTION_NAMES`].
    pub action: usize,
    pub allowed_nationalism: bool,
    /// `FlagSubObjectNames`: each line replaces the names.
    pub flag_sub_obj_names: Vec<Vec<u8>>,
}

impl Default for HordeUpdateModuleData {
    fn default() -> Self {
        Self {
            update_rate: 30,
            kind_of: 0,
            min_count: 0,
            min_dist: 0.0,
            rub_off_radius: 20.0,
            allies_only: true,
            exact_match: false,
            action: 0,
            allowed_nationalism: true,
            flag_sub_obj_names: Vec::new(),
        }
    }
}

/// `HordeUpdateModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn horde_field(
    ini: &mut Ini<'_>,
    data: &mut HordeUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"UpdateRate" => data.update_rate = parse_duration_unsigned_int(ini)?,
        b"KindOf" => kind_of(ini, &mut data.kind_of)?,
        b"Count" => data.min_count = ini.parse_int()?,
        b"Radius" => data.min_dist = ini.parse_real()?,
        b"RubOffRadius" => data.rub_off_radius = ini.parse_real()?,
        b"AlliesOnly" => data.allies_only = ini.parse_bool()?,
        b"ExactMatch" => data.exact_match = ini.parse_bool()?,
        b"Action" => data.action = ini.parse_index_list(&HORDE_ACTION_NAMES)?,
        b"FlagSubObjectNames" => {
            // `INI::parseAsciiStringVector` clears the list first.
            data.flag_sub_obj_names.clear();
            parse_ascii_string_vector_append(ini, &mut data.flag_sub_obj_names)
        }
        b"AllowedNationalism" => data.allowed_nationalism = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `AnimationSteeringUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnimationSteeringUpdateModuleData {
    /// Frames.
    pub transition_frames: u32,
}

/// `AnimationSteeringUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn animation_steering_field(
    ini: &mut Ini<'_>,
    data: &mut AnimationSteeringUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MinTransitionTime" => data.transition_frames = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `upgradePair`: extra money once an upgrade is complete.
#[derive(Debug, Clone, PartialEq)]
pub struct UpgradePair {
    /// The upgrade name, kept as written.
    pub upgrade_type: Vec<u8>,
    pub amount: i32,
}

/// `AutoDepositUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoDepositUpdateModuleData {
    /// `DepositTiming`, in frames.
    pub deposit_frame: u32,
    pub deposit_amount: i32,
    pub initial_capture_bonus: i32,
    /// `ActualMoney`.
    pub is_actual_money: bool,
    /// `UpgradedBoost = UpgradeType:<name> Boost:<amount>`, each line
    /// adding one.
    pub upgrade_boost: Vec<UpgradePair>,
}

impl Default for AutoDepositUpdateModuleData {
    fn default() -> Self {
        Self {
            deposit_frame: 0,
            deposit_amount: 0,
            initial_capture_bonus: 0,
            is_actual_money: true,
            upgrade_boost: Vec::new(),
        }
    }
}

/// `AutoDepositUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn auto_deposit_field(
    ini: &mut Ini<'_>,
    data: &mut AutoDepositUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DepositTiming" => data.deposit_frame = parse_duration_unsigned_int(ini)?,
        b"DepositAmount" => data.deposit_amount = ini.parse_int()?,
        b"InitialCaptureBonus" => data.initial_capture_bonus = ini.parse_int()?,
        b"ActualMoney" => data.is_actual_money = ini.parse_bool()?,
        b"UpgradedBoost" => {
            let pair = upgrade_pair(ini)?;
            data.upgrade_boost.push(pair)
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `parseUpgradePair`.
pub(crate) fn upgrade_pair(ini: &mut Ini<'_>) -> IniResult<UpgradePair> {
    let upgrade_type = labeled_name(ini, b"UpgradeType", b"Boost")?;
    let token = ini.token(SEPS_COLON)?.to_vec();
    let amount = scan_or_invalid(ini, &token, scan_int)?;
    Ok(UpgradePair {
        upgrade_type,
        amount,
    })
}

/// `<first>:<name> <second>:`, read up to colons, for `parseUpgradePair`
/// and `parseFactionObjectCreationList`; the labels match in any case and
/// the name is returned. EA reads a missing second label as a null string
/// and crashes; it is invalid data here, as in the community tree.
fn labeled_name(ini: &mut Ini<'_>, first: &[u8], second: &[u8]) -> IniResult<Vec<u8>> {
    fn label(ini: &mut Ini<'_>, label: &[u8], token: Option<&[u8]>) -> IniResult<()> {
        if token.is_some_and(|token| token.eq_ignore_ascii_case(label)) {
            return Ok(());
        }
        let detail = format!("expected {}", String::from_utf8_lossy(label));
        Err(ini.error(IniErrorKind::InvalidData, detail))
    }
    let token = ini.token(SEPS_COLON)?.to_vec();
    label(ini, first, Some(&token))?;
    let Some(name) = ini.token_or_none(SEPS_COLON).map(<[u8]>::to_vec) else {
        let detail = format!("missing name after {}", String::from_utf8_lossy(first));
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    };
    let token = ini.token_or_none(SEPS_COLON).map(<[u8]>::to_vec);
    label(ini, second, token.as_deref())?;
    Ok(name)
}

/// `TheStructureCollapsePhaseNames`, in `StructureCollapsePhaseType` order.
pub const STRUCTURE_COLLAPSE_PHASE_NAMES: [&str; 4] = ["INITIAL", "DELAY", "BURST", "FINAL"];

/// `StructureCollapseUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct StructureCollapseUpdateModuleData {
    /// Frames, read as unsigned durations into the original's `Int`s.
    pub min_collapse_delay: u32,
    pub max_collapse_delay: u32,
    pub min_burst_delay: u32,
    pub max_burst_delay: u32,
    pub big_burst_frequency: i32,
    pub collapse_damping: f32,
    pub max_shudder: f32,
    /// Object creation list name keys by phase (indexed as
    /// [`STRUCTURE_COLLAPSE_PHASE_NAMES`]); `None` when not found.
    pub ocls: [Vec<Option<NameKey>>; 4],
    /// FX list name keys by phase; `None` when not found.
    pub fxs: [Vec<Option<NameKey>>; 4],
    /// How many of each phase's lists play; one, and never read.
    pub ocl_count: [u32; 4],
    pub fx_count: [u32; 4],
    pub die_mux: DieMuxData,
}

impl Default for StructureCollapseUpdateModuleData {
    fn default() -> Self {
        Self {
            min_collapse_delay: 0,
            max_collapse_delay: 0,
            min_burst_delay: 9999,
            max_burst_delay: 0,
            big_burst_frequency: 0,
            collapse_damping: 0.0,
            max_shudder: 0.0,
            ocls: Default::default(),
            fxs: Default::default(),
            ocl_count: [1; 4],
            fx_count: [1; 4],
            die_mux: DieMuxData::default(),
        }
    }
}

/// `StructureCollapseUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, its own, then `DieMuxData`'s.
pub(crate) fn structure_collapse_field(
    ini: &mut Ini<'_>,
    data: &mut StructureCollapseUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MinCollapseDelay" => data.min_collapse_delay = parse_duration_unsigned_int(ini)?,
        b"MaxCollapseDelay" => data.max_collapse_delay = parse_duration_unsigned_int(ini)?,
        b"MinBurstDelay" => data.min_burst_delay = parse_duration_unsigned_int(ini)?,
        b"MaxBurstDelay" => data.max_burst_delay = parse_duration_unsigned_int(ini)?,
        b"CollapseDamping" => data.collapse_damping = ini.parse_real()?,
        b"MaxShudder" => data.max_shudder = ini.parse_real()?,
        b"BigBurstFrequency" => data.big_burst_frequency = ini.parse_int()?,
        b"OCL" => {
            let phase = ini.parse_index_list(&STRUCTURE_COLLAPSE_PHASE_NAMES)?;
            for name in phase_names(ini)? {
                let found = refs.ocls.find(&name, refs.name_keys);
                data.ocls[phase].push(found);
            }
        }
        b"FXList" => {
            let phase = ini.parse_index_list(&STRUCTURE_COLLAPSE_PHASE_NAMES)?;
            for name in phase_names(ini)? {
                let found = refs.fx_lists.find(&name, refs.name_keys);
                data.fxs[phase].push(found);
            }
        }
        _ => return die_mux_field(ini, &mut data.die_mux, field),
    }
    Ok(true)
}

/// `parseOCL` and `parseFX`: one or more names, each added even when not
/// found.
fn phase_names(ini: &mut Ini<'_>) -> IniResult<Vec<Vec<u8>>> {
    let mut names = vec![ini.owned_token()?];
    parse_ascii_string_vector_append(ini, &mut names);
    Ok(names)
}

/// `RadarUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RadarUpdateModuleData {
    /// Frames.
    pub radar_extend_time: f32,
}

/// `RadarUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn radar_field(
    ini: &mut Ini<'_>,
    data: &mut RadarUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"RadarExtendTime" => data.radar_extend_time = parse_duration_real(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `CleanupHazardUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CleanupHazardUpdateModuleData {
    /// An index into [`crate::ocl::WEAPON_SLOT_NAMES`]; `PRIMARY` by
    /// default.
    pub weapon_slot: usize,
    /// `ScanRate`, in frames.
    pub scan_frames: u32,
    pub scan_range: f32,
}

/// `CleanupHazardUpdateModuleData`: `ModuleData`'s (empty) table, then its
/// own.
pub(crate) fn cleanup_hazard_field(
    ini: &mut Ini<'_>,
    data: &mut CleanupHazardUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"WeaponSlot" => data.weapon_slot = weapon_slot(ini)?,
        b"ScanRate" => data.scan_frames = parse_duration_unsigned_int(ini)?,
        b"ScanRange" => data.scan_range = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `INI::parseLookupList` with `TheWeaponSlotTypeNamesLookupList`, whose
/// values are the slots' indices.
fn weapon_slot(ini: &mut Ini<'_>) -> IniResult<usize> {
    ini.parse_index_list(&WEAPON_SLOT_NAMES)
}

/// `DemoTrapUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DemoTrapUpdateModuleData {
    /// `DetonationWeapon`: a weapon name key; `None` when not found.
    pub detonation_weapon: Option<NameKey>,
    /// `IgnoreTargetTypes`: bits indexed by
    /// [`crate::thing::KIND_OF_NAMES`].
    pub ignore_kind_of: u128,
    /// Indices into [`crate::ocl::WEAPON_SLOT_NAMES`]; `PRIMARY` by
    /// default.
    pub manual_mode_weapon_slot: usize,
    pub detonation_weapon_slot: usize,
    pub proximity_mode_weapon_slot: usize,
    pub trigger_detonation_range: f32,
    /// `ScanRate`, in frames.
    pub scan_frames: u32,
    /// `DefaultProximityMode`.
    pub defaults_to_proximity_mode: bool,
    /// `AutoDetonationWithFriendsInvolved`.
    pub friendly_detonation: bool,
    pub detonate_when_killed: bool,
}

/// `DemoTrapUpdateModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn demo_trap_field(
    ini: &mut Ini<'_>,
    data: &mut DemoTrapUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DefaultProximityMode" => data.defaults_to_proximity_mode = ini.parse_bool()?,
        b"DetonationWeaponSlot" => data.detonation_weapon_slot = weapon_slot(ini)?,
        b"ProximityModeWeaponSlot" => data.proximity_mode_weapon_slot = weapon_slot(ini)?,
        b"ManualModeWeaponSlot" => data.manual_mode_weapon_slot = weapon_slot(ini)?,
        b"TriggerDetonationRange" => data.trigger_detonation_range = ini.parse_real()?,
        b"IgnoreTargetTypes" => kind_of(ini, &mut data.ignore_kind_of)?,
        b"ScanRate" => data.scan_frames = parse_duration_unsigned_int(ini)?,
        b"AutoDetonationWithFriendsInvolved" => data.friendly_detonation = ini.parse_bool()?,
        b"DetonationWeapon" => data.detonation_weapon = refs.weapon(ini)?,
        b"DetonateWhenKilled" => data.detonate_when_killed = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `DynamicShroudClearingRangeUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DynamicShroudClearingRangeUpdateModuleData {
    /// Frames.
    pub shrink_delay: u32,
    pub shrink_time: u32,
    pub grow_delay: u32,
    pub grow_time: u32,
    pub final_vision: f32,
    pub change_interval: u32,
    pub grow_interval: u32,
    /// Never read: no field sets it.
    pub do_spy_sat_fx: bool,
    pub grid_decal_template: RadiusDecalTemplate,
}

/// `DynamicShroudClearingRangeUpdateModuleData`: `UpdateModuleData`'s
/// (empty) table, then its own.
pub(crate) fn dynamic_shroud_clearing_range_field(
    ini: &mut Ini<'_>,
    data: &mut DynamicShroudClearingRangeUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ChangeInterval" => data.change_interval = parse_duration_unsigned_int(ini)?,
        b"GrowInterval" => data.grow_interval = parse_duration_unsigned_int(ini)?,
        b"ShrinkDelay" => data.shrink_delay = parse_duration_unsigned_int(ini)?,
        b"ShrinkTime" => data.shrink_time = parse_duration_unsigned_int(ini)?,
        b"GrowDelay" => data.grow_delay = parse_duration_unsigned_int(ini)?,
        b"GrowTime" => data.grow_time = parse_duration_unsigned_int(ini)?,
        b"FinalVision" => data.final_vision = ini.parse_real()?,
        b"GridDecalTemplate" => radius_decal::parse(ini, &mut data.grid_decal_template)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `FireOCLAfterWeaponCooldownUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct FireOclAfterWeaponCooldownUpdateModuleData {
    pub upgrade_mux: UpgradeMuxData,
    /// An object creation list name key; `None` when not found.
    pub ocl: Option<NameKey>,
    /// An index into [`crate::ocl::WEAPON_SLOT_NAMES`].
    pub weapon_slot: usize,
    /// `MinShotsToCreateOCL`.
    pub min_shots_required: u32,
    /// `OCLLifetimePerSecond`: milliseconds of lifetime per second of
    /// firing, read as a plain count.
    pub ocl_lifetime_per_second: u32,
    /// `OCLLifetimeMaxCap`, in frames.
    pub ocl_max_frames: u32,
}

impl Default for FireOclAfterWeaponCooldownUpdateModuleData {
    fn default() -> Self {
        Self {
            upgrade_mux: UpgradeMuxData::default(),
            ocl: None,
            weapon_slot: 0,
            min_shots_required: 1,
            ocl_lifetime_per_second: 1000,
            ocl_max_frames: 1000,
        }
    }
}

/// `FireOCLAfterWeaponCooldownUpdateModuleData`: `UpdateModuleData`'s
/// (empty) table, its own, then `UpgradeMuxData`'s.
pub(crate) fn fire_ocl_after_weapon_cooldown_field(
    ini: &mut Ini<'_>,
    data: &mut FireOclAfterWeaponCooldownUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"WeaponSlot" => data.weapon_slot = weapon_slot(ini)?,
        b"OCL" => data.ocl = refs.ocl(ini)?,
        b"MinShotsToCreateOCL" => data.min_shots_required = ini.parse_unsigned_int()?,
        b"OCLLifetimePerSecond" => data.ocl_lifetime_per_second = ini.parse_unsigned_int()?,
        b"OCLLifetimeMaxCap" => data.ocl_max_frames = parse_duration_unsigned_int(ini)?,
        _ => return upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field),
    }
    Ok(true)
}

/// `HijackerUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HijackerUpdateModuleData {
    /// `AttachToTargetBone`.
    pub attach_to_bone: Vec<u8>,
    /// An object name, kept as written.
    pub parachute_name: Vec<u8>,
}

/// `HijackerUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn hijacker_field(
    ini: &mut Ini<'_>,
    data: &mut HijackerUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"AttachToTargetBone" => data.attach_to_bone = ini.ascii_string(),
        b"ParachuteName" => data.parachute_name = ini.ascii_string(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `TheStructureTopplePhaseNames`, in `StructureTopplePhaseType` order.
pub const STRUCTURE_TOPPLE_PHASE_NAMES: [&str; 3] = ["INITIAL", "DELAY", "FINAL"];

/// `AngleFXInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct AngleFxInfo {
    /// Radians.
    pub angle: f32,
    /// An FX list name key; `None` when not found.
    pub fx_list: Option<NameKey>,
}

/// `StructureToppleUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct StructureToppleUpdateModuleData {
    pub die_mux: DieMuxData,
    /// Frames, read as unsigned durations into the original's `Int`s.
    pub min_topple_delay: u32,
    pub max_topple_delay: u32,
    pub min_topple_burst_delay: u32,
    pub max_topple_burst_delay: u32,
    pub structural_integrity: f32,
    pub structural_decay: f32,
    /// Bits indexed by [`crate::armor::DAMAGE_TYPE_NAMES`]; every bit by
    /// default.
    pub damage_fx_types: u64,
    /// FX list name keys; `None` when not found.
    pub topple_start_fx_list: Option<NameKey>,
    pub topple_delay_fx_list: Option<NameKey>,
    /// `TopplingFX`.
    pub topple_fx_list: Option<NameKey>,
    pub topple_done_fx_list: Option<NameKey>,
    pub crushing_fx_list: Option<NameKey>,
    /// A weapon name, kept as written.
    pub crushing_weapon_name: Vec<u8>,
    /// Object creation list name keys by phase (indexed as
    /// [`STRUCTURE_TOPPLE_PHASE_NAMES`]); `None` when not found.
    pub ocls: [Vec<Option<NameKey>>; 3],
    /// How many of each phase's lists play; one, and never read.
    pub ocl_count: [u32; 3],
    /// `AngleFX = <degrees> <list>`, each line adding one.
    pub angle_fx: Vec<AngleFxInfo>,
}

impl Default for StructureToppleUpdateModuleData {
    fn default() -> Self {
        Self {
            die_mux: DieMuxData::default(),
            min_topple_delay: 0,
            max_topple_delay: 0,
            min_topple_burst_delay: 0,
            max_topple_burst_delay: 0,
            structural_integrity: 0.1,
            structural_decay: 0.0,
            damage_fx_types: ALL_DAMAGE_TYPES,
            topple_start_fx_list: None,
            topple_delay_fx_list: None,
            topple_fx_list: None,
            topple_done_fx_list: None,
            crushing_fx_list: None,
            crushing_weapon_name: Vec::new(),
            ocls: Default::default(),
            ocl_count: [1; 3],
            angle_fx: Vec::new(),
        }
    }
}

/// `StructureToppleUpdateModuleData`: `UpdateModuleData`'s (empty) table,
/// its own, then `DieMuxData`'s. Its bone effects have no field.
pub(crate) fn structure_topple_field(
    ini: &mut Ini<'_>,
    data: &mut StructureToppleUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MinToppleDelay" => data.min_topple_delay = parse_duration_unsigned_int(ini)?,
        b"MaxToppleDelay" => data.max_topple_delay = parse_duration_unsigned_int(ini)?,
        b"MinToppleBurstDelay" => data.min_topple_burst_delay = parse_duration_unsigned_int(ini)?,
        b"MaxToppleBurstDelay" => data.max_topple_burst_delay = parse_duration_unsigned_int(ini)?,
        b"StructuralIntegrity" => data.structural_integrity = ini.parse_real()?,
        b"StructuralDecay" => data.structural_decay = ini.parse_real()?,
        b"DamageFXTypes" => data.damage_fx_types = parse_damage_type_flags(ini)?,
        b"TopplingFX" => data.topple_fx_list = refs.fx_list(ini)?,
        b"ToppleDelayFX" => data.topple_delay_fx_list = refs.fx_list(ini)?,
        b"ToppleStartFX" => data.topple_start_fx_list = refs.fx_list(ini)?,
        b"ToppleDoneFX" => data.topple_done_fx_list = refs.fx_list(ini)?,
        b"CrushingFX" => data.crushing_fx_list = refs.fx_list(ini)?,
        b"CrushingWeaponName" => data.crushing_weapon_name = ini.ascii_string(),
        b"OCL" => {
            let phase = ini.parse_index_list(&STRUCTURE_TOPPLE_PHASE_NAMES)?;
            for name in phase_names(ini)? {
                let found = refs.ocls.find(&name, refs.name_keys);
                data.ocls[phase].push(found);
            }
        }
        b"AngleFX" => {
            // `parseAngleFX` converts as `angle * PI / 180`.
            let angle = ini.parse_real()?;
            let fx_list = refs.fx_list(ini)?;
            data.angle_fx.push(AngleFxInfo {
                angle: angle * PI / 180.0,
                fx_list,
            })
        }
        _ => return die_mux_field(ini, &mut data.die_mux, field),
    }
    Ok(true)
}

/// `TechBuildingBehaviorModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TechBuildingBehaviorModuleData {
    /// An FX list name key; `None` when not found.
    pub pulse_fx: Option<NameKey>,
    /// Frames.
    pub pulse_fx_rate: u32,
}

/// `TechBuildingBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn tech_building_field(
    ini: &mut Ini<'_>,
    data: &mut TechBuildingBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"PulseFX" => data.pulse_fx = refs.fx_list(ini)?,
        b"PulseFXRate" => data.pulse_fx_rate = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `AssistedTargetingUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct AssistedTargetingUpdateModuleData {
    /// `AssistingClipSize`.
    pub clip_size: i32,
    /// `AssistingWeaponSlot`: an index into
    /// [`crate::ocl::WEAPON_SLOT_NAMES`].
    pub weapon_slot: usize,
    /// Object names, kept as written.
    pub laser_from_assisted_name: Vec<u8>,
    pub laser_to_target_name: Vec<u8>,
}

impl Default for AssistedTargetingUpdateModuleData {
    fn default() -> Self {
        Self {
            clip_size: 1,
            weapon_slot: 0,
            laser_from_assisted_name: Vec::new(),
            laser_to_target_name: Vec::new(),
        }
    }
}

/// `AssistedTargetingUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn assisted_targeting_field(
    ini: &mut Ini<'_>,
    data: &mut AssistedTargetingUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"AssistingClipSize" => data.clip_size = ini.parse_int()?,
        b"AssistingWeaponSlot" => data.weapon_slot = weapon_slot(ini)?,
        b"LaserFromAssisted" => data.laser_from_assisted_name = ini.ascii_string(),
        b"LaserToTarget" => data.laser_to_target_name = ini.ascii_string(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `EMPUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct EmpUpdateModuleData {
    /// `Lifetime`, in frames.
    pub life_frames: u32,
    /// `StartFadeTime`, in frames.
    pub start_fade_frame: u32,
    /// Frames.
    pub disabled_duration: u32,
    pub start_scale: f32,
    pub target_scale_min: f32,
    pub target_scale_max: f32,
    pub start_color: RgbColor,
    pub end_color: RgbColor,
    /// A particle system name, kept as written.
    pub disable_fx_particle_system: Vec<u8>,
    pub sparks_per_cubic_foot: f32,
    pub effect_radius: f32,
    /// `DoesNotAffect`: bits named by [`WEAPON_AFFECTS_MASK_NAMES`].
    pub reject_mask: u32,
    /// `VictimRequiredKindOf`: bits indexed by
    /// [`crate::thing::KIND_OF_NAMES`].
    pub victim_kind_of: u128,
    /// `VictimForbiddenKindOf`.
    pub victim_kind_of_not: u128,
    pub does_not_affect_my_own_buildings: bool,
}

impl Default for EmpUpdateModuleData {
    fn default() -> Self {
        Self {
            life_frames: 1,
            start_fade_frame: 0,
            disabled_duration: 0,
            start_scale: 1.0,
            target_scale_min: 1.0,
            target_scale_max: 1.0,
            start_color: RgbColor::from_int(0xffff_ffff),
            end_color: RgbColor::from_int(0),
            disable_fx_particle_system: Vec::new(),
            sparks_per_cubic_foot: 0.001,
            effect_radius: 200.0,
            reject_mask: 0,
            victim_kind_of: 0,
            victim_kind_of_not: 0,
            does_not_affect_my_own_buildings: false,
        }
    }
}

/// `EMPUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn emp_field(
    ini: &mut Ini<'_>,
    data: &mut EmpUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Lifetime" => data.life_frames = parse_duration_unsigned_int(ini)?,
        b"StartFadeTime" => data.start_fade_frame = parse_duration_unsigned_int(ini)?,
        b"StartScale" => data.start_scale = ini.parse_real()?,
        b"DisabledDuration" => data.disabled_duration = parse_duration_unsigned_int(ini)?,
        b"TargetScaleMax" => data.target_scale_max = ini.parse_real()?,
        b"TargetScaleMin" => data.target_scale_min = ini.parse_real()?,
        b"StartColor" => data.start_color = parse_rgb_color(ini)?,
        b"EndColor" => data.end_color = parse_rgb_color(ini)?,
        b"DisableFXParticleSystem" => data.disable_fx_particle_system = particle_system(ini)?,
        b"SparksPerCubicFoot" => data.sparks_per_cubic_foot = ini.parse_real()?,
        b"EffectRadius" => data.effect_radius = ini.parse_real()?,
        b"DoesNotAffect" => {
            parse_bit_string32(ini, &WEAPON_AFFECTS_MASK_NAMES, &mut data.reject_mask)?
        }
        b"DoesNotAffectMyOwnBuildings" => {
            data.does_not_affect_my_own_buildings = ini.parse_bool()?
        }
        b"VictimRequiredKindOf" => kind_of(ini, &mut data.victim_kind_of)?,
        b"VictimForbiddenKindOf" => kind_of(ini, &mut data.victim_kind_of_not)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `FloatUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FloatUpdateModuleData {
    pub enabled: bool,
}

/// `FloatUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn float_field(
    ini: &mut Ini<'_>,
    data: &mut FloatUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Enabled" => data.enabled = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `OCLUpdateModuleData::FactionOCLInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct FactionOclInfo {
    /// A player template's side name, kept as written.
    pub faction_name: Vec<u8>,
    /// An object creation list name key; `None` when not found.
    pub ocl: Option<NameKey>,
}

/// `OCLUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OclUpdateModuleData {
    /// An object creation list name key; `None` when not found.
    pub ocl: Option<NameKey>,
    /// `FactionOCL = Faction:<side> OCL:<list>`, each line adding one.
    pub faction_ocl: Vec<FactionOclInfo>,
    /// Frames.
    pub min_delay: u32,
    pub max_delay: u32,
    /// `CreateAtEdge`.
    pub is_create_at_edge: bool,
    /// `FactionTriggered`.
    pub is_faction_triggered: bool,
}

/// `OCLUpdateModuleData`: `UpdateModuleData`'s (empty) table, then its
/// own.
pub(crate) fn ocl_update_field(
    ini: &mut Ini<'_>,
    data: &mut OclUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"OCL" => data.ocl = refs.ocl(ini)?,
        b"FactionOCL" => {
            // `parseFactionObjectCreationList`.
            let faction_name = labeled_name(ini, b"Faction", b"OCL")?;
            let ocl = refs.ocl(ini)?;
            data.faction_ocl.push(FactionOclInfo { faction_name, ocl })
        }
        b"MinDelay" => data.min_delay = parse_duration_unsigned_int(ini)?,
        b"MaxDelay" => data.max_delay = parse_duration_unsigned_int(ini)?,
        b"CreateAtEdge" => data.is_create_at_edge = ini.parse_bool()?,
        b"FactionTriggered" => data.is_faction_triggered = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `PowerPlantUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PowerPlantUpdateModuleData {
    /// Frames.
    pub rods_extend_time: u32,
}

/// `PowerPlantUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn power_plant_field(
    ini: &mut Ini<'_>,
    data: &mut PowerPlantUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"RodsExtendTime" => data.rods_extend_time = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `FireWeaponWhenDamagedBehaviorModuleData`. Weapons are name keys;
/// `None` when not found.
#[derive(Debug, Clone, PartialEq)]
pub struct FireWeaponWhenDamagedBehaviorModuleData {
    pub upgrade_mux: UpgradeMuxData,
    /// `StartsActive`.
    pub initially_active: bool,
    /// Bits indexed by [`crate::armor::DAMAGE_TYPE_NAMES`]; every bit by
    /// default.
    pub damage_types: u64,
    pub damage_amount: f32,
    pub reaction_weapon_pristine: Option<NameKey>,
    pub reaction_weapon_damaged: Option<NameKey>,
    pub reaction_weapon_really_damaged: Option<NameKey>,
    pub reaction_weapon_rubble: Option<NameKey>,
    pub continuous_weapon_pristine: Option<NameKey>,
    pub continuous_weapon_damaged: Option<NameKey>,
    pub continuous_weapon_really_damaged: Option<NameKey>,
    pub continuous_weapon_rubble: Option<NameKey>,
}

impl Default for FireWeaponWhenDamagedBehaviorModuleData {
    fn default() -> Self {
        Self {
            upgrade_mux: UpgradeMuxData::default(),
            initially_active: false,
            damage_types: ALL_DAMAGE_TYPES,
            damage_amount: 0.0,
            reaction_weapon_pristine: None,
            reaction_weapon_damaged: None,
            reaction_weapon_really_damaged: None,
            reaction_weapon_rubble: None,
            continuous_weapon_pristine: None,
            continuous_weapon_damaged: None,
            continuous_weapon_really_damaged: None,
            continuous_weapon_rubble: None,
        }
    }
}

/// `FireWeaponWhenDamagedBehaviorModuleData`: `UpdateModuleData`'s (empty)
/// table, its own, then `UpgradeMuxData`'s.
pub(crate) fn fire_weapon_when_damaged_field(
    ini: &mut Ini<'_>,
    data: &mut FireWeaponWhenDamagedBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    let d = data;
    match field {
        b"StartsActive" => d.initially_active = ini.parse_bool()?,
        b"ReactionWeaponPristine" => d.reaction_weapon_pristine = refs.weapon(ini)?,
        b"ReactionWeaponDamaged" => d.reaction_weapon_damaged = refs.weapon(ini)?,
        b"ReactionWeaponReallyDamaged" => d.reaction_weapon_really_damaged = refs.weapon(ini)?,
        b"ReactionWeaponRubble" => d.reaction_weapon_rubble = refs.weapon(ini)?,
        b"ContinuousWeaponPristine" => d.continuous_weapon_pristine = refs.weapon(ini)?,
        b"ContinuousWeaponDamaged" => d.continuous_weapon_damaged = refs.weapon(ini)?,
        b"ContinuousWeaponReallyDamaged" => {
            d.continuous_weapon_really_damaged = refs.weapon(ini)?
        }
        b"ContinuousWeaponRubble" => d.continuous_weapon_rubble = refs.weapon(ini)?,
        b"DamageTypes" => d.damage_types = parse_damage_type_flags(ini)?,
        b"DamageAmount" => d.damage_amount = ini.parse_real()?,
        _ => return upgrade_mux_field(ini, &mut d.upgrade_mux, refs, field),
    }
    Ok(true)
}

/// `OverchargeBehaviorModuleData`, as fractions of maximum health.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverchargeBehaviorModuleData {
    pub health_percent_to_drain_per_second: f32,
    pub not_allowed_when_health_below_percent: f32,
}

/// `OverchargeBehaviorModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn overcharge_field(
    ini: &mut Ini<'_>,
    data: &mut OverchargeBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"HealthPercentToDrainPerSecond" => {
            data.health_percent_to_drain_per_second = ini.parse_percent_to_real()?
        }
        b"NotAllowedWhenHealthBelowPercent" => {
            data.not_allowed_when_health_below_percent = ini.parse_percent_to_real()?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `RebuildHoleBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct RebuildHoleBehaviorModuleData {
    /// Frames.
    pub worker_respawn_delay: f32,
    /// `HoleHealthRegen%PerSecond`: a fraction of maximum health.
    pub hole_health_regen_percent_per_second: f32,
    /// `WorkerObjectName`, kept as written.
    pub worker_template_name: Vec<u8>,
}

impl Default for RebuildHoleBehaviorModuleData {
    fn default() -> Self {
        Self {
            worker_respawn_delay: 0.0,
            hole_health_regen_percent_per_second: 0.1,
            worker_template_name: Vec::new(),
        }
    }
}

/// `RebuildHoleBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn rebuild_hole_field(
    ini: &mut Ini<'_>,
    data: &mut RebuildHoleBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"WorkerObjectName" => data.worker_template_name = ini.ascii_string(),
        b"WorkerRespawnDelay" => data.worker_respawn_delay = parse_duration_real(ini)?,
        b"HoleHealthRegen%PerSecond" => {
            data.hole_health_regen_percent_per_second = ini.parse_percent_to_real()?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SpyVisionUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpyVisionUpdateModuleData {
    pub upgrade_mux: UpgradeMuxData,
    pub needs_upgrade: bool,
    pub self_powered: bool,
    /// Frames.
    pub self_powered_duration: u32,
    pub self_powered_interval: u32,
    /// `SpyOnKindof`: bits indexed by [`crate::thing::KIND_OF_NAMES`];
    /// every bit by default.
    pub spy_on_kind_of: u128,
}

impl Default for SpyVisionUpdateModuleData {
    fn default() -> Self {
        Self {
            upgrade_mux: UpgradeMuxData::default(),
            needs_upgrade: false,
            self_powered: false,
            self_powered_duration: 0,
            self_powered_interval: 0,
            spy_on_kind_of: ALL_KIND_OF,
        }
    }
}

/// `SpyVisionUpdateModuleData`: `UpdateModuleData`'s (empty) table, its
/// own, then `UpgradeMuxData`'s.
pub(crate) fn spy_vision_field(
    ini: &mut Ini<'_>,
    data: &mut SpyVisionUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"NeedsUpgrade" => data.needs_upgrade = ini.parse_bool()?,
        b"SelfPowered" => data.self_powered = ini.parse_bool()?,
        b"SelfPoweredDuration" => data.self_powered_duration = parse_duration_unsigned_int(ini)?,
        b"SelfPoweredInterval" => data.self_powered_interval = parse_duration_unsigned_int(ini)?,
        b"SpyOnKindof" => kind_of(ini, &mut data.spy_on_kind_of)?,
        _ => return upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field),
    }
    Ok(true)
}

/// `PilotFindVehicleUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct PilotFindVehicleUpdateModuleData {
    /// `ScanRate`, in frames.
    pub scan_frames: u32,
    pub scan_range: f32,
    /// A fraction of maximum health, read as a plain real.
    pub min_health: f32,
}

impl Default for PilotFindVehicleUpdateModuleData {
    fn default() -> Self {
        Self {
            scan_frames: 0,
            scan_range: 0.0,
            min_health: 0.5,
        }
    }
}

/// `PilotFindVehicleUpdateModuleData`: `ModuleData`'s (empty) table, then
/// its own.
pub(crate) fn pilot_find_vehicle_field(
    ini: &mut Ini<'_>,
    data: &mut PilotFindVehicleUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ScanRate" => data.scan_frames = parse_duration_unsigned_int(ini)?,
        b"ScanRange" => data.scan_range = ini.parse_real()?,
        b"MinHealth" => data.min_health = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `FireSpreadUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireSpreadUpdateModuleData {
    /// `OCLEmbers`: an object creation list name key; `None` when not
    /// found.
    pub ocl_embers: Option<NameKey>,
    /// `MinSpreadDelay` and `MaxSpreadDelay`, in frames.
    pub min_spread_try_delay: u32,
    pub max_spread_try_delay: u32,
    pub spread_try_range: f32,
}

/// `FireSpreadUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn fire_spread_field(
    ini: &mut Ini<'_>,
    data: &mut FireSpreadUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"OCLEmbers" => data.ocl_embers = refs.ocl(ini)?,
        b"MinSpreadDelay" => data.min_spread_try_delay = parse_duration_unsigned_int(ini)?,
        b"MaxSpreadDelay" => data.max_spread_try_delay = parse_duration_unsigned_int(ini)?,
        b"SpreadTryRange" => data.spread_try_range = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `StickyBombUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct StickyBombUpdateModuleData {
    /// `AttachToTargetBone`.
    pub attach_to_bone: Vec<u8>,
    pub offset_z: f32,
    /// `GeometryBasedDamageWeapon`: a weapon name key; `None` when not
    /// found.
    pub geometry_based_damage_weapon: Option<NameKey>,
    /// An FX list name key; `None` when not found.
    pub geometry_based_damage_fx: Option<NameKey>,
}

impl Default for StickyBombUpdateModuleData {
    fn default() -> Self {
        Self {
            attach_to_bone: Vec::new(),
            offset_z: 10.0,
            geometry_based_damage_weapon: None,
            geometry_based_damage_fx: None,
        }
    }
}

/// `StickyBombUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn sticky_bomb_field(
    ini: &mut Ini<'_>,
    data: &mut StickyBombUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"AttachToTargetBone" => data.attach_to_bone = ini.ascii_string(),
        b"OffsetZ" => data.offset_z = ini.parse_real()?,
        b"GeometryBasedDamageWeapon" => data.geometry_based_damage_weapon = refs.weapon(ini)?,
        b"GeometryBasedDamageFX" => data.geometry_based_damage_fx = refs.fx_list(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `WeaponBonusUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponBonusUpdateModuleData {
    /// Bits indexed by [`crate::thing::KIND_OF_NAMES`].
    pub required_affect_kind_of: u128,
    pub forbidden_affect_kind_of: u128,
    /// Frames.
    pub bonus_duration: u32,
    pub bonus_delay: u32,
    pub bonus_range: f32,
    /// An index into [`WEAPON_BONUS_NAMES`], or -1
    /// (`WEAPONBONUSCONDITION_INVALID`) by default.
    pub bonus_condition_type: i32,
}

impl Default for WeaponBonusUpdateModuleData {
    fn default() -> Self {
        Self {
            required_affect_kind_of: 0,
            forbidden_affect_kind_of: 0,
            bonus_duration: 0,
            bonus_delay: 0,
            bonus_range: 0.0,
            bonus_condition_type: -1,
        }
    }
}

/// `WeaponBonusUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn weapon_bonus_field(
    ini: &mut Ini<'_>,
    data: &mut WeaponBonusUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"RequiredAffectKindOf" => kind_of(ini, &mut data.required_affect_kind_of)?,
        b"ForbiddenAffectKindOf" => kind_of(ini, &mut data.forbidden_affect_kind_of)?,
        b"BonusDuration" => data.bonus_duration = parse_duration_unsigned_int(ini)?,
        b"BonusDelay" => data.bonus_delay = parse_duration_unsigned_int(ini)?,
        b"BonusRange" => data.bonus_range = ini.parse_real()?,
        b"BonusConditionType" => {
            data.bonus_condition_type = ini.parse_index_list(&WEAPON_BONUS_NAMES)? as i32
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `DynamicGeometryInfoUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicGeometryInfoUpdateModuleData {
    /// Frames.
    pub initial_delay: u32,
    pub initial_height: f32,
    pub initial_major_radius: f32,
    pub initial_minor_radius: f32,
    pub final_height: f32,
    pub final_major_radius: f32,
    pub final_minor_radius: f32,
    /// Frames; one by default.
    pub transition_time: u32,
    pub reverse_at_transition_time: bool,
}

impl Default for DynamicGeometryInfoUpdateModuleData {
    fn default() -> Self {
        Self {
            initial_delay: 0,
            initial_height: 0.0,
            initial_major_radius: 0.0,
            initial_minor_radius: 0.0,
            final_height: 0.0,
            final_major_radius: 0.0,
            final_minor_radius: 0.0,
            transition_time: 1,
            reverse_at_transition_time: false,
        }
    }
}

/// `DynamicGeometryInfoUpdateModuleData`: `ModuleData`'s (empty) table,
/// then its own.
pub(crate) fn dynamic_geometry_info_field(
    ini: &mut Ini<'_>,
    data: &mut DynamicGeometryInfoUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"InitialDelay" => data.initial_delay = parse_duration_unsigned_int(ini)?,
        b"InitialHeight" => data.initial_height = ini.parse_real()?,
        b"InitialMajorRadius" => data.initial_major_radius = ini.parse_real()?,
        b"InitialMinorRadius" => data.initial_minor_radius = ini.parse_real()?,
        b"FinalHeight" => data.final_height = ini.parse_real()?,
        b"FinalMajorRadius" => data.final_major_radius = ini.parse_real()?,
        b"FinalMinorRadius" => data.final_minor_radius = ini.parse_real()?,
        b"TransitionTime" => data.transition_time = parse_duration_unsigned_int(ini)?,
        b"ReverseAtTransitionTime" => data.reverse_at_transition_time = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `MAX_FIRESTORM_SYSTEMS`.
pub const MAX_FIRESTORM_SYSTEMS: usize = 16;

/// `FirestormDynamicGeometryInfoUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct FirestormDynamicGeometryInfoUpdateModuleData {
    pub geometry: DynamicGeometryInfoUpdateModuleData,
    /// An FX list name key; `None` when not found.
    pub fx_list: Option<NameKey>,
    /// `ParticleSystem1` to `ParticleSystem16`: names, kept as written.
    pub particle_system: [Vec<u8>; MAX_FIRESTORM_SYSTEMS],
    pub particle_offset_z: f32,
    pub scorch_size: f32,
    /// Frames.
    pub delay_between_damage_frames: f32,
    pub damage_amount: f32,
    pub max_height_for_damage: f32,
}

impl Default for FirestormDynamicGeometryInfoUpdateModuleData {
    fn default() -> Self {
        Self {
            geometry: DynamicGeometryInfoUpdateModuleData::default(),
            fx_list: None,
            particle_system: Default::default(),
            particle_offset_z: 0.0,
            scorch_size: 0.0,
            delay_between_damage_frames: 0.0,
            damage_amount: 0.0,
            max_height_for_damage: 20.0,
        }
    }
}

/// `FirestormDynamicGeometryInfoUpdateModuleData`:
/// `DynamicGeometryInfoUpdateModuleData`'s table, then its own.
pub(crate) fn firestorm_field(
    ini: &mut Ini<'_>,
    data: &mut FirestormDynamicGeometryInfoUpdateModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if dynamic_geometry_info_field(ini, &mut data.geometry, refs, field)? {
        return Ok(true);
    }
    match field {
        b"DelayBetweenDamageFrames" => data.delay_between_damage_frames = parse_duration_real(ini)?,
        b"DamageAmount" => data.damage_amount = ini.parse_real()?,
        b"MaxHeightForDamage" => data.max_height_for_damage = ini.parse_real()?,
        b"FXList" => data.fx_list = refs.fx_list(ini)?,
        b"ParticleOffsetZ" => data.particle_offset_z = ini.parse_real()?,
        b"ScorchSize" => data.scorch_size = ini.parse_real()?,
        _ => {
            let Some(index) = firestorm_system(field) else {
                return Ok(false);
            };
            data.particle_system[index] = particle_system(ini)?;
        }
    }
    Ok(true)
}

/// The slot a `ParticleSystem<1 to 16>` field names.
fn firestorm_system(field: &[u8]) -> Option<usize> {
    let number = field.strip_prefix(b"ParticleSystem")?;
    (1..=MAX_FIRESTORM_SYSTEMS)
        .find(|n| number == n.to_string().as_bytes())
        .map(|n| n - 1)
}

/// `TensileFormationUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TensileFormationUpdateModuleData {
    pub enabled: bool,
    /// An audio event name, kept as written.
    pub crack_sound: Vec<u8>,
}

/// `TensileFormationUpdateModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn tensile_formation_field(
    ini: &mut Ini<'_>,
    data: &mut TensileFormationUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Enabled" => data.enabled = ini.parse_bool()?,
        b"CrackSound" => parse_audio_event_rts(ini, &mut data.crack_sound)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `WaveGuideUpdateModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WaveGuideUpdateModuleData {
    /// Frames.
    pub wave_delay: f32,
    pub y_size: f32,
    pub linear_wave_spacing: f32,
    pub wave_bend_magnitude: f32,
    /// Per frame.
    pub water_velocity: f32,
    pub preferred_height: f32,
    pub shoreline_effect_distance: f32,
    pub damage_radius: f32,
    pub damage_amount: f32,
    pub topple_force: f32,
    /// Audio event names, kept as written.
    pub random_splash_sound: Vec<u8>,
    pub random_splash_sound_frequency: i32,
    /// A particle system name, kept as written.
    pub bridge_particle: Vec<u8>,
    /// Radians.
    pub bridge_particle_angle_fudge: f32,
    pub looping_sound: Vec<u8>,
}

/// `WaveGuideUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn wave_guide_field(
    ini: &mut Ini<'_>,
    data: &mut WaveGuideUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"WaveDelay" => data.wave_delay = parse_duration_real(ini)?,
        b"YSize" => data.y_size = ini.parse_real()?,
        b"LinearWaveSpacing" => data.linear_wave_spacing = ini.parse_real()?,
        b"WaveBendMagnitude" => data.wave_bend_magnitude = ini.parse_real()?,
        b"WaterVelocity" => data.water_velocity = parse_velocity_real(ini)?,
        b"PreferredHeight" => data.preferred_height = ini.parse_real()?,
        b"ShorelineEffectDistance" => data.shoreline_effect_distance = ini.parse_real()?,
        b"DamageRadius" => data.damage_radius = ini.parse_real()?,
        b"DamageAmount" => data.damage_amount = ini.parse_real()?,
        b"ToppleForce" => data.topple_force = ini.parse_real()?,
        b"RandomSplashSound" => parse_audio_event_rts(ini, &mut data.random_splash_sound)?,
        b"RandomSplashSoundFrequency" => data.random_splash_sound_frequency = ini.parse_int()?,
        b"BridgeParticle" => data.bridge_particle = particle_system(ini)?,
        b"BridgeParticleAngleFudge" => data.bridge_particle_angle_fudge = parse_angle_real(ini)?,
        b"LoopingSound" => parse_audio_event_rts(ini, &mut data.looping_sound)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `CheckpointUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckpointUpdateModuleData {
    /// `ScanDelayTime`, in frames; a second by default.
    pub enemy_scan_delay_time: u32,
}

impl Default for CheckpointUpdateModuleData {
    fn default() -> Self {
        Self {
            enemy_scan_delay_time: 30,
        }
    }
}

/// `CheckpointUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn checkpoint_field(
    ini: &mut Ini<'_>,
    data: &mut CheckpointUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ScanDelayTime" => data.enemy_scan_delay_time = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `EnemyNearUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyNearUpdateModuleData {
    /// `ScanDelayTime`, in frames; a second by default.
    pub enemy_scan_delay_time: u32,
}

impl Default for EnemyNearUpdateModuleData {
    fn default() -> Self {
        Self {
            enemy_scan_delay_time: 30,
        }
    }
}

/// `EnemyNearUpdateModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn enemy_near_field(
    ini: &mut Ini<'_>,
    data: &mut EnemyNearUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ScanDelayTime" => data.enemy_scan_delay_time = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `GrantStealthBehaviorModuleData`. `InitiallyActive`, `SingleBurst` and
/// `HealingAmount` have no field and start at zero.
#[derive(Debug, Clone, PartialEq)]
pub struct GrantStealthBehaviorModuleData {
    pub initially_active: bool,
    pub single_burst: bool,
    pub healing_amount: i32,
    pub start_radius: f32,
    pub final_radius: f32,
    pub radius_grow_rate: f32,
    /// Bits indexed by [`crate::thing::KIND_OF_NAMES`]; every bit by
    /// default.
    pub kind_of: u128,
    /// `RadiusParticleSystemName`, kept as written.
    pub radius_particle_system: Vec<u8>,
}

impl Default for GrantStealthBehaviorModuleData {
    fn default() -> Self {
        Self {
            initially_active: false,
            single_burst: false,
            healing_amount: 0,
            start_radius: 0.0,
            final_radius: 200.0,
            radius_grow_rate: 10.0,
            kind_of: ALL_KIND_OF,
            radius_particle_system: Vec::new(),
        }
    }
}

/// `GrantStealthBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn grant_stealth_field(
    ini: &mut Ini<'_>,
    data: &mut GrantStealthBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"StartRadius" => data.start_radius = ini.parse_real()?,
        b"FinalRadius" => data.final_radius = ini.parse_real()?,
        b"RadiusGrowRate" => data.radius_grow_rate = ini.parse_real()?,
        b"KindOf" => kind_of(ini, &mut data.kind_of)?,
        b"RadiusParticleSystemName" => data.radius_particle_system = particle_system(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `LeafletDropBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct LeafletDropBehaviorModuleData {
    /// `Delay`, in frames.
    pub delay_frames: u32,
    /// Frames.
    pub disabled_duration: u32,
    /// `AffectRadius`.
    pub radius: f32,
    /// A particle system name, kept as written.
    pub leaflet_fx_particle_system: Vec<u8>,
}

impl Default for LeafletDropBehaviorModuleData {
    fn default() -> Self {
        Self {
            delay_frames: 1,
            disabled_duration: 0,
            radius: 60.0,
            leaflet_fx_particle_system: Vec::new(),
        }
    }
}

/// `LeafletDropBehaviorModuleData`: `UpdateModuleData`'s (empty) table,
/// then its own.
pub(crate) fn leaflet_drop_field(
    ini: &mut Ini<'_>,
    data: &mut LeafletDropBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Delay" => data.delay_frames = parse_duration_unsigned_int(ini)?,
        b"DisabledDuration" => data.disabled_duration = parse_duration_unsigned_int(ini)?,
        b"AffectRadius" => data.radius = ini.parse_real()?,
        b"LeafletFXParticleSystem" => data.leaflet_fx_particle_system = particle_system(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SmartBombTargetHomingUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct SmartBombTargetHomingUpdateModuleData {
    pub course_correction_scalar: f32,
}

impl Default for SmartBombTargetHomingUpdateModuleData {
    fn default() -> Self {
        Self {
            course_correction_scalar: 0.99,
        }
    }
}

/// `SmartBombTargetHomingUpdateModuleData`: `UpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn smart_bomb_target_homing_field(
    ini: &mut Ini<'_>,
    data: &mut SmartBombTargetHomingUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"CourseCorrectionScalar" => data.course_correction_scalar = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `SupplyWarehouseCripplingBehaviorModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SupplyWarehouseCripplingBehaviorModuleData {
    /// `SelfHealSupression` (sic), in frames.
    pub self_heal_supression: u32,
    /// Frames.
    pub self_heal_delay: u32,
    pub self_heal_amount: f32,
}

/// `SupplyWarehouseCripplingBehaviorModuleData`: `UpdateModuleData`'s
/// (empty) table, then its own.
pub(crate) fn supply_warehouse_crippling_field(
    ini: &mut Ini<'_>,
    data: &mut SupplyWarehouseCripplingBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"SelfHealSupression" => data.self_heal_supression = parse_duration_unsigned_int(ini)?,
        b"SelfHealDelay" => data.self_heal_delay = parse_duration_unsigned_int(ini)?,
        b"SelfHealAmount" => data.self_heal_amount = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `ProneUpdateModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProneUpdateModuleData {
    pub damage_to_frames_ratio: f32,
}

impl Default for ProneUpdateModuleData {
    fn default() -> Self {
        Self {
            damage_to_frames_ratio: 1.0,
        }
    }
}

/// `ProneUpdateModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn prone_field(
    ini: &mut Ini<'_>,
    data: &mut ProneUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"DamageToFramesRatio" => data.damage_to_frames_ratio = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `BeaconClientUpdateModuleData`, a client update.
#[derive(Debug, Clone, PartialEq)]
pub struct BeaconClientUpdateModuleData {
    /// `RadarPulseFrequency`, in frames.
    pub frames_between_radar_pulses: u32,
    /// Frames.
    pub radar_pulse_duration: u32,
}

impl Default for BeaconClientUpdateModuleData {
    fn default() -> Self {
        Self {
            frames_between_radar_pulses: 30,
            radar_pulse_duration: 15,
        }
    }
}

/// `BeaconClientUpdateModuleData`: `ClientUpdateModuleData`'s (empty)
/// table, then its own.
pub(crate) fn beacon_client_field(
    ini: &mut Ini<'_>,
    data: &mut BeaconClientUpdateModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"RadarPulseFrequency" => {
            data.frames_between_radar_pulses = parse_duration_unsigned_int(ini)?
        }
        b"RadarPulseDuration" => data.radar_pulse_duration = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}
