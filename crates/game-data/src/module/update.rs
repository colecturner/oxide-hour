// Based on EA's FlammableUpdate.cpp and .h, LifetimeUpdate.h,
// ProductionUpdate.cpp and .h, DisabledTypes.cpp and .h,
// StealthDetectorUpdate.cpp and .h, CommandButtonHuntUpdate.cpp and .h,
// ToppleUpdate.cpp and .h, DefaultProductionExitUpdate.h,
// FireWeaponUpdate.cpp and .h and AutoFindHealingUpdate.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update module data: burning, limited lifetimes, production and its
//! exits, stealth detection, hunting, toppling, firing and finding healing.
use super::{kind_of, particle_system, ModuleRefs};
use crate::fields::{
    parse_audio_event_rts, parse_bit_flags, parse_coord3d, parse_duration_unsigned_int,
    scan_or_invalid, Coord3D,
};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{scan_int, Ini, IniResult, SEPS};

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
