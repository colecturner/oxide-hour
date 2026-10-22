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
// and .h, DynamicShroudClearingRangeUpdate.cpp and .h and WeaponSet.h (the
// weapon slot names); see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update module data: burning, limited lifetimes, production and its
//! exits, stealth detection, hunting, toppling, firing, finding healing,
//! special abilities, dying at a height, lasers, point defense, slaves,
//! deletion, hordes, steering, auto deposits, collapsing, radar, hazard
//! cleanup, demo traps and changing shroud clearing ranges.
use super::{die_mux_field, kind_of, particle_system, DieMuxData, ModuleRefs};
use crate::fields::{
    parse_ascii_string_vector_append, parse_audio_event_rts, parse_bit_flags, parse_coord3d,
    parse_duration_real, parse_duration_unsigned_int, scan_or_invalid, Coord3D,
};
use crate::ocl::WEAPON_SLOT_NAMES;
use crate::radius_decal::{self, RadiusDecalTemplate};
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

/// `parseUpgradePair`: the labels match in any case. EA reads a missing
/// `Boost` label as a null string and crashes; it is invalid data here.
fn upgrade_pair(ini: &mut Ini<'_>) -> IniResult<UpgradePair> {
    fn label(ini: &mut Ini<'_>, label: &[u8], token: Option<&[u8]>) -> IniResult<()> {
        if token.is_some_and(|token| token.eq_ignore_ascii_case(label)) {
            return Ok(());
        }
        let detail = format!("expected {}", String::from_utf8_lossy(label));
        Err(ini.error(IniErrorKind::InvalidData, detail))
    }
    let token = ini.token(SEPS_COLON)?.to_vec();
    label(ini, b"UpgradeType", Some(&token))?;
    let Some(upgrade_type) = ini.token_or_none(SEPS_COLON).map(<[u8]>::to_vec) else {
        return Err(ini.error(IniErrorKind::InvalidData, "missing upgrade type"));
    };
    let token = ini.token_or_none(SEPS_COLON).map(<[u8]>::to_vec);
    label(ini, b"Boost", token.as_deref())?;
    let token = ini.token(SEPS_COLON)?.to_vec();
    let amount = scan_or_invalid(ini, &token, scan_int)?;
    Ok(UpgradePair {
        upgrade_type,
        amount,
    })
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
