// Based on EA's PhysicsUpdate.cpp and .h and UpdateModule.h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Physics module data: mass, friction and falling.
use super::ModuleRefs;
use crate::fields::{parse_positive_non_zero_real, parse_velocity_real};
use iron_dunes_core::name_key::NameKey;
use iron_dunes_formats::ini::{Ini, IniResult, SEPS};

/// `PhysicsBehaviorModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct PhysicsBehaviorModuleData {
    pub mass: f32,
    pub shock_resistance: f32,
    pub shock_max_yaw: f32,
    pub shock_max_pitch: f32,
    pub shock_max_roll: f32,
    /// Per frame (`parseFrictionPerSec`); the defaults are per frame
    /// already.
    pub forward_friction: f32,
    pub lateral_friction: f32,
    pub z_friction: f32,
    pub aerodynamic_friction: f32,
    pub center_of_mass_offset: f32,
    pub allow_bouncing: bool,
    pub allow_collide_force: bool,
    pub kill_when_resting_on_ground: bool,
    /// `MinFallHeightForDamage` as read (40 by default). The original
    /// stores `sqrt(|2 * gravity * height|)` with the gravity from
    /// `GameData.ini` (not yet ported); see
    /// [`PhysicsBehaviorModuleData::min_fall_speed_for_damage`].
    pub min_fall_height_for_damage: f32,
    pub fall_height_damage_factor: f32,
    pub pitch_roll_yaw_factor: f32,
    /// Weapon name keys; `None` when not found.
    pub vehicle_crashes_into_building_weapon: Option<NameKey>,
    pub vehicle_crashes_into_non_building_weapon: Option<NameKey>,
}

impl PhysicsBehaviorModuleData {
    /// The constructor's values. It looks up (and so keys) the two crash
    /// weapons by name.
    pub(crate) fn new(refs: &mut ModuleRefs<'_>) -> Self {
        Self {
            mass: 1.0,
            shock_resistance: 0.0,
            shock_max_yaw: 0.05,
            shock_max_pitch: 0.025,
            shock_max_roll: 0.025,
            forward_friction: 0.15,
            lateral_friction: 0.15,
            z_friction: 0.8,
            aerodynamic_friction: 0.0,
            center_of_mass_offset: 0.0,
            allow_bouncing: false,
            allow_collide_force: true,
            kill_when_resting_on_ground: false,
            min_fall_height_for_damage: 40.0,
            fall_height_damage_factor: 1.0,
            pitch_roll_yaw_factor: 2.0,
            vehicle_crashes_into_building_weapon: refs
                .weapons
                .find(b"VehicleCrashesIntoBuildingWeapon", refs.name_keys),
            vehicle_crashes_into_non_building_weapon: refs
                .weapons
                .find(b"VehicleCrashesIntoNonBuildingWeapon", refs.name_keys),
        }
    }

    /// `heightToSpeed` of the minimum fall height, given
    /// `GlobalData::m_gravity` (per frame squared).
    pub fn min_fall_speed_for_damage(&self, gravity: f32) -> f32 {
        (2.0 * gravity * self.min_fall_height_for_damage)
            .abs()
            .sqrt()
    }
}

/// `PhysicsBehaviorModuleData`: `UpdateModuleData`'s (empty) tables, then
/// its own.
pub(crate) fn physics_field(
    ini: &mut Ini<'_>,
    data: &mut PhysicsBehaviorModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Mass" => data.mass = parse_positive_non_zero_real(ini)?,
        b"ShockResistance" => data.shock_resistance = parse_positive_non_zero_real(ini)?,
        b"ShockMaxYaw" => data.shock_max_yaw = parse_positive_non_zero_real(ini)?,
        b"ShockMaxPitch" => data.shock_max_pitch = parse_positive_non_zero_real(ini)?,
        b"ShockMaxRoll" => data.shock_max_roll = parse_positive_non_zero_real(ini)?,
        // `parseFrictionPerSec` scales like a velocity.
        b"ForwardFriction" => data.forward_friction = parse_velocity_real(ini)?,
        b"LateralFriction" => data.lateral_friction = parse_velocity_real(ini)?,
        b"ZFriction" => data.z_friction = parse_velocity_real(ini)?,
        b"AerodynamicFriction" => data.aerodynamic_friction = parse_velocity_real(ini)?,
        b"CenterOfMassOffset" => data.center_of_mass_offset = ini.parse_real()?,
        b"AllowBouncing" => data.allow_bouncing = ini.parse_bool()?,
        b"AllowCollideForce" => data.allow_collide_force = ini.parse_bool()?,
        b"KillWhenRestingOnGround" => data.kill_when_resting_on_ground = ini.parse_bool()?,
        b"MinFallHeightForDamage" => data.min_fall_height_for_damage = ini.parse_real()?,
        b"FallHeightDamageFactor" => data.fall_height_damage_factor = ini.parse_real()?,
        b"PitchRollYawFactor" => data.pitch_roll_yaw_factor = ini.parse_real()?,
        // `INI::parseWeaponTemplate`.
        b"VehicleCrashesIntoBuildingWeaponTemplate" => {
            let name = ini.token(SEPS)?.to_vec();
            data.vehicle_crashes_into_building_weapon = refs.weapons.find(&name, refs.name_keys);
        }
        b"VehicleCrashesIntoNonBuildingWeaponTemplate" => {
            let name = ini.token(SEPS)?.to_vec();
            data.vehicle_crashes_into_non_building_weapon =
                refs.weapons.find(&name, refs.name_keys);
        }
        _ => return Ok(false),
    }
    Ok(true)
}
