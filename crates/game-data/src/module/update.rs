// Based on EA's FlammableUpdate.cpp and .h, LifetimeUpdate.h,
// ProductionUpdate.cpp and .h and DisabledTypes.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update module data: burning, limited lifetimes and production.
use super::ModuleRefs;
use crate::fields::{parse_bit_flags, parse_duration_unsigned_int, scan_or_invalid};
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
