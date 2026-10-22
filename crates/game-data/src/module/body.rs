// Based on EA's BodyModule.h, ActiveBody.cpp and .h, StructureBody.h,
// HiveStructureBody.cpp and .h and UndeadBody.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Body module data: an object's health.
use super::ModuleRefs;
use crate::fields::{parse_damage_type_flags, parse_duration_unsigned_int};
use iron_dunes_formats::ini::{Ini, IniResult};

/// `ActiveBodyModuleData`, which `ActiveBody`, `HighlanderBody`,
/// `ImmortalBody` and `StructureBody` read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActiveBodyModuleData {
    pub max_health: f32,
    pub initial_health: f32,
    pub subdual_damage_cap: f32,
    /// Frames.
    pub subdual_damage_heal_rate: u32,
    pub subdual_damage_heal_amount: f32,
}

/// `HiveStructureBodyModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HiveStructureBodyModuleData {
    pub body: ActiveBodyModuleData,
    /// Bits indexed by [`crate::armor::DAMAGE_TYPE_NAMES`].
    pub damage_types_to_propagate_to_slaves: u64,
    pub damage_types_to_swallow: u64,
}

/// `UndeadBodyModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct UndeadBodyModuleData {
    pub body: ActiveBodyModuleData,
    pub second_life_max_health: f32,
}

impl Default for UndeadBodyModuleData {
    fn default() -> Self {
        Self {
            body: ActiveBodyModuleData::default(),
            second_life_max_health: 1.0,
        }
    }
}

/// `ActiveBodyModuleData`: `BodyModuleData`'s (empty) table, then its own.
pub(crate) fn active_body_field(
    ini: &mut Ini<'_>,
    data: &mut ActiveBodyModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"MaxHealth" => data.max_health = ini.parse_real()?,
        b"InitialHealth" => data.initial_health = ini.parse_real()?,
        b"SubdualDamageCap" => data.subdual_damage_cap = ini.parse_real()?,
        b"SubdualDamageHealRate" => {
            data.subdual_damage_heal_rate = parse_duration_unsigned_int(ini)?
        }
        b"SubdualDamageHealAmount" => data.subdual_damage_heal_amount = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `HiveStructureBodyModuleData`: `StructureBodyModuleData`'s tables, then
/// its own.
pub(crate) fn hive_structure_field(
    ini: &mut Ini<'_>,
    data: &mut HiveStructureBodyModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if active_body_field(ini, &mut data.body, refs, field)? {
        return Ok(true);
    }
    match field {
        b"PropagateDamageTypesToSlavesWhenExisting" => {
            data.damage_types_to_propagate_to_slaves = parse_damage_type_flags(ini)?
        }
        b"SwallowDamageTypesIfSlavesNotExisting" => {
            data.damage_types_to_swallow = parse_damage_type_flags(ini)?
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `UndeadBodyModuleData`: `ActiveBodyModuleData`'s tables, then its own.
pub(crate) fn undead_field(
    ini: &mut Ini<'_>,
    data: &mut UndeadBodyModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if active_body_field(ini, &mut data.body, refs, field)? {
        return Ok(true);
    }
    match field {
        b"SecondLifeMaxHealth" => data.second_life_max_health = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}
