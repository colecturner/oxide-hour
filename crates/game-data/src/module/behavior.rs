// Based on EA's PoisonedBehavior.cpp and .h and FireWeaponWhenDeadBehavior.h;
// see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Behavior module data: poisoning and weapons fired on death.
use super::{die_mux_field, upgrade_mux_field, DieMuxData, ModuleRefs, UpgradeMuxData};
use crate::fields::parse_duration_unsigned_int;
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{Ini, IniResult};

/// `PoisonedBehaviorModuleData`, in frames.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PoisonedBehaviorModuleData {
    pub poison_damage_interval: u32,
    pub poison_duration: u32,
}

/// `PoisonedBehaviorModuleData`: `UpdateModuleData`'s (empty) table, then
/// its own.
pub(crate) fn poisoned_field(
    ini: &mut Ini<'_>,
    data: &mut PoisonedBehaviorModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"PoisonDamageInterval" => data.poison_damage_interval = parse_duration_unsigned_int(ini)?,
        b"PoisonDuration" => data.poison_duration = parse_duration_unsigned_int(ini)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `FireWeaponWhenDeadBehaviorModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireWeaponWhenDeadBehaviorModuleData {
    pub upgrade_mux: UpgradeMuxData,
    pub initially_active: bool,
    pub die_mux: DieMuxData,
    /// A weapon name key; `None` when not found.
    pub death_weapon: Option<NameKey>,
}

/// `FireWeaponWhenDeadBehaviorModuleData`: `BehaviorModuleData`'s (empty)
/// table, its own, `UpgradeMuxData`'s, then `DieMuxData`'s.
pub(crate) fn fire_weapon_when_dead_field(
    ini: &mut Ini<'_>,
    data: &mut FireWeaponWhenDeadBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"StartsActive" => data.initially_active = ini.parse_bool()?,
        b"DeathWeapon" => data.death_weapon = refs.weapon(ini)?,
        _ => {
            return Ok(upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field)?
                || die_mux_field(ini, &mut data.die_mux, field)?)
        }
    }
    Ok(true)
}
