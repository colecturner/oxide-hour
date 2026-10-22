// Based on EA's PoisonedBehavior.cpp and .h, FireWeaponWhenDeadBehavior.h and
// CountermeasuresBehavior.h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Behavior module data: poisoning, weapons fired on death and
//! countermeasures.
use super::{die_mux_field, upgrade_mux_field, DieMuxData, ModuleRefs, UpgradeMuxData};
use crate::fields::{parse_angle_real, parse_duration_unsigned_int};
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

/// `CountermeasuresBehaviorModuleData`. `ReactionLaunchLatency`, which the
/// constructor leaves unset, starts at zero: module data comes from the
/// original's zeroing `operator new`.
#[derive(Debug, Clone, PartialEq)]
pub struct CountermeasuresBehaviorModuleData {
    pub upgrade_mux: UpgradeMuxData,
    pub flare_template_name: Vec<u8>,
    pub flare_bone_base_name: Vec<u8>,
    pub evasion_rate: f32,
    pub volley_size: u32,
    /// Radians.
    pub volley_arc_angle: f32,
    pub volley_velocity_factor: f32,
    /// Frames.
    pub frames_between_volleys: u32,
    pub number_of_volleys: u32,
    pub reload_frames: u32,
    pub missile_decoy_frames: u32,
    pub countermeasure_reaction_frames: u32,
    pub must_reload_at_airfield: bool,
}

impl Default for CountermeasuresBehaviorModuleData {
    fn default() -> Self {
        Self {
            upgrade_mux: UpgradeMuxData::default(),
            flare_template_name: Vec::new(),
            flare_bone_base_name: Vec::new(),
            evasion_rate: 0.0,
            volley_size: 0,
            volley_arc_angle: 0.0,
            volley_velocity_factor: 1.0,
            frames_between_volleys: 0,
            number_of_volleys: 0,
            reload_frames: 0,
            missile_decoy_frames: 0,
            countermeasure_reaction_frames: 0,
            must_reload_at_airfield: false,
        }
    }
}

/// `CountermeasuresBehaviorModuleData`: `UpdateModuleData`'s (empty)
/// table, its own, then `UpgradeMuxData`'s.
pub(crate) fn countermeasures_field(
    ini: &mut Ini<'_>,
    data: &mut CountermeasuresBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"FlareTemplateName" => data.flare_template_name = ini.ascii_string(),
        b"FlareBoneBaseName" => data.flare_bone_base_name = ini.ascii_string(),
        b"VolleySize" => data.volley_size = ini.parse_unsigned_int()?,
        b"VolleyArcAngle" => data.volley_arc_angle = parse_angle_real(ini)?,
        b"VolleyVelocityFactor" => data.volley_velocity_factor = ini.parse_real()?,
        b"DelayBetweenVolleys" => data.frames_between_volleys = parse_duration_unsigned_int(ini)?,
        b"NumberOfVolleys" => data.number_of_volleys = ini.parse_unsigned_int()?,
        b"ReloadTime" => data.reload_frames = parse_duration_unsigned_int(ini)?,
        b"EvasionRate" => data.evasion_rate = ini.parse_percent_to_real()?,
        b"MustReloadAtAirfield" => data.must_reload_at_airfield = ini.parse_bool()?,
        b"MissileDecoyDelay" => data.missile_decoy_frames = parse_duration_unsigned_int(ini)?,
        b"ReactionLaunchLatency" => {
            data.countermeasure_reaction_frames = parse_duration_unsigned_int(ini)?
        }
        _ => return upgrade_mux_field(ini, &mut data.upgrade_mux, refs, field),
    }
    Ok(true)
}
